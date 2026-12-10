// SPDX-License-Identifier: Apache-2.0

package read

import (
	"os"
	"path/filepath"
	"testing"
)

func TestReadSnapshotWithTypeFilter(t *testing.T) {
	f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin"))
	if err != nil {
		t.Fatalf("open Java snapshot fixture: %v", err)
	}
	defer f.Close()

	engine, err := ReadSnapshotWithFilter(f, IncludeTypes("MovieRecord"))
	if err != nil {
		t.Fatalf("ReadSnapshotWithFilter() error = %v", err)
	}
	if _, ok := engine.Type("MovieRecord"); !ok {
		t.Fatalf("MovieRecord should be retained")
	}
	if _, ok := engine.Type("CollectionRecord"); ok {
		t.Fatalf("CollectionRecord should be filtered out")
	}
	if len(engine.Types) != 1 {
		t.Fatalf("retained type count = %d, want 1", len(engine.Types))
	}
}

func TestReadSnapshotWithFieldFilter(t *testing.T) {
	f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin"))
	if err != nil {
		t.Fatalf("open Java snapshot fixture: %v", err)
	}
	defer f.Close()

	engine, err := ReadSnapshotWithFilter(f, IncludeFields("MovieRecord", "id"))
	if err != nil {
		t.Fatalf("ReadSnapshotWithFilter() error = %v", err)
	}
	typ, ok := engine.Type("MovieRecord")
	if !ok {
		t.Fatalf("MovieRecord missing")
	}
	if _, ok := typ.Object.ReadLong(0, "id"); !ok {
		t.Fatalf("included field id missing")
	}
	if _, ok := typ.Object.ReadInt(0, "rating"); ok {
		t.Fatalf("filtered field rating should be unavailable")
	}
}
