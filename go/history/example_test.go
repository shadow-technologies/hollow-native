// SPDX-License-Identifier: Apache-2.0

package history_test

import (
	"bytes"
	"fmt"

	"github.com/shadow-technologies/hollow-native/go/history"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/write"
)

type Movie struct {
	ID    int64  `hollow:"id,key"`
	Title string `hollow:"title,inline"`
	Year  int32  `hollow:"year"`
}

// stateOf builds a state in an engine of its own, so ordinals of the two
// states are unrelated: the comparison matches records by key.
func stateOf(movies ...Movie) read.Engine {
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
	state, err := read.ReadSnapshot(&snapshot)
	if err != nil {
		panic(err)
	}
	return state
}

// DiffObjects matches records by primary key and reports what changed.
func ExampleDiffObjects() {
	before := stateOf(Movie{1, "The Matrix", 1999}, Movie{2, "Heat", 1995})
	after := stateOf(Movie{3, "Inception", 2010}, Movie{1, "The Matrix", 2003})

	change, err := history.DiffObjects(before, after, "Movie")
	if err != nil {
		panic(err)
	}
	fmt.Println("matched by", change.MatchedBy)
	movies, _ := after.Type("Movie")
	for _, o := range change.Added {
		title, _ := movies.Object.ReadString(o, "title")
		fmt.Println("added", title)
	}
	fmt.Println("removed", len(change.Removed))
	for _, m := range change.Modified {
		fmt.Println("modified", m.Fields)
	}
	// Output:
	// matched by [id]
	// added Inception
	// removed 1
	// modified [year]
}
