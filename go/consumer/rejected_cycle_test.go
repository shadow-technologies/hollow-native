// SPDX-License-Identifier: Apache-2.0

package consumer_test

import (
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"slices"
	"sync"
	"testing"

	. "github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// The data model of these tests: movies with a title, and one actor per
// movie.
var (
	movieSchema = mustSchema(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
	}, "id"))
	actorSchema = mustSchema(schema.Object("Actor", []schema.Field{{Name: "id", Type: schema.Long}}, "id"))
)

func mustSchema(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}

func movieIDs(t testing.TB, e read.Engine) []int64 {
	t.Helper()
	movies, ok := e.Type("Movie")
	if !ok {
		t.Fatalf("Movie type missing")
	}
	var ids []int64
	for o := range movies.Object.Ordinals() {
		id, _ := movies.Object.ReadLong(o, "id")
		ids = append(ids, id)
	}
	slices.Sort(ids)
	return ids
}

func mustNew(t testing.TB, r BlobRetriever, opts ...Option) *Consumer {
	t.Helper()
	c, err := New(r, opts...)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	return c
}

// A producer publishes a cycle's blobs before validating it, so a cycle
// that fails validation leaves blobs to a version that is never announced
// unless the publisher withdraws them. These tests run that sequence
// through a real producer and check that a consumer never lands on, or
// passes through, the rejected version: with double snapshots allowed and
// disallowed, and with a store that was cleaned up (a Withdrawer
// publisher) and one that was not (as Java leaves it).

// openRecorder records the blobs a consumer opens.
type openRecorder struct {
	BlobRetriever
	mu     sync.Mutex
	opened []string
}

func (r *openRecorder) OpenBlob(ctx context.Context, b Blob) (io.ReadCloser, error) {
	r.mu.Lock()
	r.opened = append(r.opened, b.String())
	r.mu.Unlock()
	return r.BlobRetriever.OpenBlob(ctx, b)
}

func (r *openRecorder) take() []string {
	r.mu.Lock()
	defer r.mu.Unlock()
	out := r.opened
	r.opened = nil
	return out
}

// rejectedStore is a blob store written by a producer whose versions come
// from versions and whose validator rejects any state holding movie 99.
type rejectedStore struct {
	t        *testing.T
	dir      string
	producer *producer.Producer
}

func newRejectedStore(t *testing.T, withdraw bool, versions ...int64) *rejectedStore {
	t.Helper()
	dir := t.TempDir()
	fsPub, err := producer.NewFilesystemPublisher(dir)
	if err != nil {
		t.Fatal(err)
	}
	var pub producer.Publisher = fsPub
	if !withdraw {
		// A Publisher that is not a Withdrawer: the failed cycle's blobs
		// stay, as Java's producer leaves them.
		pub = producer.PublisherFunc(fsPub.Publish)
	}
	next := 0
	minter := producer.VersionMinterFunc(func() int64 { v := versions[next]; next++; return v })
	reject := producer.NamedValidator("no-99", func(_ context.Context, s *producer.ReadState) error {
		if slices.Contains(movieIDs(t, *s.Engine), 99) {
			return errors.New("movie 99 is not allowed")
		}
		return nil
	})
	p, err := producer.New(pub, producer.WithVersionMinter(minter), producer.WithValidator(reject),
		producer.WithBlobStager(producer.NewInMemoryBlobStager()))
	if err != nil {
		t.Fatal(err)
	}
	if err := p.InitializeDataModel(movieSchema, actorSchema); err != nil {
		t.Fatal(err)
	}
	return &rejectedStore{t: t, dir: dir, producer: p}
}

// cycle runs a cycle of the given movie ids and reports whether it failed.
func (s *rejectedStore) cycle(ids ...int64) (failed bool) {
	s.t.Helper()
	_, err := s.producer.RunCycle(context.Background(), func(ws *producer.WriteState) error {
		e := ws.Engine()
		for _, id := range ids {
			title, err := e.AddString(fmt.Sprintf("movie %d", id))
			if err != nil {
				return err
			}
			if _, err := e.Add("Movie", write.Record{"id": id, "title": write.Ref(title)}); err != nil {
				return err
			}
			if _, err := e.Add("Actor", write.Record{"id": id}); err != nil {
				return err
			}
		}
		return nil
	})
	return err != nil
}

func (s *rejectedStore) has(name string) bool {
	_, err := os.Stat(filepath.Join(s.dir, name))
	return err == nil
}

func (s *rejectedStore) restore(version int64) {
	s.t.Helper()
	f, err := os.Open(filepath.Join(s.dir, fmt.Sprintf("snapshot-%d", version)))
	if err != nil {
		s.t.Fatal(err)
	}
	defer f.Close()
	engine, err := read.ReadSnapshot(f)
	if err != nil {
		s.t.Fatal(err)
	}
	if err := s.producer.RestoreState(version, &engine); err != nil {
		s.t.Fatal(err)
	}
}

func refreshExpect(t *testing.T, c *Consumer, rec *openRecorder, to int64, wantIDs []int64, wantOpened ...string) {
	t.Helper()
	rec.take()
	if err := c.RefreshTo(context.Background(), to); err != nil {
		t.Fatalf("RefreshTo(%d) error = %v", to, err)
	}
	if got := c.Version(); got != to {
		t.Fatalf("RefreshTo(%d) landed on version %d", to, got)
	}
	if got := movieIDs(t, c.Engine()); !slices.Equal(got, wantIDs) {
		t.Fatalf("version %d holds movies %v, want %v", to, got, wantIDs)
	}
	if got := rec.take(); !slices.Equal(got, wantOpened) {
		t.Fatalf("RefreshTo(%d) applied %v, want %v", to, got, wantOpened)
	}
}

func forEachRejectedCase(t *testing.T, run func(t *testing.T, withdraw bool, config DoubleSnapshotConfig)) {
	for _, withdraw := range []bool{true, false} {
		for _, allow := range []bool{true, false} {
			name := fmt.Sprintf("withdrawn=%v/allowDoubleSnapshot=%v", withdraw, allow)
			t.Run(name, func(t *testing.T) {
				run(t, withdraw, DoubleSnapshotConfig{AllowDoubleSnapshot: allow, MaxDeltasBeforeDoubleSnapshot: 32})
			})
		}
	}
}

// Version 2 fails validation after publishing delta-1-2; version 3 then
// publishes delta-1-3. A consumer at 1 asked for 3 (or for the latest
// version) must apply delta-1-3, and back, reversedelta-3-1.
func TestRefreshSkipsRejectedCycle(t *testing.T) {
	forEachRejectedCase(t, func(t *testing.T, withdraw bool, config DoubleSnapshotConfig) {
		s := newRejectedStore(t, withdraw, 1, 2, 3)
		if s.cycle(1, 2) || !s.cycle(1, 2, 99) || s.cycle(1, 3) {
			t.Fatal("expected cycles 1 and 3 to succeed and 2 to fail")
		}
		for _, name := range []string{"delta-1-2", "reversedelta-2-1", "snapshot-2", "header-2"} {
			if s.has(name) == withdraw {
				t.Errorf("%s present = %v with withdrawn = %v", name, s.has(name), withdraw)
			}
		}
		for _, name := range []string{"snapshot-1", "delta-1-3", "reversedelta-3-1", "snapshot-3"} {
			if !s.has(name) {
				t.Errorf("%s is missing", name)
			}
		}

		rec := &openRecorder{BlobRetriever: FilesystemRetriever{Root: s.dir}}
		c := mustNew(t, rec, WithDoubleSnapshotConfig(config))
		refreshExpect(t, c, rec, 1, []int64{1, 2}, "snapshot-1")
		refreshExpect(t, c, rec, 3, []int64{1, 3}, "delta-1-3")
		refreshExpect(t, c, rec, 1, []int64{1, 2}, "reversedelta-3-1")

		// Refreshing to the latest version reaches 3 as well.
		rec.take()
		if err := c.Refresh(context.Background()); err != nil {
			t.Fatal(err)
		}
		if c.Version() != 3 || !slices.Equal(rec.take(), []string{"delta-1-3"}) {
			t.Fatalf("Refresh() landed on %d", c.Version())
		}
	})
}

// With sparse snapshots a rejected snapshot can be the newest one below
// the requested version, with no deltas out of it. The valid path starts
// earlier. This layout also occurs in stores written by older producers.
func TestColdLoadSkipsRejectedSnapshot(t *testing.T) {
	s := newRejectedStore(t, false, 1, 2, 3, 4)
	if s.cycle(1) || s.cycle(2) || !s.cycle(99) || s.cycle(4) {
		t.Fatal("expected only cycle 3 to fail")
	}
	for _, name := range []string{"snapshot-2", "snapshot-4"} {
		if err := os.Remove(filepath.Join(s.dir, name)); err != nil {
			t.Fatal(err)
		}
	}
	rec := &openRecorder{BlobRetriever: FilesystemRetriever{Root: s.dir}}
	c := mustNew(t, rec)
	refreshExpect(t, c, rec, 4, []int64{4}, "snapshot-1", "delta-1-2", "delta-2-4")
	if err := s.producer.Restore(context.Background(), 4, rec); err != nil {
		t.Fatalf("restore with rejected snapshot: %v", err)
	}
	if got := rec.take(); !slices.Equal(got, []string{"snapshot-1", "delta-1-2", "delta-2-4"}) {
		t.Fatalf("restore opened %v", got)
	}
}

// Two cycles mint version 3: the first, from version 2, fails validation
// after publishing delta-2-3 and reversedelta-3-2; the producer is then
// restored to version 1 and the second, from 1, succeeds. A consumer at the
// good version 3 has two reverse deltas to choose from and must take
// reversedelta-3-1 to reach 1; at 1 it has delta-1-2 and delta-1-3 and must
// take delta-1-3 to reach 3.
func TestRefreshChoosesAmongReverseDeltas(t *testing.T) {
	forEachRejectedCase(t, func(t *testing.T, withdraw bool, config DoubleSnapshotConfig) {
		s := newRejectedStore(t, withdraw, 1, 2, 3, 3)
		if s.cycle(1, 2) || s.cycle(1, 2, 4) || !s.cycle(2, 4, 99) {
			t.Fatal("expected cycles 1 and 2 to succeed and the first 3 to fail")
		}
		s.restore(1)
		if s.cycle(1, 3) {
			t.Fatal("the second cycle 3 failed")
		}
		for _, name := range []string{"delta-2-3", "reversedelta-3-2"} {
			if s.has(name) == withdraw {
				t.Errorf("%s present = %v with withdrawn = %v", name, s.has(name), withdraw)
			}
		}

		rec := &openRecorder{BlobRetriever: FilesystemRetriever{Root: s.dir}}
		c := mustNew(t, rec, WithDoubleSnapshotConfig(config))
		refreshExpect(t, c, rec, 3, []int64{1, 3}, "snapshot-3")
		refreshExpect(t, c, rec, 1, []int64{1, 2}, "reversedelta-3-1")
		refreshExpect(t, c, rec, 3, []int64{1, 3}, "delta-1-3")
		refreshExpect(t, c, rec, 1, []int64{1, 2}, "reversedelta-3-1")
		refreshExpect(t, c, rec, 2, []int64{1, 2, 4}, "delta-1-2")
	})
}

func TestChooseDelta(t *testing.T) {
	d := func(from int64, tos ...int64) []Blob {
		var out []Blob
		for _, to := range tos {
			out = append(out, DeltaOf(from, to))
		}
		return out
	}
	for _, tc := range []struct {
		candidates []Blob
		desired    int64
		want       string
	}{
		{d(1, 2, 3), 3, "delta-1-3"},
		{d(1, 3, 2), 3, "delta-1-3"},
		{d(1, 2, 3), 2, "delta-1-2"},
		{d(1, 2, 4), 3, "delta-1-2"},
		{d(1, 5, 4), 3, "delta-1-4"}, // every one passes 3: the planner applies none
		{d(1, 2, 3), VersionLatest, "delta-1-3"},
		{d(5, 3, 4), 3, "reversedelta-5-3"},
		{d(5, 4, 3), 4, "reversedelta-5-4"},
		{d(5, 4, 1), 2, "reversedelta-5-4"},
		{d(5, 1, 2), 3, "reversedelta-5-2"}, // every one passes 3: the nearest below
		{nil, 3, "none"},
	} {
		got := "none"
		if b, ok := ChooseDelta(tc.candidates, tc.desired); ok {
			got = b.String()
		}
		if got != tc.want {
			t.Errorf("ChooseDelta(%v, %d) = %s, want %s", tc.candidates, tc.desired, got, tc.want)
		}
	}
}
