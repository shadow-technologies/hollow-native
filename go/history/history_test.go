package history

import (
	"bytes"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func TestDiffObjectsDetectsChanges(t *testing.T) {
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "rating", Type: schema.Int},
	}, "id"))
	beforeWriter := write.New()
	if err := beforeWriter.AddType(movieSchema); err != nil {
		t.Fatalf("before AddType() error = %v", err)
	}
	if _, err := beforeWriter.Add("Movie", write.Record{"id": int64(1), "rating": int32(10)}); err != nil {
		t.Fatalf("before Add(0) error = %v", err)
	}
	if _, err := beforeWriter.Add("Movie", write.Record{"id": int64(2), "rating": int32(20)}); err != nil {
		t.Fatalf("before Add(1) error = %v", err)
	}
	afterWriter := write.New()
	if err := afterWriter.AddType(movieSchema); err != nil {
		t.Fatalf("after AddType() error = %v", err)
	}
	if _, err := afterWriter.Add("Movie", write.Record{"id": int64(1), "rating": int32(11)}); err != nil {
		t.Fatalf("after Add(0) error = %v", err)
	}
	if _, err := afterWriter.Add("Movie", nil); err != nil {
		t.Fatalf("after Add(1 nil) error = %v", err)
	}
	if _, err := afterWriter.Add("Movie", write.Record{"id": int64(3), "rating": int32(30)}); err != nil {
		t.Fatalf("after Add(2) error = %v", err)
	}
	before := readSnapshot(t, beforeWriter)
	after := readSnapshot(t, afterWriter)
	change, err := DiffObjects(before, after, "Movie")
	if err != nil {
		t.Fatalf("DiffObjects() error = %v", err)
	}
	if !equal(change.Modified, []int32{0, 1}) || !equal(change.Removed, nil) || !equal(change.Added, []int32{2}) {
		t.Fatalf("change = %+v", change)
	}
}

func readSnapshot(t *testing.T, writer *write.Engine) read.Engine {
	t.Helper()
	var buf bytes.Buffer
	if err := writer.WriteSnapshot(&buf); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	engine, err := read.ReadSnapshot(bytes.NewReader(buf.Bytes()))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	return engine
}

func equal(a, b []int32) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i] != b[i] {
			return false
		}
	}
	return true
}

func must(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}
