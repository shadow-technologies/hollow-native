// SPDX-License-Identifier: Apache-2.0

package blob

import (
	"os"
	"path/filepath"
	"testing"
)

func TestReadJavaSnapshotHeader(t *testing.T) {
	f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin"))
	if err != nil {
		t.Fatalf("open Java snapshot fixture: %v", err)
	}
	defer f.Close()

	r := NewReader(f)
	header, err := r.ReadHeader()
	if err != nil {
		t.Fatalf("ReadHeader() error = %v", err)
	}
	if header.BlobFormatVersion != HeaderVersion {
		t.Fatalf("version = %d, want %d", header.BlobFormatVersion, HeaderVersion)
	}
	if header.DestRandomizedTag == 0 {
		t.Fatalf("destination randomized tag is zero")
	}
	if len(header.Schemas) < 2 {
		t.Fatalf("schema count = %d, want at least 2", len(header.Schemas))
	}
	if !hasSchema(header, "MovieRecord") {
		t.Fatalf("schemas = %v, want MovieRecord", schemaNames(header))
	}

	numStates, err := r.ReadNumStates()
	if err != nil {
		t.Fatalf("ReadNumStates() error = %v", err)
	}
	if numStates != int32(len(header.Schemas)) {
		t.Fatalf("num states = %d, want %d", numStates, len(header.Schemas))
	}
}

func hasSchema(header Header, name string) bool {
	for _, s := range header.Schemas {
		if s.Name == name {
			return true
		}
	}
	return false
}

func schemaNames(header Header) []string {
	names := make([]string, 0, len(header.Schemas))
	for _, s := range header.Schemas {
		names = append(names, s.Name)
	}
	return names
}

func TestReadJavaDeltaHeadersHaveTransitionTags(t *testing.T) {
	snapshot := readHeaderFixture(t, "snapshot-1.bin")
	delta := readHeaderFixture(t, "delta-1-2.bin")
	reverse := readHeaderFixture(t, "reverse-delta-2-1.bin")

	if delta.OriginRandomizedTag != snapshot.DestRandomizedTag {
		t.Fatalf("delta origin tag = %d, want snapshot destination %d", delta.OriginRandomizedTag, snapshot.DestRandomizedTag)
	}
	if reverse.DestRandomizedTag != snapshot.DestRandomizedTag {
		t.Fatalf("reverse destination tag = %d, want snapshot destination %d", reverse.DestRandomizedTag, snapshot.DestRandomizedTag)
	}
	if delta.DestRandomizedTag != reverse.OriginRandomizedTag {
		t.Fatalf("delta destination tag = %d, want reverse origin %d", delta.DestRandomizedTag, reverse.OriginRandomizedTag)
	}
}

func readHeaderFixture(t *testing.T, name string) Header {
	t.Helper()
	f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "blobs", name))
	if err != nil {
		t.Fatalf("open Java blob fixture: %v", err)
	}
	defer f.Close()
	header, err := ReadHeader(f)
	if err != nil {
		t.Fatalf("ReadHeader(%s) error = %v", name, err)
	}
	return header
}
