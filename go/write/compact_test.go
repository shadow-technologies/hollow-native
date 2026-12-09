package write

import (
	"bytes"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

func TestCompactReclaimsObjectOrdinalHoles(t *testing.T) {
	engine := New()
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
	}, "id"))
	if err := engine.AddType(movieSchema); err != nil {
		t.Fatalf("AddType() error = %v", err)
	}
	if _, err := engine.Add("Movie", Record{"id": int64(1)}); err != nil {
		t.Fatalf("Add 0 error = %v", err)
	}
	if _, err := engine.Add("Movie", nil); err != nil {
		t.Fatalf("Add hole error = %v", err)
	}
	if _, err := engine.Add("Movie", Record{"id": int64(3)}); err != nil {
		t.Fatalf("Add 2 error = %v", err)
	}
	remap := engine.Compact()
	if got := remap["Movie"][2]; got != 1 {
		t.Fatalf("remap Movie[2] = %d, want 1", got)
	}
	var buf bytes.Buffer
	if err := engine.WriteSnapshot(&buf); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	readEngine, err := read.ReadSnapshot(bytes.NewReader(buf.Bytes()))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	movieType, _ := readEngine.Type("Movie")
	id, ok := movieType.Object.ReadLong(1, "id")
	if !ok || id != 3 {
		t.Fatalf("compacted Movie[1].id = %d/%v, want 3/true", id, ok)
	}
}

func TestCompactRemapsReferencesAcrossTypes(t *testing.T) {
	engine := New()
	listSchema := must(schema.List("StringList", "String"))
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
		{Name: "titles", Type: schema.Reference, ReferencedType: "StringList"},
	}, "id"))
	if err := engine.AddType(listSchema); err != nil {
		t.Fatalf("AddType(StringList) error = %v", err)
	}
	if err := engine.AddType(movieSchema); err != nil {
		t.Fatalf("AddType(Movie) error = %v", err)
	}
	stringA, err := engine.AddString("a")
	if err != nil {
		t.Fatalf("AddString(a) error = %v", err)
	}
	if _, err := engine.AddString("b"); err != nil {
		t.Fatalf("AddString(b) error = %v", err)
	}
	if _, err := engine.Add("String", nil); err != nil {
		t.Fatalf("Add(String hole) error = %v", err)
	}
	stringC, err := engine.AddString("c")
	if err != nil {
		t.Fatalf("AddString(c) error = %v", err)
	}
	if _, err := engine.AddList("StringList", []Ref{Ref(stringA), Ref(stringC)}); err != nil {
		t.Fatalf("AddList(0) error = %v", err)
	}
	if _, err := engine.AddList("StringList", nil); err != nil {
		t.Fatalf("AddList(hole) error = %v", err)
	}
	listRef, err := engine.AddList("StringList", []Ref{Ref(stringC)})
	if err != nil {
		t.Fatalf("AddList(2) error = %v", err)
	}
	if _, err := engine.Add("Movie", Record{
		"id":     int64(1),
		"title":  Ref(stringC),
		"titles": Ref(listRef),
	}); err != nil {
		t.Fatalf("Add(Movie 0) error = %v", err)
	}
	if _, err := engine.Add("Movie", nil); err != nil {
		t.Fatalf("Add(Movie hole) error = %v", err)
	}
	if _, err := engine.Add("Movie", Record{
		"id":     int64(2),
		"title":  Ref(stringC),
		"titles": Ref(listRef),
	}); err != nil {
		t.Fatalf("Add(Movie 2) error = %v", err)
	}

	remap := engine.Compact()
	if got := remap["String"][3]; got != 2 {
		t.Fatalf("remap String[3] = %d, want 2", got)
	}
	if got := remap["StringList"][2]; got != 1 {
		t.Fatalf("remap StringList[2] = %d, want 1", got)
	}
	if got := remap["Movie"][2]; got != 1 {
		t.Fatalf("remap Movie[2] = %d, want 1", got)
	}

	var buf bytes.Buffer
	if err := engine.WriteSnapshot(&buf); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	readEngine, err := read.ReadSnapshot(bytes.NewReader(buf.Bytes()))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	movieType, _ := readEngine.Type("Movie")
	titleOrdinal, ok := movieType.Object.ReadOrdinal(1, "title")
	if !ok || titleOrdinal != 2 {
		t.Fatalf("Movie[1].title ordinal = %d/%v, want 2/true", titleOrdinal, ok)
	}
	listOrdinal, ok := movieType.Object.ReadOrdinal(1, "titles")
	if !ok || listOrdinal != 1 {
		t.Fatalf("Movie[1].titles ordinal = %d/%v, want 1/true", listOrdinal, ok)
	}
	stringType, _ := readEngine.Type("String")
	value, ok := stringType.Object.ReadString(titleOrdinal, "value")
	if !ok || value != "c" {
		t.Fatalf("String[%d].value = %q/%v, want c/true", titleOrdinal, value, ok)
	}
	listType, _ := readEngine.Type("StringList")
	elements := listType.List.Elements(listOrdinal)
	if len(elements) != 1 || elements[0] != 2 {
		t.Fatalf("StringList[%d] elements = %v, want [2]", listOrdinal, elements)
	}
}

func TestCompactWithConfigSelectsCandidates(t *testing.T) {
	engine := New()
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
	}, "id"))
	if err := engine.AddType(movieSchema); err != nil {
		t.Fatalf("AddType() error = %v", err)
	}
	if _, err := engine.Add("Movie", Record{"id": int64(1)}); err != nil {
		t.Fatalf("Add 0 error = %v", err)
	}
	if _, err := engine.Add("Movie", nil); err != nil {
		t.Fatalf("Add hole error = %v", err)
	}
	if _, err := engine.Add("Movie", Record{"id": int64(3)}); err != nil {
		t.Fatalf("Add 2 error = %v", err)
	}

	highThreshold := CompactionConfig{MinCandidateHoleCostInBytes: 1 << 20, MinCandidateHolePercentage: 99}
	if engine.NeedsCompaction(highThreshold) {
		t.Fatalf("NeedsCompaction(highThreshold) = true, want false")
	}
	noRemap := engine.Clone().CompactWithConfig(highThreshold)
	if len(noRemap) != 0 {
		t.Fatalf("CompactWithConfig(highThreshold) remap = %v, want empty", noRemap)
	}

	lowThreshold := CompactionConfig{MinCandidateHoleCostInBytes: 0, MinCandidateHolePercentage: 0}
	if !engine.NeedsCompaction(lowThreshold) {
		t.Fatalf("NeedsCompaction(lowThreshold) = false, want true")
	}
	remap := engine.Clone().CompactWithConfig(lowThreshold)
	if got := remap["Movie"][2]; got != 1 {
		t.Fatalf("CompactWithConfig(lowThreshold) remap Movie[2] = %d, want 1", got)
	}
}
