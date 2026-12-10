// SPDX-License-Identifier: Apache-2.0

package index

import (
	"bytes"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func TestHashIndexFindsOrdinalsByField(t *testing.T) {
	engine := loadJavaFixtureEngine(t)
	idx, err := NewHashIndex(engine, "MovieRecord", "", "rating")
	if err != nil {
		t.Fatalf("NewHashIndex() error = %v", err)
	}
	got := idx.FindOrdinals(int32(200))
	if len(got) != 1 || got[0] != 1 {
		t.Fatalf("FindOrdinals(200) = %v, want [1]", got)
	}
	got = idx.FindOrdinals(int64(200))
	if len(got) != 1 || got[0] != 1 {
		t.Fatalf("FindOrdinals(int64(200)) = %v, want [1]", got)
	}
}

// As in Java, a select path that ends at a value field selects the record
// holding the field.
func TestHashIndexSelectsTheRecordHoldingAValueField(t *testing.T) {
	engine := loadJavaFixtureEngine(t)
	idx, err := NewHashIndex(engine, "MovieRecord", "title.value", "rating")
	if err != nil {
		t.Fatalf("NewHashIndex() error = %v", err)
	}
	movies, _ := engine.Type("MovieRecord")
	title, _ := movies.Object.ReadOrdinal(1, "title")
	got := idx.Find(int32(200))
	if len(got) != 1 || got[0] != title {
		t.Fatalf("Find(200) = %v, want [%d]", got, title)
	}
}

func TestHashIndexSupportsCompositeNestedQueryPaths(t *testing.T) {
	engine := loadJavaFixtureEngine(t)
	idx, err := NewHashIndex(engine, "MovieRecord", "id", "rating", "title.value")
	if err != nil {
		t.Fatalf("NewHashIndex() error = %v", err)
	}
	got := idx.Find(int32(200), "Second")
	if len(got) != 1 || got[0] != int32(1) {
		t.Fatalf("Find(200, Second) = %v, want [1]", got)
	}
	if got := idx.Find(int32(200), "Missing"); len(got) != 0 {
		t.Fatalf("Find(200, Missing) = %v, want []", got)
	}
}

func TestHashIndexSupportsListAndMapFieldPaths(t *testing.T) {
	engine := collectionPathEngine(t)
	idx, err := NewHashIndex(engine, "Movie", "id", "actors.element.name.value")
	if err != nil {
		t.Fatalf("NewHashIndex(list path) error = %v", err)
	}
	got := idx.Find("alice")
	if len(got) != 1 || got[0] != int32(0) {
		t.Fatalf("Find(alice) = %v, want [0]", got)
	}
	idx, err = NewHashIndex(engine, "Movie", "id", "aliases.value.value")
	if err != nil {
		t.Fatalf("NewHashIndex(map path) error = %v", err)
	}
	got = idx.Find("ally")
	if len(got) != 1 || got[0] != int32(0) {
		t.Fatalf("Find(ally) = %v, want [0]", got)
	}
}

func TestHashIndexMetadataAndFootprint(t *testing.T) {
	engine := loadJavaFixtureEngine(t)
	idx, err := NewHashIndex(engine, "MovieRecord", "id", "rating", "title.value")
	if err != nil {
		t.Fatalf("NewHashIndex() error = %v", err)
	}
	if idx.TypeName() != "MovieRecord" {
		t.Fatalf("TypeName() = %q, want MovieRecord", idx.TypeName())
	}
	if idx.SelectPath() != "id" {
		t.Fatalf("SelectPath() = %q, want id", idx.SelectPath())
	}
	paths := idx.QueryPaths()
	if len(paths) != 2 || paths[0] != "rating" || paths[1] != "title.value" {
		t.Fatalf("QueryPaths() = %v, want [rating title.value]", paths)
	}
	if footprint := idx.ApproxHeapFootprintInBytes(); footprint <= 0 {
		t.Fatalf("ApproxHeapFootprintInBytes() = %d, want > 0", footprint)
	}
}

func collectionPathEngine(t *testing.T) read.Engine {
	t.Helper()
	writer := write.New()
	actorSchema := mustHashSchema(schema.Object("Actor", []schema.Field{
		{Name: "name", Type: schema.Reference, ReferencedType: "String"},
	}, "name"))
	actorListSchema := mustHashSchema(schema.List("ActorList", "Actor"))
	nameMapSchema := mustHashSchema(schema.Map("NameMap", "String", "String"))
	movieSchema := mustHashSchema(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "actors", Type: schema.Reference, ReferencedType: "ActorList"},
		{Name: "aliases", Type: schema.Reference, ReferencedType: "NameMap"},
	}, "id"))
	if err := writer.AddType(actorSchema); err != nil {
		t.Fatalf("AddType(Actor) error = %v", err)
	}
	if err := writer.AddType(actorListSchema); err != nil {
		t.Fatalf("AddType(ActorList) error = %v", err)
	}
	if err := writer.AddType(nameMapSchema); err != nil {
		t.Fatalf("AddType(NameMap) error = %v", err)
	}
	if err := writer.AddType(movieSchema); err != nil {
		t.Fatalf("AddType(Movie) error = %v", err)
	}
	alice, err := writer.AddString("alice")
	if err != nil {
		t.Fatalf("AddString(alice) error = %v", err)
	}
	nick, err := writer.AddString("nick")
	if err != nil {
		t.Fatalf("AddString(nick) error = %v", err)
	}
	ally, err := writer.AddString("ally")
	if err != nil {
		t.Fatalf("AddString(ally) error = %v", err)
	}
	actorOrdinal, err := writer.Add("Actor", write.Record{"name": write.Ref(alice)})
	if err != nil {
		t.Fatalf("Add(Actor) error = %v", err)
	}
	actorListOrdinal, err := writer.AddList("ActorList", []write.Ref{write.Ref(actorOrdinal)})
	if err != nil {
		t.Fatalf("AddList(ActorList) error = %v", err)
	}
	nameMapOrdinal, err := writer.AddMap("NameMap", []write.MapEntry{{
		Key:   write.Ref(nick),
		Value: write.Ref(ally),
	}})
	if err != nil {
		t.Fatalf("AddMap(NameMap) error = %v", err)
	}
	if _, err := writer.Add("Movie", write.Record{
		"id":      int64(1),
		"actors":  write.Ref(actorListOrdinal),
		"aliases": write.Ref(nameMapOrdinal),
	}); err != nil {
		t.Fatalf("Add(Movie) error = %v", err)
	}
	var snapshot bytes.Buffer
	if err := writer.WriteSnapshot(&snapshot); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	engine, err := read.ReadSnapshot(bytes.NewReader(snapshot.Bytes()))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	return engine
}

func mustHashSchema(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}
