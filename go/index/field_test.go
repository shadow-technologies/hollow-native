// SPDX-License-Identifier: Apache-2.0

package index

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
)

func TestHashIndexSelectingMatchesFindsJavaFixtureMatches(t *testing.T) {
	f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin"))
	if err != nil {
		t.Fatalf("open Java snapshot fixture: %v", err)
	}
	defer f.Close()
	engine, err := read.ReadSnapshot(f)
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	idx, err := NewHashIndex(engine, "MovieRecord", "", "rating")
	if err != nil {
		t.Fatalf("NewHashIndex() error = %v", err)
	}
	got := idx.FindOrdinals(int32(200))
	if len(got) != 1 || got[0] != 1 {
		t.Fatalf("Find(200) = %v, want [1]", got)
	}
}

func TestHashIndexSelectingMatchesFindsNestedReferencePath(t *testing.T) {
	f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin"))
	if err != nil {
		t.Fatalf("open Java snapshot fixture: %v", err)
	}
	defer f.Close()
	engine, err := read.ReadSnapshot(f)
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	idx, err := NewHashIndex(engine, "MovieRecord", "", "title.value")
	if err != nil {
		t.Fatalf("NewHashIndex() error = %v", err)
	}
	got := idx.FindOrdinals("Second")
	if len(got) != 1 || got[0] != 1 {
		t.Fatalf("Find(Second) = %v, want [1]", got)
	}
}

func TestResolveFieldPathAllTraversesListAndMapPaths(t *testing.T) {
	engine := collectionPathEngine(t)
	movieType, ok := engine.Type("Movie")
	if !ok {
		t.Fatalf("Movie type missing")
	}
	values, ok := ResolveFieldPathAll(engine, movieType, 0, "actors.element.name.value")
	if !ok || len(values) != 1 || values[0] != "alice" {
		t.Fatalf("ResolveFieldPathAll(list) = %v/%v, want [alice]/true", values, ok)
	}
	values, ok = ResolveFieldPathAll(engine, movieType, 0, "aliases.value.value")
	if !ok || len(values) != 1 || values[0] != "ally" {
		t.Fatalf("ResolveFieldPathAll(map) = %v/%v, want [ally]/true", values, ok)
	}
}
