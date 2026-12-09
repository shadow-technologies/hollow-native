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

func TestJavaAppliesGoProducedCollectionReplacementDelta(t *testing.T) {
	previous, current := collectionReplacementDeltaEnginesWithShards(t, 1)
	verifyJavaCollectionReplacementDelta(t, previous, current)
}

func TestJavaAppliesGoProducedShardedCollectionReplacementDelta(t *testing.T) {
	previous, current := collectionReplacementDeltaEnginesWithShards(t, 4)
	verifyJavaCollectionReplacementDelta(t, previous, current)
}

func TestGoAppliesGoProducedCollectionReplacementDelta(t *testing.T) {
	previous, current := collectionReplacementDeltaEnginesWithShards(t, 1)
	verifyGoCollectionReplacementDelta(t, previous, current)
}

func TestGoAppliesGoProducedShardedCollectionReplacementDelta(t *testing.T) {
	previous, current := collectionReplacementDeltaEnginesWithShards(t, 4)
	verifyGoCollectionReplacementDelta(t, previous, current)
}

func verifyJavaCollectionReplacementDelta(t *testing.T, previous, current *Engine) {
	t.Helper()
	dir := t.TempDir()
	snapshot := filepath.Join(dir, "snapshot.bin")
	delta := filepath.Join(dir, "delta.bin")
	writeFile(t, snapshot, func(f *os.File) error { return previous.WriteSnapshot(f) })
	writeFile(t, delta, func(f *os.File) error { return current.WriteDeltaFrom(previous, f) })
	cmd := exec.Command("../../tools/java-fixtures/verify-collection-replacement-delta.sh", snapshot, delta)
	cmd.Dir = "."
	output, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("Java collection replacement delta verifier failed: %v\n%s", err, output)
	}
}

func verifyGoCollectionReplacementDelta(t *testing.T, previous, current *Engine) {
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

	catalogType, ok := engine.Type("Catalog")
	if !ok {
		t.Fatalf("Catalog type missing")
	}
	id, ok := catalogType.Object.ReadLong(0, "id")
	if !ok || id != 1 {
		t.Fatalf("Catalog[0].id = %d/%t, want 1/true", id, ok)
	}
	titlesOrdinal, ok := catalogType.Object.ReadOrdinal(0, "titles")
	if !ok || titlesOrdinal != 1 {
		t.Fatalf("Catalog[0].titles ordinal = %d/%t, want 1/true", titlesOrdinal, ok)
	}
	tagsOrdinal, ok := catalogType.Object.ReadOrdinal(0, "tags")
	if !ok || tagsOrdinal != 1 {
		t.Fatalf("Catalog[0].tags ordinal = %d/%t, want 1/true", tagsOrdinal, ok)
	}
	attrsOrdinal, ok := catalogType.Object.ReadOrdinal(0, "attrs")
	if !ok || attrsOrdinal != 1 {
		t.Fatalf("Catalog[0].attrs ordinal = %d/%t, want 1/true", attrsOrdinal, ok)
	}

	listType, _ := engine.Type("StringList")
	listValues := listType.List.Elements(titlesOrdinal)
	if len(listValues) != 2 || listValues[0] != 0 || listValues[1] != 2 {
		t.Fatalf("StringList[%d] = %v, want [0 2]", titlesOrdinal, listValues)
	}

	setType, _ := engine.Type("StringSet")
	setValues := append([]int32(nil), setType.Set.Elements(tagsOrdinal)...)
	sort.Slice(setValues, func(i, j int) bool { return setValues[i] < setValues[j] })
	if len(setValues) != 2 || setValues[0] != 0 || setValues[1] != 2 {
		t.Fatalf("StringSet[%d] = %v, want [0 2]", tagsOrdinal, setValues)
	}

	mapType, _ := engine.Type("StringMap")
	entries := mapType.Map.Entries(attrsOrdinal)
	if len(entries) != 1 || entries[0].KeyOrdinal != 0 || entries[0].ValueOrdinal != 2 {
		t.Fatalf("StringMap[%d] = %v, want one entry {0:2}", attrsOrdinal, entries)
	}
}

func collectionReplacementDeltaEnginesWithShards(t *testing.T, numCollectionShards int32) (*Engine, *Engine) {
	t.Helper()
	listSchema := must(schema.List("StringList", "String"))
	setSchema := must(schema.Set("StringSet", "String"))
	mapSchema := must(schema.Map("StringMap", "String", "String"))
	catalogSchema := must(schema.Object("Catalog", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "titles", Type: schema.Reference, ReferencedType: "StringList"},
		{Name: "tags", Type: schema.Reference, ReferencedType: "StringSet"},
		{Name: "attrs", Type: schema.Reference, ReferencedType: "StringMap"},
	}, "id"))

	previous := New()
	prevA, err := previous.AddString("a")
	if err != nil {
		t.Fatalf("previous AddString(a): %v", err)
	}
	prevB, err := previous.AddString("b")
	if err != nil {
		t.Fatalf("previous AddString(b): %v", err)
	}
	for _, s := range []schema.Schema{listSchema, setSchema, mapSchema} {
		if err := previous.AddTypeWithShards(s, numCollectionShards); err != nil {
			t.Fatalf("previous AddTypeWithShards(%s): %v", s.Name, err)
		}
	}
	if err := previous.AddType(catalogSchema); err != nil {
		t.Fatalf("previous AddType(Catalog): %v", err)
	}
	prevList, err := previous.AddList("StringList", []Ref{Ref(prevA), Ref(prevB)})
	if err != nil {
		t.Fatalf("previous AddList old: %v", err)
	}
	prevSet, err := previous.AddSet("StringSet", []Ref{Ref(prevA), Ref(prevB)})
	if err != nil {
		t.Fatalf("previous AddSet old: %v", err)
	}
	prevMap, err := previous.AddMap("StringMap", []MapEntry{{Key: Ref(prevA), Value: Ref(prevB)}})
	if err != nil {
		t.Fatalf("previous AddMap old: %v", err)
	}
	if _, err := previous.Add("Catalog", Record{
		"id":     int64(1),
		"titles": Ref(prevList),
		"tags":   Ref(prevSet),
		"attrs":  Ref(prevMap),
	}); err != nil {
		t.Fatalf("previous Add(Catalog): %v", err)
	}

	current := New()
	curA, err := current.AddString("a")
	if err != nil {
		t.Fatalf("current AddString(a): %v", err)
	}
	curB, err := current.AddString("b")
	if err != nil {
		t.Fatalf("current AddString(b): %v", err)
	}
	curC, err := current.AddString("c")
	if err != nil {
		t.Fatalf("current AddString(c): %v", err)
	}
	for _, s := range []schema.Schema{listSchema, setSchema, mapSchema} {
		if err := current.AddTypeWithShards(s, numCollectionShards); err != nil {
			t.Fatalf("current AddTypeWithShards(%s): %v", s.Name, err)
		}
	}
	if err := current.AddType(catalogSchema); err != nil {
		t.Fatalf("current AddType(Catalog): %v", err)
	}
	if _, err := current.AddList("StringList", []Ref{Ref(curA), Ref(curB)}); err != nil {
		t.Fatalf("current AddList old: %v", err)
	}
	curList, err := current.AddList("StringList", []Ref{Ref(curA), Ref(curC)})
	if err != nil {
		t.Fatalf("current AddList new: %v", err)
	}
	if _, err := current.AddSet("StringSet", []Ref{Ref(curA), Ref(curB)}); err != nil {
		t.Fatalf("current AddSet old: %v", err)
	}
	curSet, err := current.AddSet("StringSet", []Ref{Ref(curA), Ref(curC)})
	if err != nil {
		t.Fatalf("current AddSet new: %v", err)
	}
	if _, err := current.AddMap("StringMap", []MapEntry{{Key: Ref(curA), Value: Ref(curB)}}); err != nil {
		t.Fatalf("current AddMap old: %v", err)
	}
	curMap, err := current.AddMap("StringMap", []MapEntry{{Key: Ref(curA), Value: Ref(curC)}})
	if err != nil {
		t.Fatalf("current AddMap new: %v", err)
	}
	if _, err := current.Add("Catalog", Record{
		"id":     int64(1),
		"titles": Ref(curList),
		"tags":   Ref(curSet),
		"attrs":  Ref(curMap),
	}); err != nil {
		t.Fatalf("current Add(Catalog): %v", err)
	}

	return previous, current
}
