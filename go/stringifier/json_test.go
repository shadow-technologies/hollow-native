// SPDX-License-Identifier: Apache-2.0

package stringifier

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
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
