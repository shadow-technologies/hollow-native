package write

import (
	"os"
	"os/exec"
	"path/filepath"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

func TestJavaAppliesGoProducedMutationDelta(t *testing.T) {
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "rating", Type: schema.Int},
	}, "id"))

	previous := New()
	if err := previous.AddType(movieSchema); err != nil {
		t.Fatalf("previous AddType() error = %v", err)
	}
	if _, err := previous.Add("Movie", Record{"id": int64(7), "rating": int32(42)}); err != nil {
		t.Fatalf("previous Add() first error = %v", err)
	}
	if _, err := previous.Add("Movie", Record{"id": int64(8), "rating": int32(84)}); err != nil {
		t.Fatalf("previous Add() second error = %v", err)
	}

	current := New()
	if err := current.AddType(movieSchema); err != nil {
		t.Fatalf("current AddType() error = %v", err)
	}
	if _, err := current.Add("Movie", Record{"id": int64(70), "rating": int32(420)}); err != nil {
		t.Fatalf("current Add() error = %v", err)
	}

	dir := t.TempDir()
	snapshot := filepath.Join(dir, "snapshot.bin")
	delta := filepath.Join(dir, "delta.bin")
	writeFile(t, snapshot, func(f *os.File) error { return previous.WriteSnapshot(f) })
	writeFile(t, delta, func(f *os.File) error { return current.WriteDeltaFrom(previous, f) })
	cmd := exec.Command("../../tools/java-fixtures/verify-mutation-delta.sh", snapshot, delta)
	cmd.Dir = "."
	output, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("Java mutation delta verifier failed: %v\n%s", err, output)
	}
}
