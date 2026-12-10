// SPDX-License-Identifier: Apache-2.0

package docsite

// Examples of docs/go/walkthrough.md, some of which docs/go/produce.md and
// docs/go/read-data.md quote too.

import (
	"bytes"
	"context"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/internal/docsite/movieapi"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/write"
)

var movies = []Movie{
	{ID: 1, Title: "The Matrix", ReleaseYear: 1999},
	{ID: 2, Title: "Beasts of No Nation", ReleaseYear: 2015},
	{ID: 3, Title: "Pulp Fiction", ReleaseYear: 1994},
}

var updatedMovies = []Movie{
	{ID: 1, Title: "The Matrix", ReleaseYear: 1999},
	{ID: 2, Title: "Beasts of No Nation", ReleaseYear: 2015},
	{ID: 4, Title: "Goodfellas", ReleaseYear: 1990},
	{ID: 5, Title: "Inception", ReleaseYear: 2010},
}

var moviesWithActors = []Movie{
	{ID: 1, Title: "The Matrix", ReleaseYear: 1999, Actors: []Actor{
		{ActorID: 101, ActorName: "Keanu Reeves"},
		{ActorID: 102, ActorName: "Laurence Fishburne"},
		{ActorID: 103, ActorName: "Carrie-Anne Moss"},
		{ActorID: 104, ActorName: "Hugo Weaving"},
	}},
	{ID: 6, Title: "Event Horizon", ReleaseYear: 1997, Actors: []Actor{
		{ActorID: 102, ActorName: "Laurence Fishburne"},
		{ActorID: 105, ActorName: "Sam Neill"},
	}},
}

func newProducer(publishDir string) (*producer.Producer, error) {
	publisher, err := producer.NewFilesystemPublisher(publishDir)
	if err != nil {
		return nil, err
	}
	announcer, err := producer.NewFilesystemAnnouncer(publishDir)
	if err != nil {
		return nil, err
	}
	return producer.New(publisher, producer.WithAnnouncer(announcer))
}

func publishMovies(ctx context.Context, p *producer.Producer, movies []Movie) (int64, error) {
	return p.RunCycle(ctx, func(state *producer.WriteState) error {
		for _, movie := range movies {
			if _, err := state.Add(movie); err != nil {
				return err
			}
		}
		return nil
	})
}

func printMovies(w io.Writer, movieAPI *movieapi.MovieAPI) {
	for movie := range movieAPI.AllMovie() {
		id, _ := movie.ID()
		title, _ := movie.Title()
		year, _ := movie.ReleaseYear()
		fmt.Fprintf(w, "%d, %s, %d\n", id, title, year)
	}
}

func publishChanges(ctx context.Context, inc *producer.Incremental, changed []Movie, removedIDs []int64) (int64, error) {
	return inc.RunIncrementalCycle(ctx, func(state *producer.IncrementalWriteState) error {
		for _, movie := range changed {
			if err := state.AddOrModify(movie); err != nil {
				return err
			}
		}
		for _, id := range removedIDs {
			key := write.RecordKey{Type: "Movie", Key: []any{id}}
			if err := state.DeleteKey(key); err != nil {
				return err
			}
		}
		return nil
	})
}

func restore(ctx context.Context, p *producer.Producer, retriever consumer.BlobRetriever, watcher consumer.AnnouncementWatcher) error {
	latest, err := watcher.Latest(ctx)
	if err != nil {
		return err
	}
	if latest == consumer.NoAnnouncementAvailable {
		return nil // nothing was published yet: the first cycle starts a delta chain
	}
	// Restore loads the announced state the way a consumer does: from the
	// nearest snapshot, following deltas if that version has no snapshot of
	// its own.
	return p.Restore(ctx, latest, retriever)
}

func startProducer(ctx context.Context, publishDir string) (*producer.Producer, error) {
	p, err := newProducer(publishDir)
	if err != nil {
		return nil, err
	}
	if err := p.InitializeDataModelFromStructs(Movie{}); err != nil {
		return nil, err
	}
	watcher, err := consumer.NewFilesystemAnnouncementWatcher(publishDir, 0)
	if err != nil {
		return nil, err
	}
	defer watcher.Close()
	retriever := consumer.FilesystemRetriever{Root: publishDir}
	if err := restore(ctx, p, retriever, watcher); err != nil {
		return nil, err
	}
	return p, nil
}

func writeSchemaFile(path string) error {
	schemas, err := write.StructSchemas(Movie{})
	if err != nil {
		return err
	}
	var text strings.Builder
	for i, s := range schemas {
		if i > 0 {
			text.WriteString("\n")
		}
		text.WriteString(s.String())
		text.WriteString("\n")
	}
	return os.WriteFile(path, []byte(text.String()), 0o644)
}

// gettingStarted runs the page's examples in order and returns what they
// print.
func gettingStarted(ctx context.Context, publishDir string) (string, error) {
	var out bytes.Buffer
	w := &out

	p, err := newProducer(publishDir)
	if err != nil {
		return "", err
	}
	if _, err := publishMovies(ctx, p, movies); err != nil {
		return "", err
	}

	retriever := consumer.FilesystemRetriever{Root: publishDir}
	watcher, err := consumer.NewFilesystemAnnouncementWatcher(publishDir, 0)
	if err != nil {
		return "", err
	}
	defer watcher.Close()

	c, err := consumer.New(retriever, consumer.WithAnnouncementWatcher(watcher))
	if err != nil {
		return "", err
	}
	movieAPI := movieapi.BindMovieAPI(c)
	defer movieAPI.Close()

	if err := c.Refresh(ctx); err != nil {
		return "", err
	}
	printMovies(w, movieAPI.Current())

	fmt.Fprintln(w, "--")
	version, err := publishMovies(ctx, p, updatedMovies)
	if err != nil {
		return "", err
	}
	// The watcher refreshes the consumer within a second of the
	// announcement; Refresh moves it at once.
	if err := c.Refresh(ctx); err != nil {
		return "", err
	}
	if c.Version() != version {
		return "", fmt.Errorf("consumer at %d, want %d", c.Version(), version)
	}
	printMovies(w, movieAPI.Current())

	fmt.Fprintln(w, "--")
	idx, err := movieapi.NewMoviePrimaryKeyIndex(movieAPI)
	if err != nil {
		return "", err
	}
	defer idx.Close()

	if movie, ok := idx.Find(2); ok {
		title, _ := movie.Title()
		fmt.Fprintln(w, "Found movie:", title)
	}

	fmt.Fprintln(w, "--")
	if _, err := publishMovies(ctx, p, moviesWithActors); err != nil {
		return "", err
	}
	if err := c.Refresh(ctx); err != nil {
		return "", err
	}
	actorIdx, err := movieapi.NewActorPrimaryKeyIndex(movieAPI)
	if err != nil {
		return "", err
	}
	defer actorIdx.Close()

	if actor, ok := actorIdx.Find(102); ok {
		name, _ := actor.ActorName()
		fmt.Fprintln(w, "Found actor:", name)
	}
	fmt.Fprintln(w, "Actor records:", movieAPI.Current().ActorTypeAPI().Count())
	return out.String(), nil
}

func TestGettingStarted(t *testing.T) {
	ctx := context.Background()
	dir := t.TempDir()
	out, err := gettingStarted(ctx, dir)
	if err != nil {
		t.Fatal(err)
	}
	checkOutput(t, "getting-started", out)

	// Restoring at startup: a new producer continues the chain with a delta.
	p, err := startProducer(ctx, dir)
	if err != nil {
		t.Fatal(err)
	}
	from := p.LastVersion()
	to, err := publishMovies(ctx, p, updatedMovies)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(dir, fmt.Sprintf("delta-%d-%d", from, to))); err != nil {
		t.Fatalf("restored producer did not publish a delta: %v", err)
	}

	// Starting where nothing was announced starts a new delta chain.
	empty := t.TempDir()
	if p, err = startProducer(ctx, empty); err != nil {
		t.Fatal(err)
	}
	if p.LastVersion() != producer.VersionNone {
		t.Fatalf("producer restored version %d from an empty directory", p.LastVersion())
	}

	// writeSchemaFile writes movie.hollow.
	path := filepath.Join(t.TempDir(), "movie.hollow")
	if err := writeSchemaFile(path); err != nil {
		t.Fatal(err)
	}
	if got, want := readFile(t, path), readFile(t, "movie.hollow"); got != want {
		t.Errorf("writeSchemaFile wrote:\n%s\nwant movie.hollow:\n%s", got, want)
	}
}

func TestIncrementalProducer(t *testing.T) {
	ctx := context.Background()
	dir := t.TempDir()
	publisher, err := producer.NewFilesystemPublisher(dir)
	if err != nil {
		t.Fatal(err)
	}
	announcer, err := producer.NewFilesystemAnnouncer(dir)
	if err != nil {
		t.Fatal(err)
	}
	inc, err := producer.NewIncremental(publisher, producer.WithAnnouncer(announcer))
	if err != nil {
		t.Fatal(err)
	}
	if err := inc.InitializeDataModelFromStructs(Movie{}); err != nil {
		t.Fatal(err)
	}
	if _, err := publishChanges(ctx, inc, movies, nil); err != nil {
		t.Fatal(err)
	}
	changed := []Movie{
		{ID: 4, Title: "Goodfellas", ReleaseYear: 1990},
		{ID: 5, Title: "Inception", ReleaseYear: 2010},
	}
	version, err := publishChanges(ctx, inc, changed, []int64{3})
	if err != nil {
		t.Fatal(err)
	}
	c, err := consumer.New(consumer.FilesystemRetriever{Root: dir})
	if err != nil {
		t.Fatal(err)
	}
	if err := c.RefreshTo(ctx, version); err != nil {
		t.Fatal(err)
	}
	var out bytes.Buffer
	printMovies(&out, movieapi.NewMovieAPI(c.Engine()))
	checkOutput(t, "incremental", out.String())
}
