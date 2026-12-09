package write

import (
	"os"
	"os/exec"
	"path/filepath"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

func TestJavaAppliesGoProducedShardedObjectDelta(t *testing.T) {
	previous, current := shardedDeltaEngines(t)
	dir := t.TempDir()
	snapshot := filepath.Join(dir, "snapshot.bin")
	delta := filepath.Join(dir, "delta.bin")
	writeFile(t, snapshot, func(f *os.File) error { return previous.WriteSnapshot(f) })
	writeFile(t, delta, func(f *os.File) error { return current.WriteDeltaFrom(previous, f) })
	cmd := exec.Command("../../tools/java-fixtures/verify-sharded-delta.sh", snapshot, delta)
	cmd.Dir = "."
	output, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("Java sharded delta verifier failed: %v\n%s", err, output)
	}
}

func TestJavaAppliesGoProducedShardedObjectReverseDelta(t *testing.T) {
	previous, current := shardedDeltaEngines(t)
	dir := t.TempDir()
	snapshot := filepath.Join(dir, "snapshot.bin")
	delta := filepath.Join(dir, "delta.bin")
	reverseDelta := filepath.Join(dir, "reverse-delta.bin")
	writeFile(t, snapshot, func(f *os.File) error { return previous.WriteSnapshot(f) })
	writeFile(t, delta, func(f *os.File) error { return current.WriteDeltaFrom(previous, f) })
	writeFile(t, reverseDelta, func(f *os.File) error { return current.WriteReverseDeltaTo(previous, f) })
	cmd := exec.Command("../../tools/java-fixtures/verify-sharded-reverse-delta.sh", snapshot, delta, reverseDelta)
	cmd.Dir = "."
	output, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("Java sharded reverse delta verifier failed: %v\n%s", err, output)
	}
}

func shardedDeltaEngines(t *testing.T) (*Engine, *Engine) {
	t.Helper()
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "rating", Type: schema.Int},
	}, "id"))
	previous := New()
	if err := previous.AddTypeWithShards(movieSchema, 4); err != nil {
		t.Fatalf("previous AddTypeWithShards() error = %v", err)
	}
	for i := 0; i < 12; i++ {
		if _, err := previous.Add("Movie", Record{"id": int64(i + 1), "rating": int32(i)}); err != nil {
			t.Fatalf("previous Add() error = %v", err)
		}
	}
	current := New()
	if err := current.AddTypeWithShards(movieSchema, 4); err != nil {
		t.Fatalf("current AddTypeWithShards() error = %v", err)
	}
	for i := 0; i < 12; i++ {
		if _, err := current.Add("Movie", Record{"id": int64(i + 1), "rating": int32(i)}); err != nil {
			t.Fatalf("current Add() existing error = %v", err)
		}
	}
	if _, err := current.Add("Movie", Record{"id": int64(100), "rating": int32(500)}); err != nil {
		t.Fatalf("current Add() appended error = %v", err)
	}
	return previous, current
}
