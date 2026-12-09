package write

import (
	"bytes"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

func FuzzObjectSnapshotRoundTrip(f *testing.F) {
	f.Add(int64(1), int32(2), true, "one")
	f.Add(int64(-7), int32(-11), false, "unicode-é")
	f.Fuzz(func(t *testing.T, id int64, rating int32, active bool, title string) {
		engine := New()
		titleOrdinal, err := engine.AddString(title)
		if err != nil {
			t.Fatalf("AddString() error = %v", err)
		}
		objectSchema := must(schema.Object("FuzzRecord", []schema.Field{
			{Name: "id", Type: schema.Long},
			{Name: "rating", Type: schema.Int},
			{Name: "active", Type: schema.Boolean},
			{Name: "title", Type: schema.Reference, ReferencedType: "String"},
		}, "id"))
		if err := engine.AddType(objectSchema); err != nil {
			t.Fatalf("AddType() error = %v", err)
		}
		if _, err := engine.Add("FuzzRecord", Record{"id": id, "rating": rating, "active": active, "title": Ref(titleOrdinal)}); err != nil {
			t.Fatalf("Add() error = %v", err)
		}
		var buf bytes.Buffer
		if err := engine.WriteSnapshot(&buf); err != nil {
			t.Fatalf("WriteSnapshot() error = %v", err)
		}
		readEngine, err := read.ReadSnapshot(bytes.NewReader(buf.Bytes()))
		if err != nil {
			t.Fatalf("ReadSnapshot() error = %v", err)
		}
		typ, ok := readEngine.Type("FuzzRecord")
		if !ok {
			t.Fatalf("FuzzRecord missing")
		}
		gotID, ok := typ.Object.ReadLong(0, "id")
		if !ok || gotID != id {
			t.Fatalf("id = %d/%v, want %d/true", gotID, ok, id)
		}
		gotRating, ok := typ.Object.ReadInt(0, "rating")
		if !ok || gotRating != rating {
			t.Fatalf("rating = %d/%v, want %d/true", gotRating, ok, rating)
		}
	})
}
