// SPDX-License-Identifier: Apache-2.0

package read_test

import (
	"os"
	"os/exec"
	"path/filepath"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/read"
)

func TestApplyJavaGeneratedLargeDeltaChain(t *testing.T) {
	dir := t.TempDir()
	cmd := exec.Command("../../tools/java-fixtures/generate-large-chain.sh", dir)
	cmd.Dir = "."
	output, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("generate large chain failed: %v\n%s", err, output)
	}

	snapshot1 := readSnapshotFile(t, filepath.Join(dir, "snapshot-1.bin"))
	deltaFile, err := os.Open(filepath.Join(dir, "delta-1-2.bin"))
	if err != nil {
		t.Fatalf("open delta: %v", err)
	}
	if err := snapshot1.ApplyDelta(deltaFile); err != nil {
		_ = deltaFile.Close()
		t.Fatalf("ApplyDelta() error = %v", err)
	}
	_ = deltaFile.Close()

	snapshot2 := readSnapshotFile(t, filepath.Join(dir, "snapshot-2.bin"))

	typ, ok := snapshot1.Type("LargeRecord")
	if !ok || typ.Object == nil {
		t.Fatalf("LargeRecord type missing")
	}
	idx, err := index.NewUniqueKey(snapshot1, "LargeRecord", "id")
	if err != nil {
		t.Fatalf("NewUniqueKey() error = %v", err)
	}
	ordinal, ok := idx.Find(int32(5))
	if !ok {
		t.Fatalf("id 5 not found after delta")
	}
	score, ok := typ.Object.ReadLong(ordinal, "score")
	if !ok || score != 5555 {
		t.Fatalf("LargeRecord[id=5].score = %d/%v, want 5555/true", score, ok)
	}
	if _, ok := idx.Find(int32(7)); ok {
		t.Fatalf("id 7 should be removed")
	}
	typ2, _ := snapshot2.Type("LargeRecord")
	idx2, err := index.NewUniqueKey(snapshot2, "LargeRecord", "id")
	if err != nil {
		t.Fatalf("NewUniqueKey(snapshot2) error = %v", err)
	}
	for _, id := range []int32{0, 5, 12, 103} {
		gotOrdinal, gotOK := idx.Find(id)
		wantOrdinal, wantOK := idx2.Find(id)
		if gotOK != wantOK {
			t.Fatalf("id %d presence = %v, snapshot2 = %v", id, gotOK, wantOK)
		}
		if gotOK {
			gotScore, _ := typ.Object.ReadLong(gotOrdinal, "score")
			wantScore, _ := typ2.Object.ReadLong(wantOrdinal, "score")
			if gotScore != wantScore {
				t.Fatalf("id %d score = %d, snapshot2 = %d", id, gotScore, wantScore)
			}
		}
	}
}

func readSnapshotFile(t *testing.T, path string) read.Engine {
	t.Helper()
	f, err := os.Open(path)
	if err != nil {
		t.Fatalf("open snapshot %s: %v", path, err)
	}
	defer f.Close()
	engine, err := read.ReadSnapshot(f)
	if err != nil {
		t.Fatalf("ReadSnapshot(%s) error = %v", path, err)
	}
	return engine
}
