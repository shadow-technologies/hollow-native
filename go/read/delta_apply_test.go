package read_test

import (
	"bytes"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func TestApplyGoProducedDelta(t *testing.T) {
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
		{Name: "rating", Type: schema.Int},
	}, "id"))

	previous := write.New()
	if err := previous.AddType(movieSchema); err != nil {
		t.Fatalf("previous AddType() error = %v", err)
	}
	title0, err := previous.AddString("Go title")
	if err != nil {
		t.Fatalf("previous AddString() error = %v", err)
	}
	if _, err := previous.Add("Movie", write.Record{"id": int64(7), "title": write.Ref(title0), "rating": int32(42)}); err != nil {
		t.Fatalf("previous Add() error = %v", err)
	}

	current := write.New()
	if err := current.AddType(movieSchema); err != nil {
		t.Fatalf("current AddType() error = %v", err)
	}
	curTitle0, err := current.AddString("Go title")
	if err != nil {
		t.Fatalf("current AddString() error = %v", err)
	}
	curTitle1, err := current.AddString("Delta title")
	if err != nil {
		t.Fatalf("current AddString() error = %v", err)
	}
	if _, err := current.Add("Movie", write.Record{"id": int64(7), "title": write.Ref(curTitle0), "rating": int32(42)}); err != nil {
		t.Fatalf("current Add() first error = %v", err)
	}
	if _, err := current.Add("Movie", write.Record{"id": int64(8), "title": write.Ref(curTitle1), "rating": int32(84)}); err != nil {
		t.Fatalf("current Add() second error = %v", err)
	}

	var snapshot bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	engine, err := read.ReadSnapshot(bytes.NewReader(snapshot.Bytes()))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	var delta bytes.Buffer
	if err := current.WriteDeltaFrom(previous, &delta); err != nil {
		t.Fatalf("WriteDeltaFrom() error = %v", err)
	}
	if err := engine.ApplyDelta(bytes.NewReader(delta.Bytes())); err != nil {
		t.Fatalf("ApplyDelta() error = %v", err)
	}

	movieType, _ := engine.Type("Movie")
	id, ok := movieType.Object.ReadLong(1, "id")
	if !ok || id != 8 {
		t.Fatalf("Movie[1].id = %d/%v, want 8/true", id, ok)
	}
	titleOrdinal, ok := movieType.Object.ReadOrdinal(1, "title")
	if !ok {
		t.Fatalf("Movie[1].title ordinal missing")
	}
	stringType, _ := engine.Type("String")
	title, ok := stringType.Object.ReadString(titleOrdinal, "value")
	if !ok || title != "Delta title" {
		t.Fatalf("String[%d].value = %q/%v, want Delta title/true", titleOrdinal, title, ok)
	}
}

func TestApplyJavaStyleObjectReplacementDelta(t *testing.T) {
	previous, current := mutationFixtureEngines(t)
	var snapshot bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	engine, err := read.ReadSnapshot(bytes.NewReader(snapshot.Bytes()))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	var delta bytes.Buffer
	if err := current.WriteDeltaFrom(previous, &delta); err != nil {
		t.Fatalf("WriteDeltaFrom() error = %v", err)
	}
	if err := engine.ApplyDelta(bytes.NewReader(delta.Bytes())); err != nil {
		t.Fatalf("ApplyDelta() error = %v", err)
	}
	movieType, _ := engine.Type("Movie")
	rating, ok := movieType.Object.ReadInt(0, "rating")
	if !ok || rating != 420 {
		t.Fatalf("Movie[0].rating = %d/%v, want 420/true", rating, ok)
	}
}

func TestApplyGoProducedShardedObjectDelta(t *testing.T) {
	previous, current := shardedMutationFixtureEngines(t, 4)
	var snapshot bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	engine, err := read.ReadSnapshot(bytes.NewReader(snapshot.Bytes()))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	var delta bytes.Buffer
	if err := current.WriteDeltaFrom(previous, &delta); err != nil {
		t.Fatalf("WriteDeltaFrom() error = %v", err)
	}
	if err := engine.ApplyDelta(bytes.NewReader(delta.Bytes())); err != nil {
		t.Fatalf("ApplyDelta() error = %v", err)
	}
	typ, _ := engine.Type("Movie")
	if typ.NumShards != 4 {
		t.Fatalf("Movie NumShards = %d, want 4", typ.NumShards)
	}
	idx, err := index.NewUniqueKey(engine, "Movie", "id")
	if err != nil {
		t.Fatalf("NewUniqueKey() error = %v", err)
	}
	ordinal, ok := idx.Find(int64(3))
	if !ok {
		t.Fatalf("id 3 missing after delta")
	}
	rating, ok := typ.Object.ReadInt(ordinal, "rating")
	if !ok || rating != 999 {
		t.Fatalf("Movie[id=3].rating = %d/%v, want 999/true", rating, ok)
	}
	if _, ok := idx.Find(int64(5)); ok {
		t.Fatalf("id 5 should be removed")
	}
	ordinal, ok = idx.Find(int64(8))
	if !ok {
		t.Fatalf("id 8 missing after delta")
	}
	rating, ok = typ.Object.ReadInt(ordinal, "rating")
	if !ok || rating != 80 {
		t.Fatalf("Movie[id=8].rating = %d/%v, want 80/true", rating, ok)
	}
}

func mutationFixtureEngines(t *testing.T) (*write.Engine, *write.Engine) {
	t.Helper()
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "rating", Type: schema.Int},
	}, "id"))
	previous := write.New()
	if err := previous.AddType(movieSchema); err != nil {
		t.Fatalf("previous AddType() error = %v", err)
	}
	if _, err := previous.Add("Movie", write.Record{"id": int64(7), "rating": int32(42)}); err != nil {
		t.Fatalf("previous Add() error = %v", err)
	}
	current := write.New()
	if err := current.AddType(movieSchema); err != nil {
		t.Fatalf("current AddType() error = %v", err)
	}
	if _, err := current.Add("Movie", write.Record{"id": int64(70), "rating": int32(420)}); err != nil {
		t.Fatalf("current Add() error = %v", err)
	}
	return previous, current
}

func shardedMutationFixtureEngines(t *testing.T, numShards int32) (*write.Engine, *write.Engine) {
	t.Helper()
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "rating", Type: schema.Int},
	}, "id"))
	previous := write.New()
	if err := previous.AddTypeWithShards(movieSchema, numShards); err != nil {
		t.Fatalf("previous AddTypeWithShards() error = %v", err)
	}
	for id := int64(0); id < 8; id++ {
		if _, err := previous.Add("Movie", write.Record{
			"id":     id,
			"rating": int32(id * 10),
		}); err != nil {
			t.Fatalf("previous Add(id=%d) error = %v", id, err)
		}
	}
	current := write.New()
	if err := current.AddTypeWithShards(movieSchema, numShards); err != nil {
		t.Fatalf("current AddTypeWithShards() error = %v", err)
	}
	for id := int64(0); id < 9; id++ {
		if id == 5 {
			continue
		}
		rating := int32(id * 10)
		if id == 3 {
			rating = 999
		}
		if _, err := current.Add("Movie", write.Record{
			"id":     id,
			"rating": rating,
		}); err != nil {
			t.Fatalf("current Add(id=%d) error = %v", id, err)
		}
	}
	return previous, current
}

func must(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}
