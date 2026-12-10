// SPDX-License-Identifier: Apache-2.0

package index_test

import (
	"bytes"
	"context"
	"fmt"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/write"
)

type Actor struct {
	ID   int64  `hollow:"actorId,key"`
	Name string `hollow:"name,inline"`
}

type Movie struct {
	ID       int64   `hollow:"id,key"`
	Title    string  `hollow:"title,inline"`
	Year     int32   `hollow:"year"`
	Language string  `hollow:"language,inline"`
	Cast     []Actor `hollow:"cast"`
}

var (
	keanu  = Actor{ID: 1, Name: "Keanu Reeves"}
	carrie = Actor{ID: 2, Name: "Carrie-Anne Moss"}
	al     = Actor{ID: 3, Name: "Al Pacino"}
	movies = []Movie{
		{ID: 1, Title: "The Matrix", Year: 1999, Language: "en", Cast: []Actor{keanu, carrie}},
		{ID: 2, Title: "Heat", Year: 1995, Language: "en", Cast: []Actor{al}},
		{ID: 3, Title: "John Wick", Year: 2014, Language: "en", Cast: []Actor{keanu}},
		{ID: 4, Title: "Le Samouraï", Year: 1967, Language: "fr"},
	}
)

// state returns a read state holding movies.
func state() read.Engine {
	engine := write.New()
	for _, m := range movies {
		if _, err := write.AddStruct(engine, m); err != nil {
			panic(err)
		}
	}
	var snapshot bytes.Buffer
	if err := engine.WriteSnapshot(&snapshot); err != nil {
		panic(err)
	}
	e, err := read.ReadSnapshot(&snapshot)
	if err != nil {
		panic(err)
	}
	return e
}

// A primary key index finds a record by the key its schema declares.
func Example() {
	engine := state()
	byID, err := index.NewPrimaryKey(engine, "Movie")
	if err != nil {
		panic(err)
	}
	movie, _ := engine.Type("Movie")
	if ordinal, ok := byID.Find(int64(3)); ok {
		title, _ := movie.Object.ReadString(ordinal, "title")
		fmt.Println(title)
	}
	_, ok := byID.Find(int64(99))
	fmt.Println(ok)
	// Output:
	// John Wick
	// false
}

// A unique key over several fields. Values are given in field order.
func ExampleNewUniqueKey() {
	engine := state()
	byTitleAndYear, err := index.NewUniqueKey(engine, "Movie", "title", "year")
	if err != nil {
		panic(err)
	}
	ordinal, ok := byTitleAndYear.Find("Heat", int32(1995))
	fmt.Println(ordinal, ok)
	key, _ := byTitleAndYear.RecordKey(ordinal)
	fmt.Println(key)
	// Output:
	// 1 true
	// [Heat 1995]
}

// A hash index finds every record matching a key. Here movies by language,
// then the movies an actor played in: the match path goes through the cast
// list, and the select path "" returns the movies themselves.
func ExampleNewHashIndex() {
	engine := state()
	movie, _ := engine.Type("Movie")
	title := func(o int32) string { t, _ := movie.Object.ReadString(o, "title"); return t }

	byLanguage, err := index.NewHashIndex(engine, "Movie", "", "language")
	if err != nil {
		panic(err)
	}
	for o := range byLanguage.FindMatches("en").All() {
		fmt.Println("en:", title(o))
	}

	byActor, err := index.NewHashIndex(engine, "Movie", "", "cast.element.name")
	if err != nil {
		panic(err)
	}
	for o := range byActor.FindMatchesString("Keanu Reeves").All() {
		fmt.Println("Keanu Reeves:", title(o))
	}
	// Output:
	// en: The Matrix
	// en: Heat
	// en: John Wick
	// Keanu Reeves: The Matrix
	// Keanu Reeves: John Wick
}

// The select path returns records reached from each match instead of the
// matches themselves: here the cast of the movie with a title.
func ExampleHashIndex_FindMatches() {
	engine := state()
	actor, _ := engine.Type("Actor")
	castOfMovie, err := index.NewHashIndex(engine, "Movie", "cast.element", "title")
	if err != nil {
		panic(err)
	}
	matches := castOfMovie.FindMatches("The Matrix")
	fmt.Println(matches.Len())
	for o := range matches.All() {
		name, _ := actor.Object.ReadString(o, "name")
		fmt.Println(name)
	}
	// Output:
	// 2
	// Keanu Reeves
	// Carrie-Anne Moss
}

// An index that listens to a consumer follows its refreshes. A lookup's
// result names the state it was found in, where the record is read from.
func ExampleUniqueKey_ListenForDeltaUpdates() {
	ctx := context.Background()
	publisher := producer.NewInMemoryPublisher()
	var version int64
	p, err := producer.New(publisher,
		producer.WithBlobStager(producer.NewInMemoryBlobStager()),
		producer.WithVersionMinter(producer.VersionMinterFunc(func() int64 { version++; return version })))
	if err != nil {
		panic(err)
	}
	publish := func(ms ...Movie) {
		_, err := p.RunCycle(ctx, func(s *producer.WriteState) error {
			for _, m := range ms {
				if _, err := s.Add(m); err != nil {
					return err
				}
			}
			return nil
		})
		if err != nil {
			panic(err)
		}
	}
	publish(movies[0], movies[1])

	c, err := consumer.New(publisher.Retriever())
	if err != nil {
		panic(err)
	}
	if err := c.Refresh(ctx); err != nil {
		panic(err)
	}
	byID, err := index.NewPrimaryKey(c.Engine(), "Movie")
	if err != nil {
		panic(err)
	}
	if err := byID.ListenForDeltaUpdates(c); err != nil {
		panic(err)
	}
	defer byID.DetachFromDeltaUpdates()

	publish(movies[0], movies[1], movies[2])
	if err := c.Refresh(ctx); err != nil {
		panic(err)
	}
	m := byID.FindMatch(int64(3))
	movie, _ := m.State().Engine.Type("Movie")
	title, _ := movie.Object.ReadString(m.Ordinal, "title")
	fmt.Println(m.Found, m.State().Version, title)
	// Output:
	// true 2 John Wick
}

// ResolveFieldPath reads the value a field path reaches from a record.
func ExampleResolveFieldPath() {
	engine := state()
	movie, _ := engine.Type("Movie")
	byID, _ := index.NewPrimaryKey(engine, "Movie")
	matrix, _ := byID.Find(int64(1))

	title, _ := index.ResolveFieldPath(engine, movie, matrix, "title")
	names, _ := index.ResolveFieldPathAll(engine, movie, matrix, "cast.element.name")
	fmt.Println(title, names)
	// Output:
	// The Matrix [Keanu Reeves Carrie-Anne Moss]
}
