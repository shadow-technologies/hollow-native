// SPDX-License-Identifier: Apache-2.0

package consumer

import (
	"io"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/shadow-technologies/hollow-native/go/blob"
)

func touch(t *testing.T, dir string, names ...string) {
	t.Helper()
	for _, n := range names {
		if err := os.WriteFile(filepath.Join(dir, n), []byte(n), 0o644); err != nil {
			t.Fatal(err)
		}
	}
}

func TestFilesystemRetrieverLocatesBlobs(t *testing.T) {
	dir := t.TempDir()
	touch(t, dir, "snapshot-1", "snapshot-10", "snapshot-20230212155028322.133f8fdd", "announced.version",
		"delta-1-2", "delta-10-11", "delta-11-12", "reversedelta-2-1", "reversedelta-12-11", "reversedelta-21-20")
	if err := os.Mkdir(filepath.Join(dir, "snapshot-5"), 0o755); err != nil {
		t.Fatal(err)
	}
	r := FilesystemRetriever{Root: dir}
	snap := func(desired int64) string {
		b, ok, err := r.SnapshotBlob(bg, desired)
		if err != nil {
			t.Fatal(err)
		}
		if !ok {
			return "none"
		}
		return b.String()
	}
	for desired, want := range map[int64]string{1: "snapshot-1", 9: "snapshot-1", 10: "snapshot-10", 11: "snapshot-10", 0: "none", 5: "snapshot-1"} {
		if got := snap(desired); got != want {
			t.Errorf("SnapshotBlob(%d) = %s, want %s", desired, got, want)
		}
	}
	// "delta-1" must not match delta-10-11, which Java's prefix match can.
	for current, want := range map[int64]string{1: "delta-1-2", 10: "delta-10-11", 2: "none"} {
		b, ok, err := r.DeltaBlob(bg, current, VersionLatest)
		got := "none"
		if ok {
			got = b.String()
		}
		if err != nil || got != want {
			t.Errorf("DeltaBlob(%d) = %s, %v; want %s", current, got, err, want)
		}
	}
	for current, want := range map[int64]string{2: "reversedelta-2-1", 12: "reversedelta-12-11", 1: "none"} {
		b, ok, err := r.ReverseDeltaBlob(bg, current, 0)
		got := "none"
		if ok {
			got = b.String()
		}
		if err != nil || got != want {
			t.Errorf("ReverseDeltaBlob(%d) = %s, %v; want %s", current, got, err, want)
		}
	}
	rc, err := r.OpenBlob(bg, DeltaOf(12, 11))
	if err != nil {
		t.Fatal(err)
	}
	data, _ := io.ReadAll(rc)
	rc.Close()
	if string(data) != "reversedelta-12-11" {
		t.Fatalf("OpenBlob(reversedelta-12-11) read %q", data)
	}
	if _, err := r.OpenBlob(bg, SnapshotOf(3)); err == nil {
		t.Fatalf("OpenBlob of a missing blob succeeded")
	}
}

func TestFilesystemRetrieverWithMissingRoot(t *testing.T) {
	r := FilesystemRetriever{Root: filepath.Join(t.TempDir(), "missing")}
	if _, ok, err := r.SnapshotBlob(bg, 3); ok || err != nil {
		t.Fatalf("SnapshotBlob over a missing directory: %v, %v", ok, err)
	}
	if _, ok, err := r.DeltaBlob(bg, 3, VersionLatest); ok || err != nil {
		t.Fatalf("DeltaBlob over a missing directory: %v, %v", ok, err)
	}
}

func TestParseDeltaName(t *testing.T) {
	for name, want := range map[string][3]any{
		"delta-1-2":          {blob.Delta, int64(1), int64(2)},
		"reversedelta-12-11": {blob.ReverseDelta, int64(12), int64(11)},
		"delta--5-3":         {blob.Delta, int64(-5), int64(3)},
	} {
		k, from, to, ok := parseDeltaName(name)
		if !ok || k != want[0] || from != want[1] || to != want[2] {
			t.Errorf("parseDeltaName(%q) = %v %d %d %v", name, k, from, to, ok)
		}
	}
	for _, name := range []string{"delta-1", "delta-a-2", "snapshot-1", "delta-1-2.tmp", "deltas-1-2"} {
		if _, _, _, ok := parseDeltaName(name); ok {
			t.Errorf("parseDeltaName(%q) accepted", name)
		}
	}
}

// With a fallback, the filesystem retriever is a local blob store: blobs
// missing locally come from the fallback and are kept.
func TestFilesystemRetrieverWithFallbackIsALocalBlobStore(t *testing.T) {
	ch := linearChain(t, 3)
	remote := newMemStore(ch)
	local := t.TempDir()
	c := mustNew(t, FilesystemRetriever{Root: local, Fallback: remote})
	for _, v := range []int64{1, 3} {
		if err := c.RefreshTo(bg, v); err != nil {
			t.Fatalf("RefreshTo(%d) error = %v", v, err)
		}
		requireVersion(t, c, ch, v)
	}
	for _, name := range []string{"snapshot-1", "delta-1-2", "delta-2-3"} {
		if _, err := os.Stat(filepath.Join(local, name)); err != nil {
			t.Fatalf("%s not kept locally: %v", name, err)
		}
	}
	fetched := len(remote.openedBlobs())
	// A second consumer reads the same blobs from disk: the kept snapshot
	// and deltas (it would fetch the newer snapshot-3 unless told to start
	// from the stale local one).
	c2 := mustNew(t, FilesystemRetriever{Root: local, Fallback: remote, UseExistingStaleSnapshot: true})
	if err := c2.RefreshTo(bg, 3); err != nil {
		t.Fatal(err)
	}
	if got := remote.openedBlobs()[fetched:]; len(got) != 0 {
		t.Fatalf("blobs fetched again: %v", got)
	}
	// Nothing is left half-written.
	entries, _ := os.ReadDir(local)
	for _, e := range entries {
		if filepath.Ext(e.Name()) == ".tmp" {
			t.Fatalf("temporary file left behind: %s", e.Name())
		}
	}
}

func TestFilesystemRetrieverStaleSnapshot(t *testing.T) {
	ch := linearChain(t, 3)
	remote := newMemStore(ch)
	local := t.TempDir()
	ch.without("snapshot-2", "snapshot-3").writeTo(t, local)

	b, _, err := FilesystemRetriever{Root: local, Fallback: remote}.SnapshotBlob(bg, 3)
	if err != nil || b != SnapshotOf(3) {
		t.Fatalf("SnapshotBlob(3) with a fallback = %s, %v; want the remote snapshot-3", b, err)
	}
	b, _, err = FilesystemRetriever{Root: local, Fallback: remote, UseExistingStaleSnapshot: true}.SnapshotBlob(bg, 3)
	if err != nil || b != SnapshotOf(1) {
		t.Fatalf("SnapshotBlob(3) using the stale local snapshot = %s, %v; want snapshot-1", b, err)
	}
}

func TestFilesystemRetrieverMaxBlobAge(t *testing.T) {
	dir := t.TempDir()
	touch(t, dir, "snapshot-1", "snapshot-2")
	old := time.Now().Add(-time.Hour)
	if err := os.Chtimes(filepath.Join(dir, "snapshot-2"), old, old); err != nil {
		t.Fatal(err)
	}
	b, _, err := FilesystemRetriever{Root: dir, MaxBlobAge: time.Minute}.SnapshotBlob(bg, 2)
	if err != nil || b != SnapshotOf(1) {
		t.Fatalf("SnapshotBlob(2) = %s, %v; want snapshot-1 once snapshot-2 expired", b, err)
	}
	if _, err := os.Stat(filepath.Join(dir, "snapshot-2")); !os.IsNotExist(err) {
		t.Fatalf("expired snapshot-2 not deleted: %v", err)
	}
}

func TestExactFilesystemDeltas(t *testing.T) {
	dir := t.TempDir()
	touch(t, dir, "delta-1-2", "delta-1-4", "reversedelta-4-3", "reversedelta-4-1")
	r := FilesystemRetriever{Root: dir}
	if b, ok, err := r.DeltaBlob(bg, 1, 4); err != nil || !ok || b != DeltaOf(1, 4) {
		t.Fatalf("direct delta: %v, %v, %v", b, ok, err)
	}
	if b, ok, err := r.ReverseDeltaBlob(bg, 4, 1); err != nil || !ok || b != DeltaOf(4, 1) {
		t.Fatalf("direct reverse: %v, %v, %v", b, ok, err)
	}
	if err := os.Mkdir(filepath.Join(dir, "delta-1-3"), 0o755); err != nil {
		t.Fatal(err)
	}
	if b, ok, err := r.DeltaBlob(bg, 1, 3); err != nil || !ok || b != DeltaOf(1, 2) {
		t.Fatalf("directory: %v, %v, %v", b, ok, err)
	}
	if err := os.Symlink(filepath.Join(dir, "reversedelta-4-1"), filepath.Join(dir, "reversedelta-4-2")); err != nil {
		t.Skip(err)
	}
	if b, ok, err := r.ReverseDeltaBlob(bg, 4, 2); err != nil || !ok || b != DeltaOf(4, 3) {
		t.Fatalf("symlink: %v, %v, %v", b, ok, err)
	}
}

func BenchmarkFilesystemDelta(b *testing.B) {
	dir := b.TempDir()
	for i := int64(0); i < 1000; i++ {
		if err := os.WriteFile(filepath.Join(dir, DeltaOf(i, i+1).String()), nil, 0o644); err != nil {
			b.Fatal(err)
		}
	}
	r := FilesystemRetriever{Root: dir}
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		from := int64(i % 1000)
		if got, ok, err := r.DeltaBlob(bg, from, from+1); err != nil || !ok || got != DeltaOf(from, from+1) {
			b.Fatalf("lookup: %v, %v, %v", got, ok, err)
		}
	}
}
