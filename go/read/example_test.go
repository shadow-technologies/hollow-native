// SPDX-License-Identifier: Apache-2.0

package read_test

import (
	"bytes"
	"fmt"
	"io"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

type Actor struct {
	ID   int64  `hollow:"id,key"`
	Name string `hollow:"name,inline"`
}

type Movie struct {
	ID    int64   `hollow:"id,key"`
	Title string  `hollow:"title,inline"`
	Cast  []Actor `hollow:"cast,set"`
}

// publishedSnapshot writes a snapshot of movies, as a producer would publish it.
func publishedSnapshot(movies ...Movie) io.Reader {
	engine := write.New()
	for _, m := range movies {
		if _, err := write.AddStruct(engine, m); err != nil {
			panic(err)
		}
	}
	var blob bytes.Buffer
	if err := engine.WriteSnapshot(&blob); err != nil {
		panic(err)
	}
	return &blob
}

// Reading a snapshot: iterate the records of a type, read fields, and follow
// a reference to the records of another type.
func Example() {
	state, err := read.ReadSnapshot(publishedSnapshot(
		Movie{ID: 1, Title: "The Matrix", Cast: []Actor{{1, "Keanu Reeves"}, {2, "Carrie-Anne Moss"}}},
		Movie{ID: 2, Title: "Inception"},
	))
	if err != nil {
		panic(err)
	}
	movies, _ := state.Type("Movie")
	casts, _ := state.Type("SetOfActor")
	actors, _ := state.Type("Actor")

	for m := range movies.Object.Ordinals() {
		title, _ := movies.Object.ReadString(m, "title")
		cast, ok := movies.Object.ReadOrdinal(m, "cast")
		if !ok {
			fmt.Println(title, "(no cast)")
			continue
		}
		fmt.Println(title, casts.Set.Size(cast))
	}
	for a := range actors.Object.Ordinals() {
		name, _ := actors.Object.ReadString(a, "name")
		fmt.Println(a, name)
	}
	// Output:
	// The Matrix 2
	// Inception (no cast)
	// 0 Keanu Reeves
	// 1 Carrie-Anne Moss
}

// A field read by position, which saves the name lookup in a loop over many
// records. A missing (nil) slice is a null reference.
func ExampleObjectState_FieldIndex() {
	state, err := read.ReadSnapshot(publishedSnapshot(Movie{ID: 1, Title: "The Matrix"}, Movie{ID: 2, Title: "Heat"}))
	if err != nil {
		panic(err)
	}
	movies, _ := state.Type("Movie")
	title := movies.Object.FieldIndex("title")
	cast := movies.Object.FieldIndex("cast")
	for m := range movies.Object.Ordinals() {
		t, _ := movies.Object.ReadStringByIndex(m, title)
		fmt.Println(t, movies.Object.IsNull(m, cast))
	}
	// Output:
	// The Matrix true
	// Heat true
}

// A delta moves an engine to the next state. A copy of the engine taken
// before keeps reading the state it was taken from.
func ExampleEngine_ApplyDelta() {
	engine := write.New()
	movie, _ := schema.Parse(`Movie { long id; string title; }`)
	if err := engine.AddType(movie); err != nil {
		panic(err)
	}
	var snapshot, delta bytes.Buffer
	cycle := func(blob *bytes.Buffer, writeBlob func(io.Writer) error, titles ...string) {
		for i, title := range titles {
			if _, err := engine.Add("Movie", write.Record{"id": int64(i + 1), "title": title}); err != nil {
				panic(err)
			}
		}
		if err := writeBlob(blob); err != nil {
			panic(err)
		}
		engine.PrepareForNextCycle()
	}
	cycle(&snapshot, engine.WriteSnapshot, "The Matrix")
	cycle(&delta, engine.WriteDelta, "The Matrix", "Heat")

	state, err := read.ReadSnapshot(&snapshot)
	if err != nil {
		panic(err)
	}
	before := state
	if err := state.ApplyDelta(&delta); err != nil {
		panic(err)
	}
	count := func(e read.Engine) int {
		t, _ := e.Type("Movie")
		return t.Object.PopulatedCount()
	}
	fmt.Println(count(before), count(state))

	// The same delta does not apply twice: the engine is no longer at the
	// state the delta starts from.
	err = state.ApplyDelta(bytes.NewReader(delta.Bytes()))
	fmt.Println(err != nil)
	// Output:
	// 1 2
	// true
}

// A set with a hash key finds an element by its key fields, as Java's
// findElement does.
func ExampleSetState_FindElement() {
	state, err := read.ReadSnapshot(publishedSnapshot(Movie{ID: 1, Title: "The Matrix",
		Cast: []Actor{{1, "Keanu Reeves"}, {2, "Carrie-Anne Moss"}, {3, "Laurence Fishburne"}}}))
	if err != nil {
		panic(err)
	}
	movies, _ := state.Type("Movie")
	casts, _ := state.Type("SetOfActor")
	actors, _ := state.Type("Actor")

	// SetOfActor is hashed by Actor's primary key, id.
	fmt.Println(casts.Schema)
	cast, _ := movies.Object.ReadOrdinal(0, "cast")
	if a, ok := casts.Set.FindElement(cast, int64(2)); ok {
		name, _ := actors.Object.ReadString(a, "name")
		fmt.Println(name)
	}
	_, ok := casts.Set.FindElement(cast, int64(4))
	fmt.Println(ok)
	// Output:
	// SetOfActor Set<Actor> @HashKey(id);
	// Carrie-Anne Moss
	// false
}

// A map hashed by a field of its key type finds a value by that field.
func ExampleMapState_FindValue() {
	type Movie struct {
		ID      int64            `hollow:"id,key"`
		Ratings map[string]int32 `hollow:"ratings"`
	}
	engine := write.New()
	if _, err := write.AddStruct(engine, Movie{ID: 1, Ratings: map[string]int32{"imdb": 87, "critics": 83}}); err != nil {
		panic(err)
	}
	var blob bytes.Buffer
	if err := engine.WriteSnapshot(&blob); err != nil {
		panic(err)
	}
	state, err := read.ReadSnapshot(&blob)
	if err != nil {
		panic(err)
	}
	ratings, _ := state.Type("MapOfStringToInteger")
	integers, _ := state.Type("Integer")
	fmt.Println(ratings.Schema)
	if v, ok := ratings.Map.FindValue(0, "imdb"); ok {
		rating, _ := integers.Object.ReadInt(v, "value")
		fmt.Println(rating)
	}
	// Output:
	// MapOfStringToInteger Map<String,Integer> @HashKey(value);
	// 87
}

// FindElementFunc looks up a key of any shape without allocating: the hash
// is built with KeyHash and the match with the HashKey's typed methods.
func ExampleSetState_FindElementFunc() {
	state, err := read.ReadSnapshot(publishedSnapshot(Movie{ID: 1, Title: "The Matrix",
		Cast: []Actor{{1, "Keanu Reeves"}, {2, "Carrie-Anne Moss"}}}))
	if err != nil {
		panic(err)
	}
	casts, _ := state.Type("SetOfActor")
	actors, _ := state.Type("Actor")
	key := casts.Set.HashKey()

	id := int64(1)
	a, ok := casts.Set.FindElementFunc(0, read.KeyHash(0).Long(id), func(element int32) bool {
		return key.MatchLong(0, element, id)
	})
	name, _ := actors.Object.ReadString(a, "name")
	fmt.Println(name, ok)
	// Output:
	// Keanu Reeves true
}

// A filter keeps only part of a data set in memory: here two fields of
// Movie, and none of the types its cast references.
func ExampleReadSnapshotWithFilter() {
	filter := read.NewTypeFilter().
		ExcludeAll().
		IncludeField("Movie", "id").
		IncludeField("Movie", "title").
		Build()
	state, err := read.ReadSnapshotWithFilter(publishedSnapshot(
		Movie{ID: 1, Title: "The Matrix", Cast: []Actor{{1, "Keanu Reeves"}}}), filter)
	if err != nil {
		panic(err)
	}
	for _, t := range state.Types {
		fmt.Println(t.Schema)
	}
	// Output:
	// Movie @PrimaryKey(id) {
	// 	long id;
	// 	string title;
	// }
}
