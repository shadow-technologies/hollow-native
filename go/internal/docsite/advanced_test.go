// SPDX-License-Identifier: Apache-2.0

package docsite

// Examples of the low-level write API (docs/go/add-records.md), populated
// ordinals (docs/go/state-engines.md), shard counts (docs/go/production.md)
// and the record layout (docs/reference/in-memory-layout.md).

import (
	"bytes"
	"context"
	"fmt"
	"io"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

const castSchemaText = `
Actor @PrimaryKey(actorId) {
	long actorId;
	string actorName;
}

CastByName Set<Actor> @HashKey(actorName);
`

func newCastEngine() (*write.Engine, error) {
	schemas, err := schema.ParseAll(castSchemaText)
	if err != nil {
		return nil, err
	}
	engine := write.New()
	for _, s := range schemas {
		if err := engine.AddType(s); err != nil {
			return nil, err
		}
	}
	return engine, nil
}

func addCast(engine *write.Engine, actors []Actor) (int32, error) {
	record, err := engine.NewObjectRecord("Actor")
	if err != nil {
		return -1, err
	}
	var elements []write.Ref
	for _, a := range actors {
		record.Reset()
		record.SetLong("actorId", a.ActorID)
		record.SetString("actorName", a.ActorName)
		ordinal, err := engine.AddObject(record)
		if err != nil {
			return -1, err
		}
		elements = append(elements, write.Ref(ordinal))
	}
	return engine.AddSet("CastByName", elements)
}

func findActorID(engine read.Engine, cast int32, name string) (int64, bool) {
	sets, ok1 := engine.Type("CastByName")
	actors, ok2 := engine.Type("Actor")
	if !ok1 || !ok2 {
		return 0, false
	}
	actor, ok := sets.Set.FindElement(cast, name)
	if !ok {
		return 0, false
	}
	return actors.Object.ReadLong(actor, "actorId")
}

// removedRecords counts the records of a type that the cycle which produced
// state removed. Call it from a validator or a listener of that cycle.
func removedRecords(state *producer.ReadState, typeName string) int {
	current := state.PopulatedOrdinals(typeName)
	removed := 0
	for ordinal := range read.PopulatedOrdinals(state.PreviousOrdinals(typeName)) {
		word, bit := int(ordinal/64), uint(ordinal%64)
		if word >= len(current) || current[word]&(1<<bit) == 0 {
			removed++
		}
	}
	return removed
}

func pinMovieShards(p *producer.Producer, shards int32) error {
	schemas, err := write.StructSchemas(Movie{})
	if err != nil {
		return err
	}
	for _, s := range schemas {
		if s.Name == "Movie" {
			if err := p.WriteEngine().AddTypeWithShards(s, shards); err != nil {
				return err
			}
		}
	}
	return p.InitializeDataModelFromStructs(Movie{})
}

func printRecordLayout(w io.Writer, engine read.Engine) {
	movies, ok := engine.Type("Movie")
	if !ok {
		return
	}
	shard := movies.Object.Shards[0]
	for i, field := range movies.Schema.Fields {
		fmt.Fprintf(w, "%s: %d bits\n", field.Name, shard.BitsPerField[i])
	}
	fmt.Fprintf(w, "record: %d bits\n", shard.BitsPerRecord)
}

func TestAdvancedTopics(t *testing.T) {
	var out bytes.Buffer

	// A set hashed by a key the struct mapping cannot declare.
	engine, err := newCastEngine()
	if err != nil {
		t.Fatal(err)
	}
	cast, err := addCast(engine, moviesWithActors[0].Actors)
	if err != nil {
		t.Fatal(err)
	}
	var snapshot bytes.Buffer
	if err := engine.WriteSnapshot(&snapshot); err != nil {
		t.Fatal(err)
	}
	readEngine, err := read.ReadSnapshot(&snapshot)
	if err != nil {
		t.Fatal(err)
	}
	if id, ok := findActorID(readEngine, cast, "Hugo Weaving"); ok {
		fmt.Fprintln(&out, "Hugo Weaving has id", id)
	}

	// Previous and populated ordinals in a validator.
	ctx := context.Background()
	dir := t.TempDir()
	publisher, err := producer.NewFilesystemPublisher(dir)
	if err != nil {
		t.Fatal(err)
	}
	removed := -1
	p, err := producer.New(publisher, producer.WithValidator(producer.NamedValidator("removals",
		func(_ context.Context, state *producer.ReadState) error {
			removed = removedRecords(state, "Movie")
			return nil
		})))
	if err != nil {
		t.Fatal(err)
	}
	if err := pinMovieShards(p, 4); err != nil {
		t.Fatal(err)
	}
	if _, err := publishMovies(ctx, p, movies); err != nil {
		t.Fatal(err)
	}
	if _, err := publishMovies(ctx, p, updatedMovies); err != nil {
		t.Fatal(err)
	}
	fmt.Fprintln(&out, "movies removed by the last cycle:", removed)

	c, err := consumer.New(consumer.FilesystemRetriever{Root: dir})
	if err != nil {
		t.Fatal(err)
	}
	if err := c.Refresh(ctx); err != nil {
		t.Fatal(err)
	}
	movieType, _ := c.Engine().Type("Movie")
	fmt.Fprintln(&out, "Movie shards:", movieType.NumShards)
	checkOutput(t, "advanced", out.String())

	// The layout of the catalog's movies.
	catalogEngine := write.New()
	var catalogSnapshot bytes.Buffer
	if err := writeSnapshot(&catalogSnapshot, catalogEngine, catalog); err != nil {
		t.Fatal(err)
	}
	catalogRead, err := read.ReadSnapshot(&catalogSnapshot)
	if err != nil {
		t.Fatal(err)
	}
	out.Reset()
	printRecordLayout(&out, catalogRead)
	checkOutput(t, "layout", out.String())
}
