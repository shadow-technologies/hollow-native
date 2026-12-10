// SPDX-License-Identifier: Apache-2.0

package docsite

// Examples of docs/go/testing.md.

import (
	"context"
	"fmt"
	"math"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/hollowtest"
	"github.com/shadow-technologies/hollow-native/go/internal/docsite/movieapi"
	"github.com/shadow-technologies/hollow-native/go/read"
)

func TestCountMoviesFrom(t *testing.T) {
	engine, err := hollowtest.ReadEngine(
		Movie{ID: 1, Title: "The Matrix", ReleaseYear: 1999},
		Movie{ID: 2, Title: "Fight Club", ReleaseYear: 1999},
		Movie{ID: 3, Title: "Inception", ReleaseYear: 2010},
	)
	if err != nil {
		t.Fatal(err)
	}
	if got := countMoviesFrom(movieapi.NewMovieAPI(engine), 1999); got != 2 {
		t.Errorf("countMoviesFrom(1999) = %d, want 2", got)
	}
}

func TestIndexFollowsDeltas(t *testing.T) {
	ctx := context.Background()
	p, err := hollowtest.NewProducer()
	if err != nil {
		t.Fatal(err)
	}
	v1, err := p.Publish(ctx, hollowtest.Records(movies)...)
	if err != nil {
		t.Fatal(err)
	}
	v2, err := p.Publish(ctx, hollowtest.Records(updatedMovies)...)
	if err != nil {
		t.Fatal(err)
	}
	c, err := p.NewConsumer()
	if err != nil {
		t.Fatal(err)
	}
	if err := c.RefreshTo(ctx, v1); err != nil {
		t.Fatal(err)
	}
	movieAPI := movieapi.BindMovieAPI(c)
	defer movieAPI.Close()
	idx, err := movieapi.NewMoviePrimaryKeyIndex(movieAPI)
	if err != nil {
		t.Fatal(err)
	}
	defer idx.Close()

	if err := c.RefreshTo(ctx, v2); err != nil {
		t.Fatal(err)
	}
	if _, ok := idx.Find(3); ok {
		t.Error("movie 3 was removed, but the index still finds it")
	}
	if _, ok := idx.Find(5); !ok {
		t.Error("movie 5 was added, but the index does not find it")
	}
}

// followChain loads the oldest snapshot in dir and follows its deltas to the
// end of the chain, never loading a second snapshot, and calls visit at
// every version.
func followChain(ctx context.Context, dir string, visit func(version int64, engine read.Engine) error) error {
	retriever := consumer.FilesystemRetriever{Root: dir}
	c, err := consumer.New(retriever, consumer.WithDoubleSnapshotConfig(consumer.DoubleSnapshotConfig{
		AllowDoubleSnapshot:           false,
		MaxDeltasBeforeDoubleSnapshot: math.MaxInt,
	}))
	if err != nil {
		return err
	}
	snapshots, err := filepath.Glob(filepath.Join(dir, "snapshot-*"))
	if err != nil || len(snapshots) == 0 {
		return fmt.Errorf("no snapshot in %s", dir)
	}
	var versions []int64
	for _, s := range snapshots {
		if v, err := strconv.ParseInt(strings.TrimPrefix(filepath.Base(s), "snapshot-"), 10, 64); err == nil {
			versions = append(versions, v)
		}
	}
	next := slices.Min(versions)
	for {
		if err := c.RefreshTo(ctx, next); err != nil {
			return err
		}
		if err := visit(c.Version(), c.Engine()); err != nil {
			return err
		}
		delta, ok, err := retriever.DeltaBlob(ctx, c.Version(), consumer.VersionLatest)
		if err != nil || !ok {
			return err
		}
		next = delta.ToVersion
	}
}

func TestFollowChain(t *testing.T) {
	ctx := context.Background()
	dir := t.TempDir()
	p, err := newProducer(dir)
	if err != nil {
		t.Fatal(err)
	}
	for _, movies := range [][]Movie{movies, updatedMovies, catalog} {
		if _, err := publishMovies(ctx, p, movies); err != nil {
			t.Fatal(err)
		}
	}
	var counts []int
	err = followChain(ctx, dir, func(version int64, engine read.Engine) error {
		counts = append(counts, movieapi.NewMovieAPI(engine).MovieTypeAPI().Count())
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(counts, []int{3, 4, 3}) {
		t.Errorf("movie counts along the chain %v, want [3 4 3]", counts)
	}
}
