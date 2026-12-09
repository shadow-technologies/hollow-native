package write

import (
	"bytes"
	"os"
	"os/exec"
	"path/filepath"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

func TestJavaAppliesGoProducedListDelta(t *testing.T) {
	previous, current := listDeltaEngines(t)
	verifyJavaListDelta(t, previous, current)
}

func TestJavaAppliesGoProducedShardedListDelta(t *testing.T) {
	previous, current := listDeltaEnginesWithShards(t, 4)
	verifyJavaListDelta(t, previous, current)
}

func verifyJavaListDelta(t *testing.T, previous, current *Engine) {
	t.Helper()
	dir := t.TempDir()
	snapshot := filepath.Join(dir, "snapshot.bin")
	delta := filepath.Join(dir, "delta.bin")
	writeFile(t, snapshot, func(f *os.File) error { return previous.WriteSnapshot(f) })
	writeFile(t, delta, func(f *os.File) error { return current.WriteDeltaFrom(previous, f) })
	cmd := exec.Command("../../tools/java-fixtures/verify-list-delta.sh", snapshot, delta)
	cmd.Dir = "."
	output, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("Java list delta verifier failed: %v\n%s", err, output)
	}
}

func TestGoAppliesGoProducedListDelta(t *testing.T) {
	previous, current := listDeltaEngines(t)
	verifyGoListDelta(t, previous, current)
}

func TestGoAppliesGoProducedShardedListDelta(t *testing.T) {
	previous, current := listDeltaEnginesWithShards(t, 4)
	verifyGoListDelta(t, previous, current)
}

func verifyGoListDelta(t *testing.T, previous, current *Engine) {
	t.Helper()
	var snapshot bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	engine, err := read.ReadSnapshot(bytes.NewReader(snapshot.Bytes()))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	var delta bytes.Buffer
	if err := current.WriteDeltaFrom(previous, &delta); err != nil {
		t.Fatalf("WriteDeltaFrom() error = %v", err)
	}
	if err := engine.ApplyDelta(bytes.NewReader(delta.Bytes())); err != nil {
		t.Fatalf("ApplyDelta() error = %v", err)
	}
	listType, _ := engine.Type("StringList")
	got := listType.List.Elements(1)
	if len(got) != 2 || got[1] != 2 {
		t.Fatalf("list elements after delta = %v, want second ordinal 2", got)
	}
}

func TestGoAppliesGoProducedListMutationDelta(t *testing.T) {
	previous, current := listMutationDeltaEngines(t)
	verifyGoListMutationDelta(t, previous, current)
}

func TestGoAppliesGoProducedShardedListMutationDelta(t *testing.T) {
	previous, current := listMutationDeltaEnginesWithShards(t, 4)
	verifyGoListMutationDelta(t, previous, current)
}

func verifyGoListMutationDelta(t *testing.T, previous, current *Engine) {
	t.Helper()
	var snapshot bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	engine, err := read.ReadSnapshot(bytes.NewReader(snapshot.Bytes()))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	var delta bytes.Buffer
	if err := current.WriteDeltaFrom(previous, &delta); err != nil {
		t.Fatalf("WriteDeltaFrom() error = %v", err)
	}
	if err := engine.ApplyDelta(bytes.NewReader(delta.Bytes())); err != nil {
		t.Fatalf("ApplyDelta() error = %v", err)
	}
	listType, _ := engine.Type("StringList")
	got := listType.List.Elements(0)
	if len(got) != 2 || got[1] != 2 {
		t.Fatalf("list elements after mutation delta = %v, want second ordinal 2", got)
	}
	if got := listType.List.Elements(1); got != nil {
		t.Fatalf("list ordinal 1 should be removed, got %v", got)
	}
}

func TestJavaAppliesGoProducedListRemovalDelta(t *testing.T) {
	previous, current := listRemovalDeltaEngines(t)
	verifyJavaListRemovalDelta(t, previous, current)
}

func TestJavaAppliesGoProducedShardedListRemovalDelta(t *testing.T) {
	previous, current := listRemovalDeltaEnginesWithShards(t, 4)
	verifyJavaListRemovalDelta(t, previous, current)
}

func verifyJavaListRemovalDelta(t *testing.T, previous, current *Engine) {
	t.Helper()
	dir := t.TempDir()
	snapshot := filepath.Join(dir, "snapshot.bin")
	delta := filepath.Join(dir, "delta.bin")
	writeFile(t, snapshot, func(f *os.File) error { return previous.WriteSnapshot(f) })
	writeFile(t, delta, func(f *os.File) error { return current.WriteDeltaFrom(previous, f) })
	cmd := exec.Command("../../tools/java-fixtures/verify-list-removal-delta.sh", snapshot, delta)
	cmd.Dir = "."
	output, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("Java list removal delta verifier failed: %v\n%s", err, output)
	}
}

func TestJavaAppliesGoProducedShardedListReverseDelta(t *testing.T) {
	previous, current := listDeltaEnginesWithShards(t, 4)
	dir := t.TempDir()
	snapshot := filepath.Join(dir, "snapshot.bin")
	delta := filepath.Join(dir, "delta.bin")
	reverseDelta := filepath.Join(dir, "reverse-delta.bin")
	writeFile(t, snapshot, func(f *os.File) error { return previous.WriteSnapshot(f) })
	writeFile(t, delta, func(f *os.File) error { return current.WriteDeltaFrom(previous, f) })
	writeFile(t, reverseDelta, func(f *os.File) error { return current.WriteReverseDeltaTo(previous, f) })
	cmd := exec.Command("../../tools/java-fixtures/verify-list-reverse-delta.sh", snapshot, delta, reverseDelta)
	cmd.Dir = "."
	output, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("Java sharded list reverse delta verifier failed: %v\n%s", err, output)
	}
}

func listDeltaEngines(t *testing.T) (*Engine, *Engine) {
	return listDeltaEnginesWithShards(t, 1)
}

func listDeltaEnginesWithShards(t *testing.T, numShards int32) (*Engine, *Engine) {
	t.Helper()
	listSchema := must(schema.List("StringList", "String"))
	previous := New()
	a, err := previous.AddString("a")
	if err != nil {
		t.Fatalf("previous AddString(a) error = %v", err)
	}
	b, err := previous.AddString("b")
	if err != nil {
		t.Fatalf("previous AddString(b) error = %v", err)
	}
	if err := previous.AddTypeWithShards(listSchema, numShards); err != nil {
		t.Fatalf("previous AddType() error = %v", err)
	}
	if _, err := previous.AddList("StringList", []Ref{Ref(a), Ref(b)}); err != nil {
		t.Fatalf("previous AddList() error = %v", err)
	}

	current := New()
	ca, err := current.AddString("a")
	if err != nil {
		t.Fatalf("current AddString(a) error = %v", err)
	}
	if _, err := current.AddString("b"); err != nil {
		t.Fatalf("current AddString(b) error = %v", err)
	}
	cc, err := current.AddString("c")
	if err != nil {
		t.Fatalf("current AddString(c) error = %v", err)
	}
	if err := current.AddTypeWithShards(listSchema, numShards); err != nil {
		t.Fatalf("current AddType() error = %v", err)
	}
	if _, err := current.AddList("StringList", []Ref{Ref(ca), Ref(b)}); err != nil {
		t.Fatalf("current AddList() existing error = %v", err)
	}
	if _, err := current.AddList("StringList", []Ref{Ref(ca), Ref(cc)}); err != nil {
		t.Fatalf("current AddList() error = %v", err)
	}
	return previous, current
}

func listMutationDeltaEngines(t *testing.T) (*Engine, *Engine) {
	return listMutationDeltaEnginesWithShards(t, 1)
}

func listMutationDeltaEnginesWithShards(t *testing.T, numShards int32) (*Engine, *Engine) {
	t.Helper()
	listSchema := must(schema.List("StringList", "String"))
	previous := New()
	a, err := previous.AddString("a")
	if err != nil {
		t.Fatalf("previous AddString(a) error = %v", err)
	}
	b, err := previous.AddString("b")
	if err != nil {
		t.Fatalf("previous AddString(b) error = %v", err)
	}
	if err := previous.AddTypeWithShards(listSchema, numShards); err != nil {
		t.Fatalf("previous AddType() error = %v", err)
	}
	if _, err := previous.AddList("StringList", []Ref{Ref(a), Ref(b)}); err != nil {
		t.Fatalf("previous AddList(0) error = %v", err)
	}
	if _, err := previous.AddList("StringList", []Ref{Ref(b)}); err != nil {
		t.Fatalf("previous AddList(1) error = %v", err)
	}

	current := New()
	ca, err := current.AddString("a")
	if err != nil {
		t.Fatalf("current AddString(a) error = %v", err)
	}
	if _, err := current.AddString("b"); err != nil {
		t.Fatalf("current AddString(b) error = %v", err)
	}
	cc, err := current.AddString("c")
	if err != nil {
		t.Fatalf("current AddString(c) error = %v", err)
	}
	if err := current.AddTypeWithShards(listSchema, numShards); err != nil {
		t.Fatalf("current AddType() error = %v", err)
	}
	if _, err := current.AddList("StringList", []Ref{Ref(ca), Ref(cc)}); err != nil {
		t.Fatalf("current AddList(0) error = %v", err)
	}
	return previous, current
}

func listRemovalDeltaEngines(t *testing.T) (*Engine, *Engine) {
	return listRemovalDeltaEnginesWithShards(t, 1)
}

func listRemovalDeltaEnginesWithShards(t *testing.T, numShards int32) (*Engine, *Engine) {
	t.Helper()
	previous, _ := listMutationDeltaEnginesWithShards(t, numShards)
	listSchema := must(schema.List("StringList", "String"))
	current := New()
	a, err := current.AddString("a")
	if err != nil {
		t.Fatalf("current AddString(a) error = %v", err)
	}
	b, err := current.AddString("b")
	if err != nil {
		t.Fatalf("current AddString(b) error = %v", err)
	}
	if err := current.AddTypeWithShards(listSchema, numShards); err != nil {
		t.Fatalf("current AddType() error = %v", err)
	}
	if _, err := current.AddList("StringList", []Ref{Ref(a), Ref(b)}); err != nil {
		t.Fatalf("current AddList(0) error = %v", err)
	}
	return previous, current
}
