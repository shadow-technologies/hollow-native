// SPDX-License-Identifier: Apache-2.0

package consumer

import (
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/shadow-technologies/hollow-native/go/blob"
)

// The announcement file is what Java's HollowFilesystemAnnouncer writes
// and its watcher reads: the bare decimal version.
func TestAnnouncementFileFormat(t *testing.T) {
	dir := t.TempDir()
	if _, ok, err := blob.ReadAnnouncement(dir); ok || err != nil {
		t.Fatalf("ReadAnnouncement of nothing = %v, %v", ok, err)
	}
	if err := blob.WriteAnnouncement(dir, 20261209); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(filepath.Join(dir, "announced.version"))
	if err != nil || string(data) != "20261209" {
		t.Fatalf("announced.version = %q, %v", data, err)
	}
	// As Java's watcher reads only the first line, so does Go's.
	if err := os.WriteFile(filepath.Join(dir, "announced.version"), []byte("42\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if v, ok, err := blob.ReadAnnouncement(dir); v != 42 || !ok || err != nil {
		t.Fatalf("ReadAnnouncement = %d, %v, %v", v, ok, err)
	}
	if err := os.WriteFile(filepath.Join(dir, "announced.version"), []byte("x"), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, _, err := blob.ReadAnnouncement(dir); err == nil {
		t.Fatalf("ReadAnnouncement of a malformed file succeeded")
	}
}

func TestFilesystemAnnouncementWatcherRefreshesSubscribers(t *testing.T) {
	ch := linearChain(t, 3)
	dir := t.TempDir()
	ch.writeTo(t, dir)
	w, err := NewFilesystemAnnouncementWatcher(dir, 5*time.Millisecond)
	if err != nil {
		t.Fatal(err)
	}
	defer w.Close()
	if v, err := w.Latest(bg); v != NoAnnouncementAvailable || err != nil {
		t.Fatalf("Latest() before any announcement = %d, %v", v, err)
	}
	rec := &recorder{}
	c := mustNew(t, FilesystemRetriever{Root: dir}, WithAnnouncementWatcher(w), WithRefreshListener(rec))
	for _, v := range []int64{1, 3, 2} {
		if err := blob.WriteAnnouncement(dir, v); err != nil {
			t.Fatal(err)
		}
		waitFor(t, func() bool { return c.Version() == v })
		requireVersion(t, c, ch, v)
	}
	if got, want := transitions(rec.take()), "snapshot:1,delta:2,delta:3,delta:2"; got != want {
		t.Fatalf("transitions %s, want %s", got, want)
	}
	if v, err := w.Latest(bg); v != 2 || err != nil {
		t.Fatalf("Latest() = %d, %v; want 2", v, err)
	}
}

func TestFilesystemAnnouncementWatcherStopsOnClose(t *testing.T) {
	ch := linearChain(t, 2)
	dir := t.TempDir()
	ch.writeTo(t, dir)
	if err := blob.WriteAnnouncement(dir, 1); err != nil {
		t.Fatal(err)
	}
	w, err := NewFilesystemAnnouncementWatcher(dir, 5*time.Millisecond)
	if err != nil {
		t.Fatal(err)
	}
	c := mustNew(t, FilesystemRetriever{Root: dir}, WithAnnouncementWatcher(w))
	if err := c.Refresh(bg); err != nil {
		t.Fatal(err)
	}
	requireVersion(t, c, ch, 1)
	if err := w.Close(); err != nil {
		t.Fatal(err)
	}
	if err := blob.WriteAnnouncement(dir, 2); err != nil {
		t.Fatal(err)
	}
	time.Sleep(50 * time.Millisecond)
	if c.Version() != 1 {
		t.Fatalf("a closed watcher refreshed the consumer to %d", c.Version())
	}
	// Refresh still reads the announcement.
	if err := c.Refresh(bg); err != nil {
		t.Fatal(err)
	}
	requireVersion(t, c, ch, 2)
}

func waitFor(t *testing.T, cond func() bool) {
	t.Helper()
	deadline := time.Now().Add(10 * time.Second)
	for !cond() {
		if time.Now().After(deadline) {
			t.Fatalf("condition not met within 10s")
		}
		time.Sleep(2 * time.Millisecond)
	}
}
