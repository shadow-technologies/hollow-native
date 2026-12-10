// SPDX-License-Identifier: Apache-2.0

package api_test

import (
	"bytes"
	"context"
	"fmt"

	"github.com/shadow-technologies/hollow-native/go/api"
	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/internal/readme/movieapi"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// The examples read through movieapi, the API hollow-codegen generates from
//
//	MovieRecord @PrimaryKey(id) { long id; string title; int releaseYear; }
//
// with:
//
//	hollow-codegen --api-name MovieAPI -o movieapi/api_gen.go movieapi movie.hollow
//
// MovieRecord is the Go struct a producer maps to that type.
type MovieRecord struct {
	ID          int64  `hollow:"id,key"`
	Title       string `hollow:"title,inline"`
	ReleaseYear int32  `hollow:"releaseYear"`
}

// A generated API bound to a consumer reads the consumer's current version,
// and its primary key index follows the consumer's refreshes.
func Example() {
	ctx := context.Background()
	publisher := producer.NewInMemoryPublisher()
	p, err := producer.New(publisher, producer.WithBlobStager(producer.NewInMemoryBlobStager()))
	if err != nil {
		panic(err)
	}
	publish := func(movies ...MovieRecord) {
		_, err := p.RunCycle(ctx, func(s *producer.WriteState) error {
			for _, m := range movies {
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
	publish(MovieRecord{1, "The Matrix", 1999}, MovieRecord{2, "Heat", 1995})

	c, err := consumer.New(publisher.Retriever())
	if err != nil {
		panic(err)
	}
	if err := c.Refresh(ctx); err != nil {
		panic(err)
	}
	movies := movieapi.BindMovieAPI(c)
	defer movies.Close()
	byID, err := movieapi.NewMovieRecordPrimaryKeyIndex(movies)
	if err != nil {
		panic(err)
	}
	defer byID.Close()

	// One request reads one version: take the API once.
	current := movies.Current()
	for movie := range current.AllMovieRecord() {
		title, _ := movie.Title()
		year, _ := movie.ReleaseYear()
		fmt.Println(title, year)
	}

	publish(MovieRecord{1, "The Matrix", 1999}, MovieRecord{2, "Heat", 1995}, MovieRecord{3, "Inception", 2010})
	if err := c.Refresh(ctx); err != nil {
		panic(err)
	}
	if movie, ok := byID.Find(int64(3)); ok {
		title, _ := movie.Title()
		fmt.Println(title, movie.API().MovieRecordTypeAPI().Count())
	}
	fmt.Println(current.MovieRecordTypeAPI().Count())
	// Output:
	// The Matrix 1999
	// Heat 1995
	// Inception 3
	// 2
}

// Static binds an API to a read state no consumer drives, so that indexes
// can be built over it.
func ExampleStatic() {
	engine := write.New()
	for _, m := range []MovieRecord{{1, "The Matrix", 1999}, {2, "Heat", 1995}, {3, "Casino", 1995}} {
		if _, err := write.AddStruct(engine, m); err != nil {
			panic(err)
		}
	}
	var snapshot bytes.Buffer
	if err := engine.WriteSnapshot(&snapshot); err != nil {
		panic(err)
	}
	state, err := read.ReadSnapshot(&snapshot)
	if err != nil {
		panic(err)
	}

	movies := api.Static(movieapi.NewMovieAPI(state))
	byYear, err := movieapi.NewMovieRecordHashIndex(movies, "releaseYear")
	if err != nil {
		panic(err)
	}
	for movie := range byYear.FindMatchesInt64(1995).All() {
		title, _ := movie.Title()
		fmt.Println(title)
	}
	// Output:
	// Heat
	// Casino
}

// NewUniqueKeyIndex builds a typed index on any key; the handle function is
// the generated API's record method.
func ExampleNewUniqueKeyIndex() {
	engine := write.New()
	if _, err := write.AddStruct(engine, MovieRecord{1, "The Matrix", 1999}); err != nil {
		panic(err)
	}
	var snapshot bytes.Buffer
	if err := engine.WriteSnapshot(&snapshot); err != nil {
		panic(err)
	}
	state, err := read.ReadSnapshot(&snapshot)
	if err != nil {
		panic(err)
	}

	byTitle, err := api.NewUniqueKeyIndex(api.Static(movieapi.NewMovieAPI(state)),
		"MovieRecord", (*movieapi.MovieAPI).MovieRecord, "title")
	if err != nil {
		panic(err)
	}
	movie, ok := byTitle.FindString("The Matrix")
	id, _ := movie.ID()
	fmt.Println(id, ok)
	// Output:
	// 1 true
}
