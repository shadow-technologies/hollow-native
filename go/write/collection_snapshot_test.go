package write

import (
	"bytes"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

func TestWriteCollectionSnapshotsCanBeReadByGo(t *testing.T) {
	engine := New()
	stringA, err := engine.AddString("a")
	if err != nil {
		t.Fatalf("AddString(a) error = %v", err)
	}
	stringB, err := engine.AddString("b")
	if err != nil {
		t.Fatalf("AddString(b) error = %v", err)
	}
	listSchema := must(schema.List("StringList", "String"))
	setSchema := must(schema.Set("StringSet", "String"))
	mapSchema := must(schema.Map("StringMap", "String", "String"))
	for _, s := range []schema.Schema{listSchema, setSchema, mapSchema} {
		if err := engine.AddType(s); err != nil {
			t.Fatalf("AddType(%s) error = %v", s.Name, err)
		}
	}
	if _, err := engine.AddList("StringList", []Ref{Ref(stringA), Ref(stringB)}); err != nil {
		t.Fatalf("AddList() error = %v", err)
	}
	if _, err := engine.AddSet("StringSet", []Ref{Ref(stringA), Ref(stringB)}); err != nil {
		t.Fatalf("AddSet() error = %v", err)
	}
	if _, err := engine.AddMap("StringMap", []MapEntry{{Key: Ref(stringA), Value: Ref(stringB)}}); err != nil {
		t.Fatalf("AddMap() error = %v", err)
	}
	var buf bytes.Buffer
	if err := engine.WriteSnapshot(&buf); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	readEngine, err := read.ReadSnapshot(bytes.NewReader(buf.Bytes()))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	listType, ok := readEngine.Type("StringList")
	if !ok || listType.List == nil {
		t.Fatalf("StringList missing")
	}
	if got := listType.List.Elements(0); len(got) != 2 || got[0] != stringA || got[1] != stringB {
		t.Fatalf("list elements = %v", got)
	}
	setType, ok := readEngine.Type("StringSet")
	if !ok || setType.Set == nil {
		t.Fatalf("StringSet missing")
	}
	if got := setType.Set.Elements(0); len(got) != 2 {
		t.Fatalf("set elements = %v", got)
	}
	mapType, ok := readEngine.Type("StringMap")
	if !ok || mapType.Map == nil {
		t.Fatalf("StringMap missing")
	}
	if got := mapType.Map.Entries(0); len(got) != 1 || got[0].KeyOrdinal != stringA || got[0].ValueOrdinal != stringB {
		t.Fatalf("map entries = %v", got)
	}
}
