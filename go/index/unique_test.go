// SPDX-License-Identifier: Apache-2.0

package index

import (
	"bytes"
	"errors"
	"math"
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

// nullableKeyEngine holds a K with every field set (ordinal 0) and one with
// every field null (ordinal 1).
func nullableKeyEngine(t *testing.T) read.Engine {
	t.Helper()
	writer := write.New()
	for _, s := range []schema.Schema{
		mustUniqueSchema(schema.Object("Other", []schema.Field{{Name: "v", Type: schema.Int}})),
		mustUniqueSchema(schema.Object("K", []schema.Field{
			{Name: "i", Type: schema.Int},
			{Name: "l", Type: schema.Long},
			{Name: "b", Type: schema.Boolean},
			{Name: "f", Type: schema.Float},
			{Name: "d", Type: schema.Double},
			{Name: "s", Type: schema.String},
			{Name: "y", Type: schema.Bytes},
			{Name: "r", Type: schema.Reference, ReferencedType: "Other"},
		})),
	} {
		if err := writer.AddType(s); err != nil {
			t.Fatal(err)
		}
	}
	other, err := writer.Add("Other", write.Record{"v": int32(7)})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := writer.Add("K", write.Record{"i": int32(1), "l": int64(2), "b": true, "f": float32(1.5),
		"d": 2.5, "s": "x", "y": []byte{1}, "r": write.Ref(other)}); err != nil {
		t.Fatal(err)
	}
	if _, err := writer.Add("K", write.Record{}); err != nil {
		t.Fatal(err)
	}
	var snapshot bytes.Buffer
	if err := writer.WriteSnapshot(&snapshot); err != nil {
		t.Fatal(err)
	}
	engine, err := read.ReadSnapshot(bytes.NewReader(snapshot.Bytes()))
	if err != nil {
		t.Fatal(err)
	}
	return engine
}

// A key read with RecordKey is found again with Find, except where Java's
// getMatchingOrdinal rejects it: a null of a field other than BOOLEAN and
// STRING, which CheckKey reports.
func TestRecordKeyRoundTripsThroughFindAsInJava(t *testing.T) {
	engine := nullableKeyEngine(t)
	for _, field := range []string{"i", "l", "b", "f", "d", "s", "y", "r!"} {
		idx, err := NewUniqueKey(engine, "K", field)
		if err != nil {
			t.Fatalf("%s: %v", field, err)
		}
		for ordinal := int32(0); ordinal < 2; ordinal++ {
			key, ok := idx.RecordKey(ordinal)
			if !ok {
				t.Fatalf("%s: RecordKey(%d) found no record", field, ordinal)
			}
			nullLookedUp := field == "b" || field == "s"
			err := idx.CheckKey(key...)
			found, ok := idx.Find(key...)
			switch {
			case key[0] != nil || nullLookedUp:
				if err != nil || !ok || found != ordinal {
					t.Errorf("%s: key %v of record %d: CheckKey = %v, Find = %d/%t", field, key, ordinal, err, found, ok)
				}
			default:
				if !errors.Is(err, ErrNullKeyValue) || ok {
					t.Errorf("%s: null key of record %d: CheckKey = %v, Find = %d/%t; want ErrNullKeyValue and nothing found", field, ordinal, err, found, ok)
				}
			}
		}
	}
	// The values Hollow reads nulls as find the null record.
	for field, null := range map[string]any{"i": int32(math.MinInt32), "l": int64(math.MinInt64), "r!": -1} {
		idx, err := NewUniqueKey(engine, "K", field)
		if err != nil {
			t.Fatal(err)
		}
		if err := idx.CheckKey(null); err != nil {
			t.Errorf("%s: CheckKey(%v) = %v", field, null, err)
		}
		if found, ok := idx.Find(null); !ok || found != 1 {
			t.Errorf("%s: Find(%v) = %d/%t, want 1/true", field, null, found, ok)
		}
	}
	idx, err := NewUniqueKey(engine, "K", "i", "s")
	if err != nil {
		t.Fatal(err)
	}
	for _, key := range [][]any{{int32(1)}, {"x", "x"}, {1.5, "x"}} {
		if err := idx.CheckKey(key...); err == nil || errors.Is(err, ErrNullKeyValue) {
			t.Errorf("CheckKey(%v) = %v, want a key error", key, err)
		}
	}
	if err := idx.CheckKey(int64(1), "x"); err != nil {
		t.Errorf("CheckKey(1, x) = %v", err)
	}
	fidx, err := NewUniqueKey(engine, "K", "f")
	if err != nil {
		t.Fatal(err)
	}
	if err := fidx.CheckKey(math.NaN()); err != nil {
		t.Errorf("CheckKey(NaN) = %v; NaN is a key that matches nothing", err)
	}
}

// A key path through a null reference cannot be indexed; the error carries
// Java's message (HollowPrimaryKeyIndex, as of upstream 6f9a6e56f).
func TestUniqueKeyRejectsAKeyPathThroughANullReference(t *testing.T) {
	_, err := NewUniqueKey(nullableKeyEngine(t), "K", "r.v")
	var nullErr *NullKeyFieldError
	if !errors.As(err, &nullErr) {
		t.Fatalf("NewUniqueKey() error = %v, want a NullKeyFieldError", err)
	}
	if got, want := err.Error(), `Cannot hash null primary-key field "r.v" in type K at ordinal 1`; got != want {
		t.Fatalf("error %q, want %q", got, want)
	}
}
