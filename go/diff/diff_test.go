package diff

import (
	"bytes"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func TestObjectsReportsModifiedRecords(t *testing.T) {
	movieSchema := must(schema.Object("Movie", []schema.Field{{Name: "id", Type: schema.Long}}, "id"))
	beforeWriter := write.New()
	if err := beforeWriter.AddType(movieSchema); err != nil {
		t.Fatalf("before AddType() error = %v", err)
	}
	if _, err := beforeWriter.Add("Movie", write.Record{"id": int64(1)}); err != nil {
		t.Fatalf("before Add() error = %v", err)
	}
	afterWriter := write.New()
	if err := afterWriter.AddType(movieSchema); err != nil {
		t.Fatalf("after AddType() error = %v", err)
	}
	if _, err := afterWriter.Add("Movie", write.Record{"id": int64(2)}); err != nil {
		t.Fatalf("after Add() error = %v", err)
	}
	result := Objects(snapshot(t, beforeWriter), snapshot(t, afterWriter))
	if len(result.TypeChanges) != 1 || len(result.TypeChanges[0].Modified) != 1 {
		t.Fatalf("diff result = %+v", result)
	}
}

func snapshot(t *testing.T, writer *write.Engine) read.Engine {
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

func must(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}
