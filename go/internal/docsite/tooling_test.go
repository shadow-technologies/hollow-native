// SPDX-License-Identifier: Apache-2.0

package docsite

// Examples of docs/go/tools.md, and of the consumer metrics and filters of
// docs/go/consume.md.

import (
	"bytes"
	"context"
	"fmt"
	"io"
	"sync/atomic"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/api"
	"github.com/shadow-technologies/hollow-native/go/checksum"
	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/diff"
	"github.com/shadow-technologies/hollow-native/go/internal/docsite/movieapi"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/stringifier"
	"github.com/shadow-technologies/hollow-native/go/traverse"
)

// refreshMetrics is a consumer.MetricsCollector that keeps the latest
// metrics for a metrics endpoint to read.
type refreshMetrics struct {
	latest atomic.Pointer[consumer.Metrics]
}

func (m *refreshMetrics) Collect(metrics consumer.Metrics) {
	m.latest.Store(&metrics)
}

func printRecord(w io.Writer, engine read.Engine, movie movieapi.Movie) error {
	text, err := stringifier.ObjectJSON(engine, "Movie", movie.Ordinal())
	if err != nil {
		return err
	}
	fmt.Fprintln(w, text)
	return nil
}

func printDiff(w io.Writer, before, after read.Engine) {
	for _, change := range diff.Objects(before, after).TypeChanges {
		fmt.Fprintf(w, "%s: removed %v, added %v, modified %v\n",
			change.Type, change.Removed, change.Added, change.Modified)
	}
}

func printReachable(w io.Writer, engine read.Engine, movie movieapi.Movie) {
	traverse.References(engine, "Movie", movie.Ordinal(), func(typeName string, ordinal int32) bool {
		fmt.Fprintln(w, typeName, ordinal)
		return true // and visit what this record references
	})
}

func printActorCount(w io.Writer, movieAPI *movieapi.MovieAPI, id int64) {
	for movie := range movieAPI.AllMovie() {
		if movieID, _ := movie.ID(); movieID == id {
			actors, ok := movie.Actors()
			fmt.Fprintf(w, "movie %d: actors set %v, %d actors\n", id, ok, actors.Len())
		}
	}
}

func newMoviesOnlyConsumer(retriever consumer.BlobRetriever) (*consumer.Consumer, error) {
	filter := read.NewTypeFilter().
		ExcludeFieldRecursive("Movie", "actors").
		Build()
	return consumer.New(retriever, consumer.WithTypeFilter(filter))
}

func TestTooling(t *testing.T) {
	ctx := context.Background()
	dir := t.TempDir()
	p, err := newProducer(dir)
	if err != nil {
		t.Fatal(err)
	}
	v1, err := publishMovies(ctx, p, movies)
	if err != nil {
		t.Fatal(err)
	}
	v2, err := publishMovies(ctx, p, updatedMovies)
	if err != nil {
		t.Fatal(err)
	}
	v3, err := publishMovies(ctx, p, catalog)
	if err != nil {
		t.Fatal(err)
	}
	metrics := &refreshMetrics{}
	c, err := consumer.New(consumer.FilesystemRetriever{Root: dir}, consumer.WithMetricsCollector(metrics))
	if err != nil {
		t.Fatal(err)
	}
	var out bytes.Buffer

	// Diff two versions of the chain.
	if err := c.RefreshTo(ctx, v1); err != nil {
		t.Fatal(err)
	}
	before := c.Engine()
	if err := c.RefreshTo(ctx, v2); err != nil {
		t.Fatal(err)
	}
	printDiff(&out, before, c.Engine())
	fmt.Fprintln(&out, "--")

	if err := c.RefreshTo(ctx, v3); err != nil {
		t.Fatal(err)
	}
	if m := metrics.latest.Load(); m == nil || m.RefreshesSucceeded != 3 || m.CurrentVersion != v3 {
		t.Errorf("metrics: %+v", m)
	}
	engine := c.Engine()
	movieAPI := movieapi.NewMovieAPI(engine)
	idx, err := movieapi.NewMoviePrimaryKeyIndex(api.Static(movieAPI))
	if err != nil {
		t.Fatal(err)
	}
	movie, ok := idx.Find(6)
	if !ok {
		t.Fatal("movie 6 not found")
	}
	if err := printRecord(&out, engine, movie); err != nil {
		t.Fatal(err)
	}
	fmt.Fprintln(&out, "--")
	printReachable(&out, engine, movie)
	fmt.Fprintln(&out, "--")

	// A filtered consumer has no actors.
	filtered, err := newMoviesOnlyConsumer(consumer.FilesystemRetriever{Root: dir})
	if err != nil {
		t.Fatal(err)
	}
	if err := filtered.Refresh(ctx); err != nil {
		t.Fatal(err)
	}
	for _, typ := range filtered.Engine().Types {
		fmt.Fprintln(&out, typ.Schema.String())
	}
	printActorCount(&out, movieapi.NewMovieAPI(filtered.Engine()), 6)
	checkOutput(t, "tooling", out.String())

	if checksum.ForEngine(engine) == 0 {
		t.Error("zero checksum")
	}
}
