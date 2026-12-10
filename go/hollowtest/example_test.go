// SPDX-License-Identifier: Apache-2.0

package hollowtest_test

import (
	"context"
	"fmt"
	"log"

	"github.com/shadow-technologies/hollow-native/go/hollowtest"
	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/write"
)

type Movie struct {
	ID    int64  `hollow:"id,key"`
	Title string `hollow:"title,inline"`
	Year  int32  `hollow:"year"`
}

// countFrom is the code under test: it counts the movies of a year.
func countFrom(movies read.Engine, year int32) int {
	t, ok := movies.Type("Movie")
	if !ok {
		return 0
	}
	n := 0
	for o := range t.Object.Ordinals() {
		if y, ok := t.Object.ReadInt(o, "year"); ok && y == year {
			n++
		}
	}
	return n
}

// A read state built from structs, for a unit test of code that reads one.
func ExampleReadEngine() {
	engine, err := hollowtest.ReadEngine(
		Movie{ID: 1, Title: "The Matrix", Year: 1999},
		Movie{ID: 2, Title: "Fight Club", Year: 1999},
		Movie{ID: 3, Title: "Inception", Year: 2010},
	)
	if err != nil {
		log.Fatal(err)
	}
	fmt.Println(countFrom(engine, 1999))
	// Output: 2
}

// A write engine a test populated itself, read back as a consumer reads it.
func ExampleRoundTrip() {
	w := write.New()
	if _, err := write.AddStruct(w, Movie{ID: 1, Title: "The Matrix", Year: 1999}); err != nil {
		log.Fatal(err)
	}
	engine, err := hollowtest.RoundTrip(w)
	if err != nil {
		log.Fatal(err)
	}
	movies, _ := engine.Type("Movie")
	fmt.Println(movies.Object.PopulatedCount())
	// Output: 1
}

// Two versions published into memory and a consumer that follows them, with
// a primary key index that moves with it.
func ExampleProducer() {
	ctx := context.Background()
	p, err := hollowtest.NewProducer()
	if err != nil {
		log.Fatal(err)
	}
	v1, err := p.Publish(ctx,
		Movie{ID: 1, Title: "The Matrix", Year: 1999},
		Movie{ID: 2, Title: "Fight Club", Year: 1999},
	)
	if err != nil {
		log.Fatal(err)
	}
	if _, err := p.Publish(ctx,
		Movie{ID: 1, Title: "The Matrix", Year: 1999},
		Movie{ID: 3, Title: "Inception", Year: 2010},
	); err != nil {
		log.Fatal(err)
	}

	c, err := p.NewConsumer()
	if err != nil {
		log.Fatal(err)
	}
	if err := c.RefreshTo(ctx, v1); err != nil {
		log.Fatal(err)
	}
	byID, err := index.NewPrimaryKey(c.Engine(), "Movie")
	if err != nil {
		log.Fatal(err)
	}
	if err := byID.ListenForDeltaUpdates(c); err != nil {
		log.Fatal(err)
	}
	defer byID.DetachFromDeltaUpdates()

	if err := c.Refresh(ctx); err != nil { // to the latest version
		log.Fatal(err)
	}
	_, found2 := byID.Find(int64(2))
	_, found3 := byID.Find(int64(3))
	fmt.Println(c.Version() == p.Latest(), found2, found3)
	// Output: true false true
}

// A data set kept as a slice of structs, passed with Records.
func ExampleRecords() {
	movies := []Movie{
		{ID: 1, Title: "The Matrix", Year: 1999},
		{ID: 2, Title: "Inception", Year: 2010},
	}
	engine, err := hollowtest.ReadEngine(hollowtest.Records(movies)...)
	if err != nil {
		log.Fatal(err)
	}
	fmt.Println(countFrom(engine, 2010))
	// Output: 1
}
