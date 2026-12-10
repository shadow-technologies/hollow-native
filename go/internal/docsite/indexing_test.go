// SPDX-License-Identifier: Apache-2.0

package docsite

// Examples of docs/go/index-and-query.md.

import (
	"bytes"
	"context"
	"fmt"
	"io"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/api"
	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/internal/docsite/movieapi"
	"github.com/shadow-technologies/hollow-native/go/query"
	"github.com/shadow-technologies/hollow-native/go/read"
)

var catalog = append(moviesWithActors, Movie{
	ID: 7, Title: "John Wick", ReleaseYear: 2014, Actors: []Actor{
		{ActorID: 101, ActorName: "Keanu Reeves"},
		{ActorID: 106, ActorName: "Ian McShane"},
	},
})

// movieIndexes are the indexes a service creates once, at startup, and shares
// between requests.
type movieIndexes struct {
	byID           *movieapi.MoviePrimaryKeyIndex
	byTitle        *api.UniqueKeyIndex[*movieapi.MovieAPI, movieapi.Movie]
	byTitleAndYear *api.UniqueKeyIndex[*movieapi.MovieAPI, movieapi.Movie]
	byActorName    *api.HashIndex[*movieapi.MovieAPI, movieapi.Movie]
}

func newMovieIndexes(movieAPI *api.Binding[*movieapi.MovieAPI]) (*movieIndexes, error) {
	byID, err := movieapi.NewMoviePrimaryKeyIndex(movieAPI)
	if err != nil {
		return nil, err
	}
	byTitle, err := movieapi.NewMovieUniqueKeyIndex(movieAPI, "title")
	if err != nil {
		return nil, err
	}
	byTitleAndYear, err := movieapi.NewMovieUniqueKeyIndex(movieAPI, "title", "releaseYear")
	if err != nil {
		return nil, err
	}
	byActorName, err := movieapi.NewMovieHashIndex(movieAPI, "actors.element.actorName")
	if err != nil {
		return nil, err
	}
	return &movieIndexes{byID, byTitle, byTitleAndYear, byActorName}, nil
}

func (x *movieIndexes) Close() {
	x.byID.Close()
	x.byTitle.Close()
	x.byTitleAndYear.Close()
	x.byActorName.Close()
}

func lookups(w io.Writer, indexes *movieIndexes) {
	if movie, ok := indexes.byID.Find(6); ok {
		title, _ := movie.Title()
		fmt.Fprintln(w, "id 6:", title)
	}
	if movie, ok := indexes.byTitle.Find("John Wick"); ok {
		id, _ := movie.ID()
		fmt.Fprintln(w, "John Wick: id", id)
	}
	if movie, ok := indexes.byTitleAndYear.Find("The Matrix", 1999); ok {
		id, _ := movie.ID()
		fmt.Fprintln(w, "The Matrix (1999): id", id)
	}
	for movie := range indexes.byActorName.FindMatches("Keanu Reeves").All() {
		title, _ := movie.Title()
		fmt.Fprintln(w, "Keanu Reeves starred in", title)
	}
}

func actorsOf(w io.Writer, current *movieapi.MovieAPI, title string) error {
	actorsByTitle, err := index.NewHashIndex(current.Engine(), "Movie", "actors.element", "title")
	if err != nil {
		return err
	}
	for ordinal := range actorsByTitle.FindMatches(title).All() {
		name, _ := current.Actor(ordinal).ActorName()
		fmt.Fprintln(w, title, "stars", name)
	}
	return nil
}

func findInSet(w io.Writer, movie movieapi.Movie, actorID int64) {
	actors, ok := movie.Actors()
	if !ok {
		return // the movie has no set of actors
	}
	if actor, ok := actors.Find(actorID); ok {
		name, _ := actor.ActorName()
		fmt.Fprintln(w, "found in the cast:", name)
	}
}

func scan(w io.Writer, engine read.Engine) error {
	matches, err := query.FieldMatchAll(engine, "actorName", "Ian McShane")
	if err != nil {
		return err
	}
	for _, m := range matches {
		fmt.Fprintln(w, "match:", m.Type, m.Ordinal)
	}
	return nil
}

// loadCatalog publishes catalog and returns a consumer that has loaded it.
func loadCatalog(t *testing.T) *consumer.Consumer {
	t.Helper()
	ctx := context.Background()
	dir := t.TempDir()
	p, err := newProducer(dir)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := publishMovies(ctx, p, catalog); err != nil {
		t.Fatal(err)
	}
	c, err := consumer.New(consumer.FilesystemRetriever{Root: dir})
	if err != nil {
		t.Fatal(err)
	}
	if err := c.Refresh(ctx); err != nil {
		t.Fatal(err)
	}
	return c
}

func TestIndexingQuerying(t *testing.T) {
	c := loadCatalog(t)
	movieAPI := movieapi.BindMovieAPI(c)
	defer movieAPI.Close()
	indexes, err := newMovieIndexes(movieAPI)
	if err != nil {
		t.Fatal(err)
	}
	defer indexes.Close()

	var out bytes.Buffer
	lookups(&out, indexes)
	if err := actorsOf(&out, movieAPI.Current(), "Event Horizon"); err != nil {
		t.Fatal(err)
	}
	movie, ok := indexes.byID.Find(1)
	if !ok {
		t.Fatal("movie 1 not found")
	}
	findInSet(&out, movie, 103)
	if err := scan(&out, c.Engine()); err != nil {
		t.Fatal(err)
	}
	checkOutput(t, "indexing", out.String())
}
