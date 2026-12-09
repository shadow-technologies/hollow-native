package write

import (
	"bytes"
	"os"
	"path/filepath"
	"testing"

	gochecksum "github.com/shadow-technologies/hollow-native/go/checksum"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

func TestRestoreFromObjectSnapshotPreservesChecksum(t *testing.T) {
	engine := New()
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
	}, "id"))
	if err := engine.AddType(movieSchema); err != nil {
		t.Fatalf("AddType() error = %v", err)
	}
	title, err := engine.AddString("restored")
	if err != nil {
		t.Fatalf("AddString() error = %v", err)
	}
	if _, err := engine.Add("Movie", Record{"id": int64(1), "title": Ref(title)}); err != nil {
		t.Fatalf("Add() error = %v", err)
	}
	var originalBlob bytes.Buffer
	if err := engine.WriteSnapshot(&originalBlob); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	original, err := read.ReadSnapshot(bytes.NewReader(originalBlob.Bytes()))
	if err != nil {
		t.Fatalf("ReadSnapshot(original) error = %v", err)
	}
	restored, err := RestoreFromRead(original)
	if err != nil {
		t.Fatalf("RestoreFromRead() error = %v", err)
	}
	var buf bytes.Buffer
	if err := restored.WriteSnapshot(&buf); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	reread, err := read.ReadSnapshot(bytes.NewReader(buf.Bytes()))
	if err != nil {
		t.Fatalf("reread restored snapshot: %v", err)
	}
	if got, want := gochecksum.ForEngine(reread), gochecksum.ForEngine(original); got != want {
		t.Fatalf("restored checksum = %d, want %d", got, want)
	}
}

func TestRestoreFromJavaCollectionSnapshotPreservesChecksum(t *testing.T) {
	f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin"))
	if err != nil {
		t.Fatalf("open Java snapshot fixture: %v", err)
	}
	original, err := read.ReadSnapshot(f)
	_ = f.Close()
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	restored, err := RestoreFromRead(original)
	if err != nil {
		t.Fatalf("RestoreFromRead() error = %v", err)
	}
	var buf bytes.Buffer
	if err := restored.WriteSnapshot(&buf); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	reread, err := read.ReadSnapshot(bytes.NewReader(buf.Bytes()))
	if err != nil {
		t.Fatalf("reread restored snapshot: %v", err)
	}
	if got, want := gochecksum.ForEngine(reread), gochecksum.ForEngine(original); got != want {
		t.Fatalf("restored checksum = %d, want %d", got, want)
	}
}
