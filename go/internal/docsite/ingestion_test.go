// SPDX-License-Identifier: Apache-2.0

package docsite

// Examples of docs/go/add-records.md.

import (
	"bytes"
	"context"
	"encoding/json"
	"io"
	"strings"
	"sync"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/internal/docsite/movieapi"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func publishConcurrently(ctx context.Context, p *producer.Producer, movies []Movie, workers int) (int64, error) {
	return p.RunCycle(ctx, func(state *producer.WriteState) error {
		var (
			wg       sync.WaitGroup
			mu       sync.Mutex
			firstErr error
		)
		for w := range workers {
			wg.Add(1)
			go func() {
				defer wg.Done()
				for i := w; i < len(movies); i += workers {
					if _, err := state.Add(movies[i]); err != nil {
						mu.Lock()
						if firstErr == nil {
							firstErr = err
						}
						mu.Unlock()
						return
					}
				}
			}()
		}
		wg.Wait() // every add must be done before the callback returns
		return firstErr
	})
}

func publishJSON(ctx context.Context, p *producer.Producer, r io.Reader) (int64, error) {
	var movies []Movie
	if err := json.NewDecoder(r).Decode(&movies); err != nil {
		return 0, err
	}
	return publishMovies(ctx, p, movies)
}

func addMovieAsFlatRecord(state *producer.IncrementalWriteState, id int64, title string, year int32) error {
	w := write.NewFlatRecordWriter(state.Engine())
	movie, err := w.NewObjectRecord("Movie")
	if err != nil {
		return err
	}
	movie.SetLong("id", id)
	movie.SetString("title", title)
	movie.SetInt("releaseYear", year)
	if _, err := w.AddObject(movie); err != nil {
		return err
	}
	flat, err := w.Generate()
	if err != nil {
		return err
	}
	return state.AddOrModify(flat)
}

const moviesJSON = `[
	{"id": 1, "title": "The Matrix", "releaseYear": 1999,
	 "actors": [{"actorId": 101, "actorName": "Keanu Reeves"}]},
	{"id": 2, "title": "Beasts of No Nation", "releaseYear": 2015}
]`

func TestDataIngestion(t *testing.T) {
	ctx := context.Background()
	dir := t.TempDir()
	p, err := newProducer(dir)
	if err != nil {
		t.Fatal(err)
	}
	var many []Movie
	for i := range 1000 {
		many = append(many, Movie{ID: int64(i), Title: "Movie", ReleaseYear: int32(1900 + i%100),
			Actors: []Actor{{ActorID: int64(i % 50), ActorName: "Actor"}}})
	}
	v1, err := publishConcurrently(ctx, p, many, 4)
	if err != nil {
		t.Fatal(err)
	}
	v2, err := publishJSON(ctx, p, strings.NewReader(moviesJSON))
	if err != nil {
		t.Fatal(err)
	}
	c, err := consumer.New(consumer.FilesystemRetriever{Root: dir})
	if err != nil {
		t.Fatal(err)
	}
	if err := c.RefreshTo(ctx, v1); err != nil {
		t.Fatal(err)
	}
	a := movieapi.NewMovieAPI(c.Engine())
	if a.MovieTypeAPI().Count() != 1000 || a.ActorTypeAPI().Count() != 50 {
		t.Errorf("%d movies, %d actors", a.MovieTypeAPI().Count(), a.ActorTypeAPI().Count())
	}
	if err := c.RefreshTo(ctx, v2); err != nil {
		t.Fatal(err)
	}
	var out bytes.Buffer
	printMovies(&out, movieapi.NewMovieAPI(c.Engine()))
	if want := "1, The Matrix, 1999\n2, Beasts of No Nation, 2015\n"; out.String() != want {
		t.Errorf("after JSON: %q", out.String())
	}

	// A flat record built field by field is a struct's record.
	incDir := t.TempDir()
	publisher, err := producer.NewFilesystemPublisher(incDir)
	if err != nil {
		t.Fatal(err)
	}
	inc, err := producer.NewIncremental(publisher)
	if err != nil {
		t.Fatal(err)
	}
	if err := inc.InitializeDataModelFromStructs(Movie{}); err != nil {
		t.Fatal(err)
	}
	if _, err := publishChanges(ctx, inc, movies, nil); err != nil {
		t.Fatal(err)
	}
	version, err := inc.RunIncrementalCycle(ctx, func(state *producer.IncrementalWriteState) error {
		return addMovieAsFlatRecord(state, 3, "Pulp Fiction (Remastered)", 1994)
	})
	if err != nil {
		t.Fatal(err)
	}
	ic, err := consumer.New(consumer.FilesystemRetriever{Root: incDir})
	if err != nil {
		t.Fatal(err)
	}
	if err := ic.RefreshTo(ctx, version); err != nil {
		t.Fatal(err)
	}
	out.Reset()
	printMovies(&out, movieapi.NewMovieAPI(ic.Engine()))
	if !strings.Contains(out.String(), "3, Pulp Fiction (Remastered), 1994") || strings.Count(out.String(), "\n") != 3 {
		t.Errorf("after flat record:\n%s", out.String())
	}
}
