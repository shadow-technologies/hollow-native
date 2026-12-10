// SPDX-License-Identifier: Apache-2.0

package readme_test

// The walkthrough of go/README.md, compiled and run. Every Go snippet of the
// README appears below verbatim (TestReadmeSnippetsAreTested checks it); keep
// the two in step.

import (
	"context"
	"errors"
	"fmt"
	"log"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/api"
	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/internal/readme/movieapi"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// The example at the top of the README.
func Example_quickStart() {
	type Movie struct {
		ID    int64  `hollow:"id,key"`
		Title string `hollow:"title,inline"`
	}

	ctx := context.Background()
	publisher := producer.NewInMemoryPublisher()
	p, err := producer.New(publisher)
	if err != nil {
		log.Fatal(err)
	}
	version, err := p.RunCycle(ctx, func(state *producer.WriteState) error {
		_, err := state.Add(Movie{ID: 1, Title: "The Matrix"})
		return err
	})
	if err != nil {
		log.Fatal(err)
	}

	c, err := consumer.New(publisher.Retriever())
	if err != nil {
		log.Fatal(err)
	}
	if err := c.RefreshTo(ctx, version); err != nil {
		log.Fatal(err)
	}
	byID, err := index.NewPrimaryKey(c.Engine(), "Movie")
	if err != nil {
		log.Fatal(err)
	}
	ordinal, _ := byID.Find(int64(1))
	movies, _ := c.Engine().Type("Movie")
	title, _ := movies.Object.ReadString(ordinal, "title")
	fmt.Println(title) // The Matrix
	// Output:
	// The Matrix
}

// 1) Define a model and sample data.

type MovieRecord struct {
	ID          int64  `hollow:"id,key"`
	Title       string `hollow:"title,inline"`
	ReleaseYear int32  `hollow:"releaseYear"`
}

var moviesV1 = []MovieRecord{
	{ID: 1, Title: "The Matrix", ReleaseYear: 1999},
	{ID: 2, Title: "Beasts of No Nation", ReleaseYear: 2015},
	{ID: 3, Title: "Pulp Fiction", ReleaseYear: 1994},
}

var moviesV2 = []MovieRecord{
	{ID: 1, Title: "The Matrix", ReleaseYear: 1999},
	{ID: 2, Title: "Beasts of No Nation", ReleaseYear: 2015},
	{ID: 4, Title: "Goodfellas", ReleaseYear: 1990},
	{ID: 5, Title: "Inception", ReleaseYear: 2010},
}

func TestWalkthrough(t *testing.T) {
	blobDir, cacheDir := t.TempDir(), t.TempDir()
	// The "remote" store of steps 6 and 7 is the producer's directory.
	remoteBlobRetriever := consumer.FilesystemRetriever{Root: blobDir}
	remoteAnnouncementWatcher, err := consumer.NewFilesystemAnnouncementWatcher(blobDir, 0)
	if err != nil {
		t.Fatal(err)
	}
	defer remoteAnnouncementWatcher.Close()
	log.SetOutput(testLogWriter{t})
	defer log.SetOutput(os.Stderr)
	walkthrough(context.Background(), blobDir, cacheDir, remoteBlobRetriever, remoteAnnouncementWatcher)
}

// testLogWriter sends what is written to it to the test's log, like
// testing.T.Output, which needs Go 1.25.
type testLogWriter struct{ t *testing.T }

func (w testLogWriter) Write(p []byte) (int, error) {
	w.t.Log(strings.TrimSuffix(string(p), "\n"))
	return len(p), nil
}

func walkthrough(ctx context.Context, blobDir, cacheDir string, remoteBlobRetriever consumer.BlobRetriever, remoteAnnouncementWatcher consumer.AnnouncementWatcher) {
	// 2) Publish a snapshot from the model.
	publisher, err := producer.NewFilesystemPublisher(blobDir)
	if err != nil {
		log.Fatal(err)
	}
	announcer, err := producer.NewFilesystemAnnouncer(blobDir)
	if err != nil {
		log.Fatal(err)
	}
	p, err := producer.New(
		publisher,
		producer.WithAnnouncer(announcer),
		producer.WithValidator(producer.NamedValidator("not-empty", func(_ context.Context, s *producer.ReadState) error {
			if t, ok := s.Engine.Type("MovieRecord"); !ok || t.Object.PopulatedCount() == 0 {
				return errors.New("no movies")
			}
			return nil
		})),
	)
	if err != nil {
		log.Fatal(err)
	}
	if err := p.InitializeDataModelFromStructs(MovieRecord{}); err != nil {
		log.Fatal(err)
	}

	publish := func(movies []MovieRecord) (int64, error) {
		return p.RunCycle(context.Background(), func(state *producer.WriteState) error {
			for _, movie := range movies {
				if _, err := state.Add(movie); err != nil {
					return err
				}
			}
			return nil
		})
	}

	version1, err := publish(moviesV1)
	if err != nil {
		log.Fatal(err)
	}

	// 4) Read/query with the generated API.
	{
		f, err := os.Open(filepath.Join(blobDir, fmt.Sprintf("snapshot-%d", version1)))
		if err != nil {
			log.Fatal(err)
		}
		engine, err := read.ReadSnapshot(f)
		f.Close()
		if err != nil {
			log.Fatal(err)
		}

		movies := movieapi.NewMovieAPI(engine)
		for movie := range movies.AllMovieRecord() {
			title, _ := movie.Title()
			year, ok := movie.ReleaseYear()
			if !ok {
				continue // null
			}
			log.Printf("%s (%d)", title, year)
		}

		// Indexes are created over a binding; api.Static binds to one read state
		// (package github.com/shadow-technologies/hollow-native/go/api).
		pk, err := movieapi.NewMovieRecordPrimaryKeyIndex(api.Static(movies))
		if err != nil {
			log.Fatal(err)
		}
		movie, ok := pk.Find(int64(2))
		if !ok {
			log.Fatal("movie not found")
		}
		title, _ := movie.Title()
		log.Printf("found movie: %s", title)
	}

	// 5) Publish the next state.
	version2, err := publish(moviesV2)
	if err != nil {
		log.Fatal(err)
	}

	// 6) Keep a consumer and indexes fresh.
	{
		// A local blob store in front of the remote one (Java's withLocalBlobStore).
		retriever := consumer.FilesystemRetriever{
			Root:     cacheDir,
			Fallback: remoteBlobRetriever, // your consumer.BlobRetriever (S3, HTTP, ...)
		}
		// Watches the announced.version file Java's and Go's filesystem announcers
		// write, and refreshes the consumer when it changes.
		watcher, err := consumer.NewFilesystemAnnouncementWatcher(blobDir, 0)
		if err != nil {
			log.Fatal(err)
		}
		defer watcher.Close()
		c, err := consumer.New(retriever, consumer.WithAnnouncementWatcher(watcher))
		if err != nil {
			log.Fatal(err)
		}
		if err := c.Refresh(context.Background()); err != nil {
			log.Fatal(err)
		}

		// The generated API bound to the consumer: Java's consumer.getAPI().
		movies := movieapi.BindMovieAPI(c)
		defer movies.Close()
		pk, err := movieapi.NewMovieRecordPrimaryKeyIndex(movies)
		if err != nil {
			log.Fatal(err)
		}
		defer pk.Close()

		if err := c.RefreshTo(context.Background(), version2); err != nil {
			log.Fatal(err)
		}
		movie, ok := pk.Find(int64(4))
		if !ok {
			log.Fatal("movie id=4 not found after refresh")
		}
		title, _ := movie.Title()
		log.Printf("found movie: %s", title)

		// One request reads one consistent version: take the API once.
		current := movies.Current()
		log.Printf("%d movies", current.MovieRecordTypeAPI().Count())

		byYear, err := index.NewHashIndex(c.Engine(), "MovieRecord", "", "releaseYear")
		if err != nil {
			log.Fatal(err)
		}
		for ordinal := range byYear.FindMatches(int32(1999)).All() {
			_ = ordinal
		}
	}

	// 7) Restore producer state at startup.
	{
		latest, err := remoteAnnouncementWatcher.Latest(context.Background())
		if err != nil {
			log.Fatal(err)
		}
		// The nearest snapshot at or before latest, then deltas, as a consumer loads it.
		if err := p.Restore(context.Background(), latest, remoteBlobRetriever); err != nil {
			log.Fatal(err)
		}
	}

	// 8) Incremental production and compaction.
	{
		inc, err := producer.NewIncremental(publisher, producer.WithAnnouncer(announcer))
		if err != nil {
			log.Fatal(err)
		}
		if err := inc.InitializeDataModelFromStructs(MovieRecord{}); err != nil {
			log.Fatal(err)
		}
		_, err = inc.RunIncrementalCycle(ctx, func(s *producer.IncrementalWriteState) error {
			if err := s.AddOrModify(MovieRecord{ID: 6, Title: "Heat", ReleaseYear: 1995}); err != nil {
				return err
			}
			return s.DeleteKey(write.RecordKey{Type: "MovieRecord", Key: []any{int64(3)}})
		})
		if err != nil {
			log.Fatal(err)
		}
	}
}
