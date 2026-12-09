package write

import (
	"os"
	"os/exec"
	"path/filepath"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

func TestJavaReadsGoProducedSnapshot(t *testing.T) {
	engine := New()
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
		{Name: "rating", Type: schema.Int},
		{Name: "score", Type: schema.Float},
		{Name: "rank", Type: schema.Double},
		{Name: "active", Type: schema.Boolean},
	}, "id"))
	if err := engine.AddType(movieSchema); err != nil {
		t.Fatalf("AddType() error = %v", err)
	}
	title, err := engine.AddString("Go title")
	if err != nil {
		t.Fatalf("AddString() error = %v", err)
	}
	if _, err := engine.Add("Movie", Record{"id": int64(7), "title": Ref(title), "rating": int32(42), "score": float32(1.5), "rank": float64(2.25), "active": true}); err != nil {
		t.Fatalf("Add() error = %v", err)
	}

	dir := t.TempDir()
	snapshot := filepath.Join(dir, "go-snapshot.bin")
	f, err := os.Create(snapshot)
	if err != nil {
		t.Fatalf("create snapshot: %v", err)
	}
	if err := engine.WriteSnapshot(f); err != nil {
		_ = f.Close()
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	if err := f.Close(); err != nil {
		t.Fatalf("close snapshot: %v", err)
	}

	cmd := exec.Command("../../tools/java-fixtures/verify-snapshot.sh", snapshot)
	cmd.Dir = "."
	output, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("Java verifier failed: %v\n%s", err, output)
	}
}
