package write

import (
	"bytes"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

func TestWriteSnapshotCanBeReadByGo(t *testing.T) {
	engine := New()
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
		{Name: "rating", Type: schema.Int},
		{Name: "active", Type: schema.Boolean},
		{Name: "score", Type: schema.Float},
		{Name: "rank", Type: schema.Double},
	}, "id"))
	if err := engine.AddType(movieSchema); err != nil {
		t.Fatalf("AddType() error = %v", err)
	}
	title, err := engine.AddString("Go title")
	if err != nil {
		t.Fatalf("AddString() error = %v", err)
	}
	if _, err := engine.Add("Movie", Record{"id": int64(7), "title": Ref(title), "rating": int32(42), "active": true, "score": float32(1.5), "rank": float64(2.25)}); err != nil {
		t.Fatalf("Add() error = %v", err)
	}

	var buf bytes.Buffer
	if err := engine.WriteSnapshot(&buf); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	readEngine, err := read.ReadSnapshot(bytes.NewReader(buf.Bytes()))
	if err != nil {
		t.Fatalf("read back Go snapshot: %v", err)
	}
	movieType, ok := readEngine.Type("Movie")
	if !ok || movieType.Object == nil {
		t.Fatalf("Movie object missing")
	}
	id, ok := movieType.Object.ReadLong(0, "id")
	if !ok || id != 7 {
		t.Fatalf("id = %d/%v, want 7/true", id, ok)
	}
	rating, ok := movieType.Object.ReadInt(0, "rating")
	if !ok || rating != 42 {
		t.Fatalf("rating = %d/%v, want 42/true", rating, ok)
	}
	active, ok := movieType.Object.ReadBool(0, "active")
	if !ok || !active {
		t.Fatalf("active = %v/%v, want true/true", active, ok)
	}
	score, ok := movieType.Object.ReadFloat(0, "score")
	if !ok || score != 1.5 {
		t.Fatalf("score = %v/%v, want 1.5/true", score, ok)
	}
	rank, ok := movieType.Object.ReadDouble(0, "rank")
	if !ok || rank != 2.25 {
		t.Fatalf("rank = %v/%v, want 2.25/true", rank, ok)
	}
}

func TestWriteSnapshotStringEncodingRoundTrip(t *testing.T) {
	engine := New()
	recordSchema := must(schema.Object("Record", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
	}, "id"))
	if err := engine.AddType(recordSchema); err != nil {
		t.Fatalf("AddType() error = %v", err)
	}
	values := []string{
		"plain-ascii-12345",
		"contains-\u0000-null",
		"multi-byte-é-中文-🙂",
	}
	for idx, value := range values {
		titleOrdinal, err := engine.AddString(value)
		if err != nil {
			t.Fatalf("AddString(%d) error = %v", idx, err)
		}
		if _, err := engine.Add("Record", Record{
			"id":    int64(idx + 1),
			"title": Ref(titleOrdinal),
		}); err != nil {
			t.Fatalf("Add(Record %d) error = %v", idx, err)
		}
	}
	var buf bytes.Buffer
	if err := engine.WriteSnapshot(&buf); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	readEngine, err := read.ReadSnapshot(bytes.NewReader(buf.Bytes()))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	recordType, ok := readEngine.Type("Record")
	if !ok || recordType.Object == nil {
		t.Fatalf("Record object missing")
	}
	stringType, ok := readEngine.Type("String")
	if !ok || stringType.Object == nil {
		t.Fatalf("String object missing")
	}
	for idx, want := range values {
		titleOrdinal, ok := recordType.Object.ReadOrdinal(int32(idx), "title")
		if !ok {
			t.Fatalf("Record[%d].title missing", idx)
		}
		got, ok := stringType.Object.ReadString(titleOrdinal, "value")
		if !ok {
			t.Fatalf("String[%d].value missing", titleOrdinal)
		}
		if got != want {
			t.Fatalf("String[%d].value = %q, want %q", titleOrdinal, got, want)
		}
	}
}

func must(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}
