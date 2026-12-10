// SPDX-License-Identifier: Apache-2.0

package diff_test

import (
	"bytes"
	"fmt"

	"github.com/shadow-technologies/hollow-native/go/diff"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/write"
)

type Actor struct {
	ID   int64  `hollow:"id,key"`
	Name string `hollow:"name"`
}

type Movie struct {
	ID    int64   `hollow:"id,key"`
	Title string  `hollow:"title"`
	Cast  []Actor `hollow:"cast"`
}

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

// Objects compares every object type. A new actor in a movie's cast shows
// as an added Actor and String record and a change of the movie's cast
// field.
func ExampleObjects() {
	keanu, carrie := Actor{1, "Keanu Reeves"}, Actor{2, "Carrie-Anne Moss"}
	before := stateOf(Movie{1, "The Matrix", []Actor{keanu}})
	after := stateOf(Movie{1, "The Matrix", []Actor{keanu, carrie}})

	for _, c := range diff.Objects(before, after).TypeChanges {
		fmt.Printf("%s: %d added, %d removed, %d modified\n", c.Type, len(c.Added), len(c.Removed), len(c.Modified))
		for _, m := range c.Modified {
			fmt.Println("  fields", m.Fields)
		}
	}
	// Output:
	// String: 1 added, 0 removed, 0 modified
	// Actor: 1 added, 0 removed, 0 modified
	// Movie: 0 added, 0 removed, 1 modified
	//   fields [cast]
}
