// SPDX-License-Identifier: Apache-2.0

// Command quickstart is the program of the documentation's first-run page
// (docs/go/get-started.md): a producer that publishes a small data set to a
// directory and changes it every cycle, and a consumer that follows it, in
// one process.
//
// From the go directory of the repository:
//
//	go run ./internal/docsite/quickstart
package main

import (
	"context"
	"fmt"
	"io"
	"log"
	"os"
	"time"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/read"
)

type Movie struct {
	ID          int64  `hollow:"id,key"`
	Title       string `hollow:"title,inline"`
	ReleaseYear int32  `hollow:"releaseYear"`
}

func main() {
	dir, err := os.MkdirTemp("", "hollow-quickstart-")
	if err != nil {
		log.Fatal(err)
	}
	fmt.Println("publishing to", dir)
	if err := run(context.Background(), dir, 3, time.Second, os.Stdout); err != nil {
		log.Fatal(err)
	}
}

// run publishes cycles states to dir, one per interval, and follows them
// with a consumer, printing what both sides do to out.
func run(ctx context.Context, dir string, cycles int, interval time.Duration, out io.Writer) error {
	// The producer writes blobs and the announcement to dir.
	publisher, err := producer.NewFilesystemPublisher(dir)
	if err != nil {
		return err
	}
	announcer, err := producer.NewFilesystemAnnouncer(dir)
	if err != nil {
		return err
	}
	p, err := producer.New(publisher, producer.WithAnnouncer(announcer))
	if err != nil {
		return err
	}

	// The consumer reads blobs from dir and checks the announcement every
	// interval; refreshed receives each version it reaches.
	watcher, err := consumer.NewFilesystemAnnouncementWatcher(dir, interval)
	if err != nil {
		return err
	}
	defer watcher.Close()
	refreshed := make(chan int64, 16)
	c, err := consumer.New(consumer.FilesystemRetriever{Root: dir},
		consumer.WithAnnouncementWatcher(watcher),
		consumer.WithRefreshListener(&printer{out: out, refreshed: refreshed}))
	if err != nil {
		return err
	}

	movies := []Movie{
		{ID: 1, Title: "The Matrix", ReleaseYear: 1999},
		{ID: 2, Title: "Beasts of No Nation", ReleaseYear: 2015},
		{ID: 3, Title: "Pulp Fiction", ReleaseYear: 1994},
	}
	for cycle := 1; cycle <= cycles; cycle++ {
		if cycle > 1 {
			movies = change(movies, cycle)
		}
		version, err := p.RunCycle(ctx, func(state *producer.WriteState) error {
			for _, movie := range movies {
				if _, err := state.Add(movie); err != nil {
					return err
				}
			}
			return nil
		})
		if err != nil {
			return err
		}
		fmt.Fprintf(out, "producer: cycle %d published %d movies\n", cycle, len(movies))
		if cycle == 1 {
			// Load the first version now; the watcher takes it from here.
			if err := c.Refresh(ctx); err != nil {
				return err
			}
		}
		// Wait until the consumer has followed the announcement.
		for v := range refreshed {
			if v == version {
				break
			}
		}
	}
	return nil
}

// change returns the next cycle's data set: one movie added, and from the
// third cycle on the oldest one removed.
func change(movies []Movie, cycle int) []Movie {
	next := append([]Movie(nil), movies...)
	next = append(next, Movie{ID: int64(cycle + 2), Title: fmt.Sprintf("Sequel %d", cycle), ReleaseYear: 2024})
	if cycle >= 3 {
		next = next[1:]
	}
	return next
}

// printer is a consumer.RefreshListener that reports every refresh.
type printer struct {
	consumer.BaseRefreshListener
	out       io.Writer
	refreshed chan<- int64
}

func (l *printer) SnapshotUpdateOccurred(version int64, engine read.Engine) {
	fmt.Fprintf(l.out, "consumer: loaded a snapshot, %d movies\n", countMovies(engine))
}

func (l *printer) DeltaUpdateOccurred(version int64, engine read.Engine) {
	fmt.Fprintf(l.out, "consumer: applied a delta, %d movies\n", countMovies(engine))
}

func (l *printer) RefreshSuccessful(_, afterVersion, _ int64) {
	select {
	case l.refreshed <- afterVersion:
	default: // nobody is waiting
	}
}

func countMovies(engine read.Engine) int {
	movies, ok := engine.Type("Movie")
	if !ok {
		return 0
	}
	return movies.Object.PopulatedCount()
}
