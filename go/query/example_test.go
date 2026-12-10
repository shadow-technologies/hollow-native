// SPDX-License-Identifier: Apache-2.0

package query_test

import (
	"bytes"
	"fmt"

	"github.com/shadow-technologies/hollow-native/go/query"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/write"
)

type Actor struct {
	ID   int64  `hollow:"actorId,key"`
	Name string `hollow:"name"`
}

type Movie struct {
	ID    int64   `hollow:"id,key"`
	Title string  `hollow:"title"`
	Year  int32   `hollow:"year"`
	Cast  []Actor `hollow:"cast"`
}

func movieState() read.Engine {
	engine := write.New()
	keanu := Actor{1, "Keanu Reeves"}
	for _, m := range []Movie{
		{1, "The Matrix", 1999, []Actor{keanu}},
		{2, "Heat", 1995, []Actor{{2, "Al Pacino"}}},
		{3, "John Wick", 2014, []Actor{keanu}},
	} {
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
	return state
}

// One-off lookups by primary key and by field value.
func Example() {
	state := movieState()
	m, ok, err := query.PrimaryKey(state, "Movie", int64(2))
	if err != nil {
		panic(err)
	}
	fmt.Println(m, ok)

	// title is a reference to a String record; FieldMatchByType matches
	// through it.
	matches, err := query.FieldMatchByType(state, "Movie", "title", "John Wick")
	if err != nil {
		panic(err)
	}
	fmt.Println(matches)

	byYear, err := query.FieldEquals(state, "Movie", "year", 1999)
	if err != nil {
		panic(err)
	}
	fmt.Println(byYear)
	// Output:
	// {Movie 1} true
	// [{Movie 2}]
	// [{Movie 0}]
}

// FieldMatchAll looks for a field value in every type with a field of that
// name: here the String records with the value.
func ExampleFieldMatchAll() {
	matches, err := query.FieldMatchAll(movieState(), "value", "Keanu Reeves")
	if err != nil {
		panic(err)
	}
	fmt.Println(matches)
	// Output:
	// [{String 1}]
}

// HashSelect selects along a path from the matching records: the names of
// the actors of the movies of a year.
func ExampleHashSelect() {
	names, err := query.HashSelect(movieState(), "Movie", "cast.element.name.value", []string{"year"}, int32(2014))
	if err != nil {
		panic(err)
	}
	fmt.Println(names)
	// Output:
	// [Keanu Reeves]
}
