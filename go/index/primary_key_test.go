// SPDX-License-Identifier: Apache-2.0

package index

import (
	"bytes"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func TestPrimaryKeyFindsJavaFixtureRecord(t *testing.T) {
	engine := loadJavaFixtureEngine(t)
	pk, err := NewPrimaryKey(engine, "MovieRecord")
	if err != nil {
		t.Fatalf("NewPrimaryKey() error = %v", err)
	}
	fields := pk.Fields()
	if len(fields) != 1 || fields[0] != "id" {
		t.Fatalf("Fields() = %v, want [id]", fields)
	}
	ordinal, ok := pk.Find(int64(2))
	if !ok || ordinal != 1 {
		t.Fatalf("Find(2) = %d/%v, want 1/true", ordinal, ok)
	}
}

func TestPrimaryKeyRequireErrorsWhenMissing(t *testing.T) {
	engine := loadJavaFixtureEngine(t)
	pk, err := NewPrimaryKey(engine, "MovieRecord")
	if err != nil {
		t.Fatalf("NewPrimaryKey() error = %v", err)
	}
	if _, err := pk.Require(int64(999)); err == nil {
		t.Fatalf("Require(999) error = nil, want error")
	}
}

func TestPrimaryKeySupportsCompositeSchemaPrimaryKey(t *testing.T) {
	engine := compositePrimaryKeyEngine(t)
	pk, err := NewPrimaryKey(engine, "Movie")
	if err != nil {
		t.Fatalf("NewPrimaryKey() error = %v", err)
	}
	ordinal, ok := pk.Find(int64(1), "eu")
	if !ok || ordinal != 1 {
		t.Fatalf("Find(1, eu) = %d/%v, want 1/true", ordinal, ok)
	}
}

func TestPrimaryKeyRejectsTypeWithoutPrimaryKey(t *testing.T) {
	engine := compositePrimaryKeyEngine(t)
	if _, err := NewPrimaryKey(engine, "String"); err == nil {
		t.Fatalf("NewPrimaryKey(String) error = nil, want missing primary key error")
	}
}

func TestPrimaryKeyDuplicateAndRecordKeyIntrospection(t *testing.T) {
	engine := duplicateUniqueKeyEngine(t)
	pk, err := NewPrimaryKey(engine, "Movie")
	if err != nil {
		t.Fatalf("NewPrimaryKey() error = %v", err)
	}
	if pk.TypeName() != "Movie" {
		t.Fatalf("TypeName() = %q, want Movie", pk.TypeName())
	}
	if !pk.ContainsDuplicates() {
		t.Fatalf("ContainsDuplicates() = false, want true")
	}
	duplicates := pk.DuplicateKeys(0)
	if len(duplicates) != 1 {
		t.Fatalf("len(DuplicateKeys(0)) = %d, want 1", len(duplicates))
	}
	if duplicates[0].Count != 2 {
		t.Fatalf("DuplicateKeys(0)[0].Count = %d, want 2", duplicates[0].Count)
	}
	recordKey, ok := pk.RecordKey(0)
	if !ok || len(recordKey) != 1 || recordKey[0] != int64(1) {
		t.Fatalf("RecordKey(0) = %v/%v, want [1]/true", recordKey, ok)
	}
	if footprint := pk.ApproxHeapFootprintInBytes(); footprint <= 0 {
		t.Fatalf("ApproxHeapFootprintInBytes() = %d, want > 0", footprint)
	}
}

func compositePrimaryKeyEngine(t *testing.T) read.Engine {
	t.Helper()
	engine := write.New()
	movieSchema := mustPrimaryKeySchema(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "region", Type: schema.String},
		{Name: "rating", Type: schema.Int},
	}, "id", "region"))
	if err := engine.AddType(movieSchema); err != nil {
		t.Fatalf("AddType() error = %v", err)
	}
	if _, err := engine.Add("Movie", write.Record{"id": int64(1), "region": "us", "rating": int32(10)}); err != nil {
		t.Fatalf("Add(us) error = %v", err)
	}
	if _, err := engine.Add("Movie", write.Record{"id": int64(1), "region": "eu", "rating": int32(20)}); err != nil {
		t.Fatalf("Add(eu) error = %v", err)
	}
	var snapshot bytes.Buffer
	if err := engine.WriteSnapshot(&snapshot); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	readEngine, err := read.ReadSnapshot(bytes.NewReader(snapshot.Bytes()))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	return readEngine
}

func mustPrimaryKeySchema(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}
