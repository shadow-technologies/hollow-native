package write

import (
	"os"
	"os/exec"
	"path/filepath"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

func TestJavaReadsGoProducedShardedObjectSnapshot(t *testing.T) {
	engine := New()
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
		{Name: "rating", Type: schema.Int},
		{Name: "score", Type: schema.Float},
		{Name: "rank", Type: schema.Double},
		{Name: "active", Type: schema.Boolean},
	}, "id"))
	if err := engine.AddTypeWithShards(movieSchema, 4); err != nil {
		t.Fatalf("AddTypeWithShards() error = %v", err)
	}
	title, err := engine.AddString("Go title")
	if err != nil {
		t.Fatalf("AddString() error = %v", err)
	}
	for i := 0; i < 12; i++ {
		id := int64(i + 7)
		rating := int32(i + 42)
		if i == 0 {
			id = 7
			rating = 42
		}
		if _, err := engine.Add("Movie", Record{"id": id, "title": Ref(title), "rating": rating, "score": float32(1.5), "rank": float64(2.25), "active": true}); err != nil {
			t.Fatalf("Add() error = %v", err)
		}
	}

	dir := t.TempDir()
	snapshot := filepath.Join(dir, "sharded.bin")
	writeFile(t, snapshot, func(f *os.File) error { return engine.WriteSnapshot(f) })
	f, err := os.Open(snapshot)
	if err != nil {
		t.Fatalf("open snapshot: %v", err)
	}
	goEngine, err := read.ReadSnapshot(f)
	_ = f.Close()
	if err != nil {
		t.Fatalf("Go ReadSnapshot() error = %v", err)
	}
	movieType, _ := goEngine.Type("Movie")
	if movieType.NumShards != 4 {
		t.Fatalf("NumShards = %d, want 4", movieType.NumShards)
	}
	cmd := exec.Command("../../tools/java-fixtures/verify-snapshot.sh", snapshot)
	cmd.Dir = "."
	output, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("Java verifier failed: %v\n%s", err, output)
	}
}
