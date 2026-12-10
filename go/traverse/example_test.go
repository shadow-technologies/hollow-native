// SPDX-License-Identifier: Apache-2.0

package traverse_test

import (
	"bytes"
	"fmt"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/traverse"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// References visits a movie and every record it references, depth first:
// its cast list, then each actor and the actor's name, a String record.
func Example() {
	type Actor struct {
		Name string `hollow:"name"`
	}
	type Movie struct {
		ID   int64   `hollow:"id,key"`
		Cast []Actor `hollow:"cast"`
	}
	engine := write.New()
	for _, m := range []Movie{
		{ID: 1, Cast: []Actor{{"Keanu Reeves"}, {"Carrie-Anne Moss"}}},
		{ID: 2, Cast: []Actor{{"Keanu Reeves"}}},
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

	traverse.References(state, "Movie", 0, func(typeName string, ordinal int32) bool {
		fmt.Println(typeName, ordinal)
		return true
	})
	// Output:
	// Movie 0
	// ListOfActor 0
	// Actor 0
	// String 0
	// Actor 1
	// String 1
}
