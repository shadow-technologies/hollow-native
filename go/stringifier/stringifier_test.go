// SPDX-License-Identifier: Apache-2.0

package stringifier

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
)

func TestObjectStringifiesJavaFixture(t *testing.T) {
	f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin"))
	if err != nil {
		t.Fatalf("open Java snapshot fixture: %v", err)
	}
	defer f.Close()
	engine, err := read.ReadSnapshot(f)
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	got, err := Object(engine, "MovieRecord", 0)
	if err != nil {
		t.Fatalf("Object() error = %v", err)
	}
	for _, want := range []string{"MovieRecord(0)", "id:1", `value:"First"`, "rating:100"} {
		if !strings.Contains(got, want) {
			t.Fatalf("Object() = %q, missing %q", got, want)
		}
	}
}
