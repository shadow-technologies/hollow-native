// SPDX-License-Identifier: Apache-2.0

package write_test

import (
	"bytes"
	"fmt"
	"io"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// A state built from schemas and object records, written as a snapshot and
// read back.
func Example() {
	schemas, err := schema.ParseAll(`
		Movie @PrimaryKey(id) { long id; string title; int year; }
	`)
	if err != nil {
		panic(err)
	}
	engine := write.New()
	for _, s := range schemas {
		if err := engine.AddType(s); err != nil {
			panic(err)
		}
	}

	// One ObjectRecord is reused for every record.
	movie, err := engine.NewObjectRecord("Movie")
	if err != nil {
		panic(err)
	}
	for i, title := range []string{"The Matrix", "Inception"} {
		movie.Reset()
		movie.SetLong("id", int64(i+1))
		movie.SetString("title", title)
		movie.SetInt("year", int32(1999+11*i))
		if _, err := engine.AddObject(movie); err != nil {
			panic(err)
		}
	}

	var snapshot bytes.Buffer
	if err := engine.WriteSnapshot(&snapshot); err != nil {
		panic(err)
	}
	engine.PrepareForNextCycle()

	state, err := read.ReadSnapshot(&snapshot)
	if err != nil {
		panic(err)
	}
	movies, _ := state.Type("Movie")
	for ordinal := range movies.Object.Ordinals() {
		title, _ := movies.Object.ReadString(ordinal, "title")
		year, _ := movies.Object.ReadInt(ordinal, "year")
		fmt.Println(ordinal, title, year)
	}
	// Output:
	// 0 The Matrix 1999
	// 1 Inception 2010
}

// Go structs are added with everything they reference; the types they map to
// are registered on first use.
func ExampleAddStruct() {
	type Actor struct {
		ID   int64  `hollow:"id,key"`
		Name string `hollow:"name"`
	}
	type Movie struct {
		ID    int64   `hollow:"id,key"`
		Title string  `hollow:"title,inline"`
		Cast  []Actor `hollow:"cast"`
	}
	engine := write.New()
	keanu := Actor{ID: 10, Name: "Keanu Reeves"}
	for _, m := range []Movie{
		{ID: 1, Title: "The Matrix", Cast: []Actor{keanu, {ID: 11, Name: "Carrie-Anne Moss"}}},
		{ID: 2, Title: "John Wick", Cast: []Actor{keanu}},
	} {
		if _, err := write.AddStruct(engine, m); err != nil {
			panic(err)
		}
	}
	// Keanu Reeves and his name are stored once.
	for _, s := range engine.Schemas() {
		fmt.Println(s.Name, engine.PopulatedCount(s.Name))
	}
	// Output:
	// String 2
	// Actor 2
	// ListOfActor 2
	// Movie 2
}

// A Record gives an object record as a map from field name to value, which
// is convenient in tests and tools.
func ExampleEngine_Add() {
	engine := write.New()
	movie, _ := schema.Parse(`Movie { long id; string title; }`)
	if err := engine.AddType(movie); err != nil {
		panic(err)
	}
	first, _ := engine.Add("Movie", write.Record{"id": int64(1), "title": "The Matrix"})
	again, _ := engine.Add("Movie", write.Record{"id": int64(1), "title": "The Matrix"})
	other, _ := engine.Add("Movie", write.Record{"id": int64(2)}) // title is null
	fmt.Println(first, again, other)

	_, err := engine.Add("Movie", write.Record{"id": "one"})
	fmt.Println(err)
	// Output:
	// 0 0 1
	// field Movie.id: long field cannot hold string
}

// Two cycles: the second writes a delta, which a consumer applies to the
// first state. Records that stay keep their ordinals.
func ExampleEngine_WriteDelta() {
	engine := write.New()
	movieSchema, _ := schema.Parse(`Movie @PrimaryKey(id) { long id; string title; }`)
	if err := engine.AddType(movieSchema); err != nil {
		panic(err)
	}
	type movie struct {
		id    int64
		title string
	}
	cycle := func(movies []movie, writeBlob func(io.Writer) error) *bytes.Buffer {
		for _, m := range movies {
			if _, err := engine.Add("Movie", write.Record{"id": m.id, "title": m.title}); err != nil {
				panic(err)
			}
		}
		var blob bytes.Buffer
		if err := writeBlob(&blob); err != nil {
			panic(err)
		}
		engine.PrepareForNextCycle()
		return &blob
	}

	snapshot := cycle([]movie{{1, "The Matrix"}, {2, "Heat"}}, engine.WriteSnapshot)
	delta := cycle([]movie{{3, "Inception"}, {1, "The Matrix"}}, engine.WriteDelta)

	state, err := read.ReadSnapshot(snapshot)
	if err != nil {
		panic(err)
	}
	if err := state.ApplyDelta(delta); err != nil {
		panic(err)
	}
	movies, _ := state.Type("Movie")
	for ordinal := range movies.Object.Ordinals() {
		title, _ := movies.Object.ReadString(ordinal, "title")
		fmt.Println(ordinal, title)
	}
	// Output:
	// 0 The Matrix
	// 2 Inception
}

// An incremental cycle: instead of adding the whole state, the changes to
// the previous state are given by primary key.
func ExampleMutations() {
	type Movie struct {
		ID    int64  `hollow:"id,key"`
		Title string `hollow:"title,inline"`
	}
	engine := write.New()
	if err := write.RegisterStructTypes(engine, Movie{}); err != nil {
		panic(err)
	}
	var snapshot bytes.Buffer
	apply := func(change func(m *write.Mutations) error) {
		m := engine.NewMutations()
		if err := change(m); err != nil {
			panic(err)
		}
		if err := engine.ApplyMutations(m); err != nil {
			panic(err)
		}
		snapshot.Reset()
		if err := engine.WriteSnapshot(&snapshot); err != nil {
			panic(err)
		}
		engine.PrepareForNextCycle()
	}
	addOrModify := func(m *write.Mutations, movie Movie) error {
		f, err := write.FlatRecordFromStruct(engine, movie)
		if err != nil {
			return err
		}
		return m.AddOrModify(f)
	}

	apply(func(m *write.Mutations) error {
		if err := addOrModify(m, Movie{ID: 1, Title: "The Matrix"}); err != nil {
			return err
		}
		return addOrModify(m, Movie{ID: 2, Title: "Heat"})
	})
	apply(func(m *write.Mutations) error {
		if err := addOrModify(m, Movie{ID: 3, Title: "Inception"}); err != nil {
			return err
		}
		return m.Delete(write.RecordKey{Type: "Movie", Key: []any{int64(2)}})
	})

	state, err := read.ReadSnapshot(&snapshot)
	if err != nil {
		panic(err)
	}
	movies, _ := state.Type("Movie")
	for ordinal := range movies.Object.Ordinals() {
		id, _ := movies.Object.ReadLong(ordinal, "id")
		title, _ := movies.Object.ReadString(ordinal, "title")
		fmt.Println(id, title)
	}
	// Output:
	// 1 The Matrix
	// 3 Inception
}

// A FlatRecordWriter builds a record together with the records it
// references, here for an engine registered from schemas. Its records can be
// added to any engine with the same data model.
func ExampleFlatRecordWriter() {
	schemas, _ := schema.ParseAll(`
		Actor { string name; }
		Cast List<Actor>;
		Movie { long id; Cast cast; }
	`)
	engine := write.New()
	for _, s := range schemas {
		if err := engine.AddType(s); err != nil {
			panic(err)
		}
	}

	w := write.NewFlatRecordWriter(engine)
	actor, _ := w.NewObjectRecord("Actor")
	var cast []write.Ref
	for _, name := range []string{"Keanu Reeves", "Carrie-Anne Moss"} {
		actor.Reset()
		actor.SetString("name", name)
		ordinal, err := w.AddObject(actor)
		if err != nil {
			panic(err)
		}
		cast = append(cast, write.Ref(ordinal))
	}
	list, _ := w.AddList("Cast", cast)
	movie, _ := w.NewObjectRecord("Movie")
	movie.SetLong("id", 1)
	movie.SetReference("cast", list)
	if _, err := w.AddObject(movie); err != nil {
		panic(err)
	}
	flat, err := w.Generate()
	if err != nil {
		panic(err)
	}
	fmt.Println(flat.Type(), flat.NumRecords())

	ordinal, err := engine.AddFlatRecord(flat)
	if err != nil {
		panic(err)
	}
	fmt.Println(ordinal, engine.PopulatedCount("Actor"))
	// Output:
	// Movie 4
	// 0 2
}
