package write

import (
	"os"
	"os/exec"
	"path/filepath"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

func TestJavaAppliesGoProducedDelta(t *testing.T) {
	previous, current := deltaFixtureEngines(t)
	dir := t.TempDir()
	snapshot := filepath.Join(dir, "snapshot.bin")
	delta := filepath.Join(dir, "delta.bin")
	writeFile(t, snapshot, func(f *os.File) error { return previous.WriteSnapshot(f) })
	writeFile(t, delta, func(f *os.File) error { return current.WriteDeltaFrom(previous, f) })

	cmd := exec.Command("../../tools/java-fixtures/verify-delta.sh", snapshot, delta)
	cmd.Dir = "."
	output, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("Java delta verifier failed: %v\n%s", err, output)
	}
}

func TestJavaAppliesGoProducedReverseDelta(t *testing.T) {
	previous, current := deltaFixtureEngines(t)
	dir := t.TempDir()
	snapshot := filepath.Join(dir, "snapshot.bin")
	delta := filepath.Join(dir, "delta.bin")
	reverseDelta := filepath.Join(dir, "reverse-delta.bin")
	writeFile(t, snapshot, func(f *os.File) error { return previous.WriteSnapshot(f) })
	writeFile(t, delta, func(f *os.File) error { return current.WriteDeltaFrom(previous, f) })
	writeFile(t, reverseDelta, func(f *os.File) error { return current.WriteReverseDeltaTo(previous, f) })

	cmd := exec.Command("../../tools/java-fixtures/verify-reverse-delta.sh", snapshot, delta, reverseDelta)
	cmd.Dir = "."
	output, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("Java reverse delta verifier failed: %v\n%s", err, output)
	}
}

func deltaFixtureEngines(t *testing.T) (*Engine, *Engine) {
	t.Helper()
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
		{Name: "rating", Type: schema.Int},
	}, "id"))

	previous := New()
	if err := previous.AddType(movieSchema); err != nil {
		t.Fatalf("previous AddType() error = %v", err)
	}
	title0, err := previous.AddString("Go title")
	if err != nil {
		t.Fatalf("previous AddString() error = %v", err)
	}
	if _, err := previous.Add("Movie", Record{"id": int64(7), "title": Ref(title0), "rating": int32(42)}); err != nil {
		t.Fatalf("previous Add() error = %v", err)
	}

	current := New()
	if err := current.AddType(movieSchema); err != nil {
		t.Fatalf("current AddType() error = %v", err)
	}
	curTitle0, err := current.AddString("Go title")
	if err != nil {
		t.Fatalf("current AddString() error = %v", err)
	}
	curTitle1, err := current.AddString("Delta title")
	if err != nil {
		t.Fatalf("current AddString() error = %v", err)
	}
	if _, err := current.Add("Movie", Record{"id": int64(7), "title": Ref(curTitle0), "rating": int32(42)}); err != nil {
		t.Fatalf("current Add() first error = %v", err)
	}
	if _, err := current.Add("Movie", Record{"id": int64(8), "title": Ref(curTitle1), "rating": int32(84)}); err != nil {
		t.Fatalf("current Add() second error = %v", err)
	}
	return previous, current
}

func writeFile(t *testing.T, path string, write func(*os.File) error) {
	t.Helper()
	f, err := os.Create(path)
	if err != nil {
		t.Fatalf("create %s: %v", path, err)
	}
	if err := write(f); err != nil {
		_ = f.Close()
		t.Fatalf("write %s: %v", path, err)
	}
	if err := f.Close(); err != nil {
		t.Fatalf("close %s: %v", path, err)
	}
}
