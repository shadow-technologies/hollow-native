// SPDX-License-Identifier: Apache-2.0

package stringifier

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func TestObjectJSONStringifiesJavaFixture(t *testing.T) {
	f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin"))
	if err != nil {
		t.Fatalf("open Java snapshot fixture: %v", err)
	}
	defer f.Close()
	engine, err := read.ReadSnapshot(f)
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	got, err := ObjectJSON(engine, "MovieRecord", 0)
	if err != nil {
		t.Fatalf("ObjectJSON() error = %v", err)
	}
	var decoded map[string]any
	if err := json.Unmarshal([]byte(got), &decoded); err != nil {
		t.Fatalf("invalid JSON %q: %v", got, err)
	}
	if decoded["_type"] != "MovieRecord" || decoded["id"].(float64) != 1 {
		t.Fatalf("decoded JSON = %#v", decoded)
	}
	title := decoded["title"].(map[string]any)
	if title["value"] != "First" {
		t.Fatalf("title = %#v, want First", title)
	}
}

func TestObjectJSONRetainsFilteredCollectionReferences(t *testing.T) {
	type Child struct {
		ID int32 `hollow:"id"`
	}
	type Parent struct {
		List  []Child         `hollow:"list"`
		Set   []Child         `hollow:"set,set"`
		Pairs map[Child]Child `hollow:"pairs"`
	}
	w := write.New()
	child := Child{1}
	ord, err := write.AddStruct(w, Parent{[]Child{child}, []Child{child}, map[Child]Child{child: child}})
	if err != nil {
		t.Fatal(err)
	}
	var snap bytes.Buffer
	if err := w.WriteSnapshot(&snap); err != nil {
		t.Fatal(err)
	}
	state, err := read.ReadSnapshotWithFilter(&snap, read.NewTypeFilter().IncludeAll().Exclude("Child").Build())
	if err != nil {
		t.Fatal(err)
	}
	got, err := ObjectJSON(state, "Parent", ord)
	if err != nil {
		t.Fatal(err)
	}
	const ref = `{"_ordinal":0,"_type":"Child"}`
	const want = `{"_ordinal":0,"_type":"Parent","list":[` + ref + `],"pairs":[{"key":` + ref + `,"value":` + ref + `}],"set":[` + ref + `]}`
	if got != want {
		t.Errorf("got %s, want %s", got, want)
	}
}
