package write

import (
	"bytes"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

func TestJavaAppliesGoProducedSetMapDelta(t *testing.T) {
	previous, current := setMapDeltaEngines(t)
	verifyJavaSetMapDelta(t, previous, current)
}

func TestJavaAppliesGoProducedShardedSetMapDelta(t *testing.T) {
	previous, current := setMapDeltaEnginesWithShards(t, 4)
	verifyJavaSetMapDelta(t, previous, current)
}

func verifyJavaSetMapDelta(t *testing.T, previous, current *Engine) {
	t.Helper()
	dir := t.TempDir()
	snapshot := filepath.Join(dir, "snapshot.bin")
	delta := filepath.Join(dir, "delta.bin")
	writeFile(t, snapshot, func(f *os.File) error { return previous.WriteSnapshot(f) })
	writeFile(t, delta, func(f *os.File) error { return current.WriteDeltaFrom(previous, f) })
	cmd := exec.Command("../../tools/java-fixtures/verify-set-map-delta.sh", snapshot, delta)
	cmd.Dir = "."
	output, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("Java set/map delta verifier failed: %v\n%s", err, output)
	}
}

func TestGoAppliesGoProducedSetMapDelta(t *testing.T) {
	previous, current := setMapDeltaEngines(t)
	verifyGoSetMapDelta(t, previous, current)
}

func TestGoAppliesGoProducedShardedSetMapDelta(t *testing.T) {
	previous, current := setMapDeltaEnginesWithShards(t, 4)
	verifyGoSetMapDelta(t, previous, current)
}

func TestGoAppliesGoProducedSetMapMutationDelta(t *testing.T) {
	previous, current := setMapMutationDeltaEngines(t)
	verifyGoSetMapMutationDelta(t, previous, current)
}

func TestGoAppliesGoProducedShardedSetMapMutationDelta(t *testing.T) {
	previous, current := setMapMutationDeltaEnginesWithShards(t, 4)
	verifyGoSetMapMutationDelta(t, previous, current)
}

func verifyGoSetMapDelta(t *testing.T, previous, current *Engine) {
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
	setType, _ := engine.Type("StringSet")
	if got := setType.Set.Elements(1); len(got) != 2 {
		t.Fatalf("set ordinal 1 = %v", got)
	}
	mapType, _ := engine.Type("StringMap")
	if got := mapType.Map.Entries(1); len(got) != 1 {
		t.Fatalf("map ordinal 1 = %v", got)
	}
}

func verifyGoSetMapMutationDelta(t *testing.T, previous, current *Engine) {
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
	setType, _ := engine.Type("StringSet")
	gotSet := append([]int32(nil), setType.Set.Elements(0)...)
	sort.Slice(gotSet, func(i, j int) bool { return gotSet[i] < gotSet[j] })
	if len(gotSet) != 2 || gotSet[0] != 0 || gotSet[1] != 2 {
		t.Fatalf("set ordinal 0 after mutation = %v, want [0 2]", gotSet)
	}
	if got := setType.Set.Elements(1); got != nil {
		t.Fatalf("set ordinal 1 should be removed, got %v", got)
	}
	mapType, _ := engine.Type("StringMap")
	gotMap := mapType.Map.Entries(0)
	if len(gotMap) != 1 || gotMap[0].KeyOrdinal != 0 || gotMap[0].ValueOrdinal != 2 {
		t.Fatalf("map ordinal 0 after mutation = %v, want one entry {0:2}", gotMap)
	}
	if got := mapType.Map.Entries(1); got != nil {
		t.Fatalf("map ordinal 1 should be removed, got %v", got)
	}
}

func TestJavaAppliesGoProducedSetMapRemovalDelta(t *testing.T) {
	previous, _ := setMapDeltaEngines(t)
	current := setMapRemovalCurrent(t)
	verifyJavaSetMapRemovalDelta(t, previous, current)
}

func TestJavaAppliesGoProducedShardedSetMapRemovalDelta(t *testing.T) {
	previous, _ := setMapDeltaEnginesWithShards(t, 4)
	current := setMapRemovalCurrentWithShards(t, 4)
	verifyJavaSetMapRemovalDelta(t, previous, current)
}

func verifyJavaSetMapRemovalDelta(t *testing.T, previous, current *Engine) {
	t.Helper()
	dir := t.TempDir()
	snapshot := filepath.Join(dir, "snapshot.bin")
	delta := filepath.Join(dir, "delta.bin")
	writeFile(t, snapshot, func(f *os.File) error { return previous.WriteSnapshot(f) })
	writeFile(t, delta, func(f *os.File) error { return current.WriteDeltaFrom(previous, f) })
	cmd := exec.Command("../../tools/java-fixtures/verify-set-map-removal-delta.sh", snapshot, delta)
	cmd.Dir = "."
	output, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("Java set/map removal delta verifier failed: %v\n%s", err, output)
	}
}

func TestJavaAppliesGoProducedSetMapReverseDelta(t *testing.T) {
	previous, current := setMapDeltaEngines(t)
	verifyJavaSetMapReverseDelta(t, previous, current)
}

func TestJavaAppliesGoProducedShardedSetMapReverseDelta(t *testing.T) {
	previous, current := setMapDeltaEnginesWithShards(t, 4)
	verifyJavaSetMapReverseDelta(t, previous, current)
}

func verifyJavaSetMapReverseDelta(t *testing.T, previous, current *Engine) {
	t.Helper()
	dir := t.TempDir()
	snapshot := filepath.Join(dir, "snapshot.bin")
	delta := filepath.Join(dir, "delta.bin")
	reverseDelta := filepath.Join(dir, "reverse-delta.bin")
	writeFile(t, snapshot, func(f *os.File) error { return previous.WriteSnapshot(f) })
	writeFile(t, delta, func(f *os.File) error { return current.WriteDeltaFrom(previous, f) })
	writeFile(t, reverseDelta, func(f *os.File) error { return current.WriteReverseDeltaTo(previous, f) })
	cmd := exec.Command("../../tools/java-fixtures/verify-set-map-reverse-delta.sh", snapshot, delta, reverseDelta)
	cmd.Dir = "."
	output, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("Java set/map reverse delta verifier failed: %v\n%s", err, output)
	}
}

func setMapDeltaEngines(t *testing.T) (*Engine, *Engine) {
	return setMapDeltaEnginesWithShards(t, 1)
}

func setMapMutationDeltaEngines(t *testing.T) (*Engine, *Engine) {
	return setMapMutationDeltaEnginesWithShards(t, 1)
}

func setMapDeltaEnginesWithShards(t *testing.T, numShards int32) (*Engine, *Engine) {
	t.Helper()
	setSchema := must(schema.Set("StringSet", "String"))
	mapSchema := must(schema.Map("StringMap", "String", "String"))
	previous := New()
	a, err := previous.AddString("a")
	if err != nil {
		t.Fatalf("previous AddString(a): %v", err)
	}
	b, err := previous.AddString("b")
	if err != nil {
		t.Fatalf("previous AddString(b): %v", err)
	}
	for _, s := range []schema.Schema{setSchema, mapSchema} {
		if err := previous.AddTypeWithShards(s, numShards); err != nil {
			t.Fatalf("previous AddType(%s): %v", s.Name, err)
		}
	}
	if _, err := previous.AddSet("StringSet", []Ref{Ref(a), Ref(b)}); err != nil {
		t.Fatalf("previous AddSet: %v", err)
	}
	if _, err := previous.AddMap("StringMap", []MapEntry{{Key: Ref(a), Value: Ref(b)}}); err != nil {
		t.Fatalf("previous AddMap: %v", err)
	}

	current := New()
	ca, err := current.AddString("a")
	if err != nil {
		t.Fatalf("current AddString(a): %v", err)
	}
	cb, err := current.AddString("b")
	if err != nil {
		t.Fatalf("current AddString(b): %v", err)
	}
	cc, err := current.AddString("c")
	if err != nil {
		t.Fatalf("current AddString(c): %v", err)
	}
	for _, s := range []schema.Schema{setSchema, mapSchema} {
		if err := current.AddTypeWithShards(s, numShards); err != nil {
			t.Fatalf("current AddType(%s): %v", s.Name, err)
		}
	}
	if _, err := current.AddSet("StringSet", []Ref{Ref(ca), Ref(cb)}); err != nil {
		t.Fatalf("current AddSet 0: %v", err)
	}
	if _, err := current.AddSet("StringSet", []Ref{Ref(ca), Ref(cc)}); err != nil {
		t.Fatalf("current AddSet 1: %v", err)
	}
	if _, err := current.AddMap("StringMap", []MapEntry{{Key: Ref(ca), Value: Ref(cb)}}); err != nil {
		t.Fatalf("current AddMap 0: %v", err)
	}
	if _, err := current.AddMap("StringMap", []MapEntry{{Key: Ref(ca), Value: Ref(cc)}}); err != nil {
		t.Fatalf("current AddMap 1: %v", err)
	}
	return previous, current
}

func setMapMutationDeltaEnginesWithShards(t *testing.T, numShards int32) (*Engine, *Engine) {
	t.Helper()
	setSchema := must(schema.Set("StringSet", "String"))
	mapSchema := must(schema.Map("StringMap", "String", "String"))
	previous := New()
	a, err := previous.AddString("a")
	if err != nil {
		t.Fatalf("previous AddString(a): %v", err)
	}
	b, err := previous.AddString("b")
	if err != nil {
		t.Fatalf("previous AddString(b): %v", err)
	}
	c, err := previous.AddString("c")
	if err != nil {
		t.Fatalf("previous AddString(c): %v", err)
	}
	for _, s := range []schema.Schema{setSchema, mapSchema} {
		if err := previous.AddTypeWithShards(s, numShards); err != nil {
			t.Fatalf("previous AddType(%s): %v", s.Name, err)
		}
	}
	if _, err := previous.AddSet("StringSet", []Ref{Ref(a), Ref(b)}); err != nil {
		t.Fatalf("previous AddSet 0: %v", err)
	}
	if _, err := previous.AddSet("StringSet", []Ref{Ref(b)}); err != nil {
		t.Fatalf("previous AddSet 1: %v", err)
	}
	if _, err := previous.AddMap("StringMap", []MapEntry{{Key: Ref(a), Value: Ref(b)}}); err != nil {
		t.Fatalf("previous AddMap 0: %v", err)
	}
	if _, err := previous.AddMap("StringMap", []MapEntry{{Key: Ref(b), Value: Ref(c)}}); err != nil {
		t.Fatalf("previous AddMap 1: %v", err)
	}

	current := New()
	ca, err := current.AddString("a")
	if err != nil {
		t.Fatalf("current AddString(a): %v", err)
	}
	if _, err := current.AddString("b"); err != nil {
		t.Fatalf("current AddString(b): %v", err)
	}
	cc, err := current.AddString("c")
	if err != nil {
		t.Fatalf("current AddString(c): %v", err)
	}
	for _, s := range []schema.Schema{setSchema, mapSchema} {
		if err := current.AddTypeWithShards(s, numShards); err != nil {
			t.Fatalf("current AddType(%s): %v", s.Name, err)
		}
	}
	if _, err := current.AddSet("StringSet", []Ref{Ref(ca), Ref(cc)}); err != nil {
		t.Fatalf("current AddSet 0: %v", err)
	}
	if _, err := current.AddMap("StringMap", []MapEntry{{Key: Ref(ca), Value: Ref(cc)}}); err != nil {
		t.Fatalf("current AddMap 0: %v", err)
	}
	return previous, current
}

func setMapRemovalCurrent(t *testing.T) *Engine {
	return setMapRemovalCurrentWithShards(t, 1)
}

func setMapRemovalCurrentWithShards(t *testing.T, numShards int32) *Engine {
	t.Helper()
	setSchema := must(schema.Set("StringSet", "String"))
	mapSchema := must(schema.Map("StringMap", "String", "String"))
	current := New()
	a, err := current.AddString("a")
	if err != nil {
		t.Fatalf("current AddString(a): %v", err)
	}
	b, err := current.AddString("b")
	if err != nil {
		t.Fatalf("current AddString(b): %v", err)
	}
	for _, s := range []schema.Schema{setSchema, mapSchema} {
		if err := current.AddTypeWithShards(s, numShards); err != nil {
			t.Fatalf("current AddType(%s): %v", s.Name, err)
		}
	}
	if _, err := current.AddSet("StringSet", []Ref{Ref(a), Ref(b)}); err != nil {
		t.Fatalf("current AddSet 0: %v", err)
	}
	if _, err := current.AddMap("StringMap", []MapEntry{{Key: Ref(a), Value: Ref(b)}}); err != nil {
		t.Fatalf("current AddMap 0: %v", err)
	}
	return current
}
