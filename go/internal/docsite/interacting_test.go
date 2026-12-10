// SPDX-License-Identifier: Apache-2.0

package docsite

// Examples of docs/go/read-data.md.

import (
	"bytes"
	"fmt"
	"io"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/internal/docsite/movieapi"
	"github.com/shadow-technologies/hollow-native/go/read"
)

func printCast(w io.Writer, movie movieapi.Movie) {
	title, _ := movie.Title()
	actors, ok := movie.Actors()
	if !ok {
		fmt.Fprintln(w, title, "has no cast")
		return
	}
	fmt.Fprintf(w, "%s (%d actors):\n", title, actors.Len())
	for actor := range actors.All() {
		name, _ := actor.ActorName()
		fmt.Fprintln(w, "-", name)
	}
}

func countMoviesFrom(movieAPI *movieapi.MovieAPI, year int32) int {
	movies := movieAPI.MovieTypeAPI()
	n := 0
	for movie := range movies.All() {
		if y, ok := movie.ReleaseYear(); ok && y == year {
			n++
		}
	}
	return n
}

func printCastGeneric(w io.Writer, engine read.Engine, movieOrdinal int32) error {
	movies, ok1 := engine.Type("Movie")
	sets, ok2 := engine.Type("SetOfActor")
	actors, ok3 := engine.Type("Actor")
	if !ok1 || !ok2 || !ok3 {
		return fmt.Errorf("the data model has no movies with actors")
	}
	title, _ := movies.Object.ReadString(movieOrdinal, "title")
	set, ok := movies.Object.ReadOrdinal(movieOrdinal, "actors")
	if !ok {
		return nil // null: no cast
	}
	for actor := range sets.Set.Values(set) {
		name, _ := actors.Object.ReadString(actor, "actorName")
		fmt.Fprintln(w, title, "stars", name)
	}
	return nil
}

func sumReleaseYears(engine read.Engine) (int64, error) {
	movies, ok := engine.Type("Movie")
	if !ok {
		return 0, fmt.Errorf("no Movie type")
	}
	year := movies.Object.FieldIndex("releaseYear")
	var sum int64
	for ordinal := range movies.Object.Ordinals() {
		if y, ok := movies.Object.ReadIntByIndex(ordinal, year); ok {
			sum += int64(y)
		}
	}
	return sum, nil
}

func TestInteracting(t *testing.T) {
	c := loadCatalog(t)
	engine := c.Engine()
	movieAPI := movieapi.NewMovieAPI(engine)
	var out bytes.Buffer
	for movie := range movieAPI.AllMovie() {
		if id, _ := movie.ID(); id == 6 {
			printCast(&out, movie)
			if err := printCastGeneric(&out, engine, movie.Ordinal()); err != nil {
				t.Fatal(err)
			}
		}
	}
	fmt.Fprintln(&out, "movies from 1999:", countMoviesFrom(movieAPI, 1999))
	sum, err := sumReleaseYears(engine)
	if err != nil {
		t.Fatal(err)
	}
	fmt.Fprintln(&out, "sum of release years:", sum)
	checkOutput(t, "interacting", out.String())
}
