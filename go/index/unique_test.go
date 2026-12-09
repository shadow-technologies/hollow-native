package index

import (
	"bytes"
	"os"
	"path/filepath"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func TestUniqueKeyFindsJavaFixtureRecord(t *testing.T) {
	engine := loadJavaFixtureEngine(t)
	idx, err := NewUniqueKey(engine, "MovieRecord", "id")
	if err != nil {
		t.Fatalf("NewUniqueKey() error = %v", err)
	}
	ordinal, ok := idx.Find(int64(2))
	if !ok || ordinal != 1 {
		t.Fatalf("Find(2) = %d/%v, want 1/true", ordinal, ok)
	}
	ordinal, ok = idx.Find(int32(2))
	if !ok || ordinal != 1 {
		t.Fatalf("Find(int32(2)) = %d/%v, want 1/true", ordinal, ok)
	}
	ordinal, ok = idx.Find(int(2))
	if !ok || ordinal != 1 {
		t.Fatalf("Find(int(2)) = %d/%v, want 1/true", ordinal, ok)
	}
}

func TestUniqueKeyFindsNestedReferencePath(t *testing.T) {
	engine := loadJavaFixtureEngine(t)
	idx, err := NewUniqueKey(engine, "MovieRecord", "title.value")
	if err != nil {
		t.Fatalf("NewUniqueKey() error = %v", err)
	}
	ordinal, ok := idx.Find("Second")
	if !ok || ordinal != 1 {
		t.Fatalf("Find(Second) = %d/%v, want 1/true", ordinal, ok)
	}
}

func TestUniqueKeySupportsCompositeFieldsWithReferencePaths(t *testing.T) {
	engine := loadJavaFixtureEngine(t)
	idx, err := NewUniqueKey(engine, "MovieRecord", "rating", "title.value")
	if err != nil {
		t.Fatalf("NewUniqueKey() error = %v", err)
	}
	ordinal, ok := idx.Find(int32(200), "Second")
	if !ok || ordinal != 1 {
		t.Fatalf("Find(200, Second) = %d/%v, want 1/true", ordinal, ok)
	}
	if _, ok := idx.Find(int32(200), "Missing"); ok {
		t.Fatalf("Find(200, Missing) unexpectedly matched")
	}
}

func TestUniqueKeyDuplicateAndRecordKeyIntrospection(t *testing.T) {
	engine := duplicateUniqueKeyEngine(t)
	idx, err := NewUniqueKey(engine, "Movie", "id")
	if err != nil {
		t.Fatalf("NewUniqueKey() error = %v", err)
	}
	if idx.TypeName() != "Movie" {
		t.Fatalf("TypeName() = %q, want Movie", idx.TypeName())
	}
	fields := idx.Fields()
	if len(fields) != 1 || fields[0] != "id" {
		t.Fatalf("Fields() = %v, want [id]", fields)
	}
	if !idx.ContainsDuplicates() {
		t.Fatalf("ContainsDuplicates() = false, want true")
	}
	duplicates := idx.DuplicateKeys(0)
	if len(duplicates) != 1 {
		t.Fatalf("len(DuplicateKeys(0)) = %d, want 1", len(duplicates))
	}
	if duplicates[0].Count != 2 {
		t.Fatalf("DuplicateKeys(0)[0].Count = %d, want 2", duplicates[0].Count)
	}
	if len(duplicates[0].Key) != 1 || duplicates[0].Key[0] != int64(1) {
		t.Fatalf("DuplicateKeys(0)[0].Key = %v, want [1]", duplicates[0].Key)
	}
	if duplicates := idx.DuplicateKeys(1); len(duplicates) != 1 {
		t.Fatalf("len(DuplicateKeys(1)) = %d, want 1", len(duplicates))
	}
	key, ok := idx.RecordKey(0)
	if !ok || len(key) != 1 || key[0] != int64(1) {
		t.Fatalf("RecordKey(0) = %v/%v, want [1]/true", key, ok)
	}
	if _, ok := idx.RecordKey(99); ok {
		t.Fatalf("RecordKey(99) = true, want false")
	}
	if footprint := idx.ApproxHeapFootprintInBytes(); footprint <= 0 {
		t.Fatalf("ApproxHeapFootprintInBytes() = %d, want > 0", footprint)
	}
}

func loadJavaFixtureEngine(t *testing.T) read.Engine {
	t.Helper()
	f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin"))
	if err != nil {
		t.Fatalf("open Java snapshot fixture: %v", err)
	}
	defer f.Close()
	engine, err := read.ReadSnapshot(f)
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	return engine
}

func duplicateUniqueKeyEngine(t *testing.T) read.Engine {
	t.Helper()
	writer := write.New()
	movieSchema := mustUniqueSchema(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "rating", Type: schema.Int},
	}, "id"))
	if err := writer.AddType(movieSchema); err != nil {
		t.Fatalf("AddType(Movie) error = %v", err)
	}
	if _, err := writer.Add("Movie", write.Record{"id": int64(1), "rating": int32(10)}); err != nil {
		t.Fatalf("Add(Movie 1a) error = %v", err)
	}
	if _, err := writer.Add("Movie", write.Record{"id": int64(1), "rating": int32(20)}); err != nil {
		t.Fatalf("Add(Movie 1b) error = %v", err)
	}
	if _, err := writer.Add("Movie", write.Record{"id": int64(2), "rating": int32(30)}); err != nil {
		t.Fatalf("Add(Movie 2) error = %v", err)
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

func mustUniqueSchema(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}
