// SPDX-License-Identifier: Apache-2.0

package consumer

import (
	"bytes"
	"context"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"sort"
	"strings"
	"sync"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/blob"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// chain is a blob store's worth of data: what a producer publishes for a
// sequence of versions, keyed by blob.
type chain struct {
	versions []int64
	blobs    map[Blob][]byte
	ids      map[int64][]int64 // the movie ids of each version
}

var movieSchema = func() schema.Schema {
	s, err := schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
	}, "id")
	if err != nil {
		panic(err)
	}
	return s
}()

var actorSchema = func() schema.Schema {
	s, err := schema.Object("Actor", []schema.Field{{Name: "id", Type: schema.Long}}, "id")
	if err != nil {
		panic(err)
	}
	return s
}()

// buildChain produces versions 1..len(ids), version v holding the movies
// ids[v-1], with one write engine across cycles as a producer does, so
// that ordinals are stable. Each version also records the producer's
// schema hash as a header tag, and holds one Actor per movie.
func buildChain(t testing.TB, ids ...[]int64) *chain {
	t.Helper()
	c := &chain{blobs: map[Blob][]byte{}, ids: map[int64][]int64{}}
	e := write.New()
	for _, s := range []schema.Schema{movieSchema, actorSchema} {
		if err := e.AddType(s); err != nil {
			t.Fatal(err)
		}
	}
	for i, set := range ids {
		v := int64(i + 1)
		if i > 0 {
			e.PrepareForNextCycle()
		}
		for _, id := range set {
			title, err := e.AddString(fmt.Sprintf("movie %d", id))
			if err != nil {
				t.Fatal(err)
			}
			if _, err := e.Add("Movie", write.Record{"id": id, "title": write.Ref(title)}); err != nil {
				t.Fatal(err)
			}
			if _, err := e.Add("Actor", write.Record{"id": id}); err != nil {
				t.Fatal(err)
			}
		}
		e.SetHeaderTag(HeaderTagSchemaHash, "producer-hash")
		e.SetHeaderTag("version", fmt.Sprint(v))
		var snap bytes.Buffer
		if err := e.WriteSnapshot(&snap); err != nil {
			t.Fatal(err)
		}
		if i > 0 {
			var delta, reverse bytes.Buffer
			if err := e.WriteDelta(&delta); err != nil {
				t.Fatal(err)
			}
			if err := e.WriteReverseDelta(&reverse); err != nil {
				t.Fatal(err)
			}
			c.blobs[DeltaOf(v-1, v)] = delta.Bytes()
			c.blobs[DeltaOf(v, v-1)] = reverse.Bytes()
		}
		c.blobs[SnapshotOf(v)] = snap.Bytes()
		c.versions = append(c.versions, v)
		c.ids[v] = slices.Sorted(slices.Values(set))
	}
	return c
}

// linearChain builds n versions, version v holding movies 1..v+1 minus v-1,
// so that every delta adds and removes records.
func linearChain(t testing.TB, n int) *chain {
	t.Helper()
	ids := make([][]int64, n)
	for v := 1; v <= n; v++ {
		for id := int64(1); id <= int64(v+1); id++ {
			if id != int64(v-1) {
				ids[v-1] = append(ids[v-1], id)
			}
		}
	}
	return buildChain(t, ids...)
}

// without returns a copy of the chain without the named blobs.
func (c *chain) without(names ...string) *chain {
	out := &chain{versions: c.versions, ids: c.ids, blobs: map[Blob][]byte{}}
	for b, data := range c.blobs {
		if !slices.Contains(names, b.String()) {
			out.blobs[b] = data
		}
	}
	return out
}

// corrupt returns a copy of the chain in which the named blobs are
// truncated.
func (c *chain) corrupt(names ...string) *chain {
	out := c.without()
	for b, data := range out.blobs {
		if slices.Contains(names, b.String()) {
			out.blobs[b] = data[:len(data)/2]
		}
	}
	return out
}

// writeTo lays the chain out in dir in Hollow's filesystem layout.
func (c *chain) writeTo(t testing.TB, dir string) {
	t.Helper()
	for b, data := range c.blobs {
		if err := os.WriteFile(filepath.Join(dir, b.String()), data, 0o644); err != nil {
			t.Fatal(err)
		}
	}
}

// memStore serves a chain as a BlobRetriever, counting the blobs it opens.
type memStore struct {
	c      *chain
	mu     sync.Mutex
	opened []string
}

func newMemStore(c *chain) *memStore { return &memStore{c: c} }

func (m *memStore) OpenBlob(_ context.Context, b Blob) (io.ReadCloser, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	data, ok := m.c.blobs[b]
	if !ok {
		return nil, fmt.Errorf("%s: %w", b, fs.ErrNotExist)
	}
	m.opened = append(m.opened, b.String())
	return io.NopCloser(bytes.NewReader(data)), nil
}

func (m *memStore) openedBlobs() []string {
	m.mu.Lock()
	defer m.mu.Unlock()
	return slices.Clone(m.opened)
}

func (m *memStore) SnapshotBlob(_ context.Context, desired int64) (Blob, bool, error) {
	return inventory(m.c.blobs).SnapshotBlob(context.Background(), desired)
}

func (m *memStore) DeltaBlob(_ context.Context, current, desired int64) (Blob, bool, error) {
	return inventory(m.c.blobs).DeltaBlob(context.Background(), current, desired)
}

func (m *memStore) ReverseDeltaBlob(_ context.Context, current, desired int64) (Blob, bool, error) {
	return inventory(m.c.blobs).ReverseDeltaBlob(context.Background(), current, desired)
}

// inventory answers BlobRetriever lookups over a set of blobs, without data.
type inventory map[Blob][]byte

func inventoryOf(names ...string) inventory {
	inv := inventory{}
	for _, n := range names {
		if v, ok := parseSnapshotName(n); ok {
			inv[SnapshotOf(v)] = nil
			continue
		}
		k, from, to, ok := parseDeltaName(n)
		if !ok {
			panic("bad blob name " + n)
		}
		inv[Blob{Kind: k, FromVersion: from, ToVersion: to}] = nil
	}
	return inv
}

// OpenBlob opens b's data, which an inventory made by inventoryOf does not
// hold.
func (inv inventory) OpenBlob(_ context.Context, b Blob) (io.ReadCloser, error) {
	data, ok := inv[b]
	if !ok || data == nil {
		return nil, fmt.Errorf("%s: %w", b, fs.ErrNotExist)
	}
	return io.NopCloser(bytes.NewReader(data)), nil
}

func (inv inventory) SnapshotBlob(_ context.Context, desired int64) (Blob, bool, error) {
	best, found := Blob{}, false
	for b := range inv {
		if b.IsSnapshot() && b.ToVersion <= desired && (!found || b.ToVersion > best.ToVersion) {
			best, found = b, true
		}
	}
	return best, found, nil
}

func (inv inventory) DeltaBlob(_ context.Context, current, desired int64) (Blob, bool, error) {
	return inv.deltaFrom(blob.Delta, current, desired)
}

func (inv inventory) ReverseDeltaBlob(_ context.Context, current, desired int64) (Blob, bool, error) {
	return inv.deltaFrom(blob.ReverseDelta, current, desired)
}

func (inv inventory) deltaFrom(kind blob.Kind, current, desired int64) (Blob, bool, error) {
	var candidates []Blob
	for b := range inv {
		if b.Kind == kind && b.FromVersion == current {
			candidates = append(candidates, b)
		}
	}
	b, ok := ChooseDelta(candidates, desired)
	return b, ok, nil
}

// recorder records every listener event as a line of text.
type recorder struct {
	mu     sync.Mutex
	events []string
}

var (
	_ TransitionAwareRefreshListener = (*recorder)(nil)
	_ VersionDetectedListener        = (*recorder)(nil)
)

func (r *recorder) add(format string, args ...any) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.events = append(r.events, fmt.Sprintf(format, args...))
}

func (r *recorder) take() []string {
	r.mu.Lock()
	defer r.mu.Unlock()
	out := r.events
	r.events = nil
	return out
}

func (r *recorder) VersionDetected(info VersionInfo) { r.add("versionDetected %d", info.Version) }
func (r *recorder) RefreshStarted(cur, req int64)    { r.add("refreshStarted %s %d", ver(cur), req) }
func (r *recorder) SnapshotUpdateOccurred(v int64, _ read.Engine) {
	r.add("snapshotUpdateOccurred %d", v)
}
func (r *recorder) DeltaUpdateOccurred(v int64, _ read.Engine) { r.add("deltaUpdateOccurred %d", v) }
func (r *recorder) BlobLoaded(b Blob)                          { r.add("blobLoaded %s", b) }
func (r *recorder) RefreshSuccessful(before, after, req int64) {
	r.add("refreshSuccessful %s %d %d", ver(before), after, req)
}
func (r *recorder) RefreshFailed(before, after, req int64, _ error) {
	r.add("refreshFailed %s %s %d", ver(before), ver(after), req)
}
func (r *recorder) TransitionsPlanned(before, desired int64, snapshot bool, kinds []blob.Kind) {
	names := make([]string, len(kinds))
	for i, k := range kinds {
		names[i] = string(k)
	}
	r.add("transitionsPlanned %s %d %v [%s]", ver(before), desired, snapshot, strings.Join(names, " "))
}
func (r *recorder) SnapshotApplied(v int64, _ read.Engine) { r.add("snapshotApplied %d", v) }
func (r *recorder) DeltaApplied(from, to int64, _ read.Engine) {
	r.add("deltaApplied %d-%d", from, to)
}

func ver(v int64) string {
	if v == VersionNone {
		return "none"
	}
	return fmt.Sprint(v)
}

// transitions keeps a recorder's snapshotApplied and deltaApplied events,
// in the parity suite's notation.
func transitions(events []string) string {
	var out []string
	for _, e := range events {
		if v, ok := strings.CutPrefix(e, "snapshotApplied "); ok {
			out = append(out, "snapshot:"+v)
		} else if v, ok := strings.CutPrefix(e, "deltaApplied "); ok {
			_, to, _ := strings.Cut(v, "-")
			out = append(out, "delta:"+to)
		}
	}
	return strings.Join(out, ",")
}

// movieIDs returns the ids of the movies an engine holds, sorted.
func movieIDs(t testing.TB, e read.Engine) []int64 {
	t.Helper()
	movies, ok := e.Type("Movie")
	if !ok {
		t.Fatalf("Movie type missing")
	}
	var ids []int64
	for o := range movies.Object.Ordinals() {
		id, ok := movies.Object.ReadLong(o, "id")
		if !ok {
			t.Fatalf("Movie %d has no id", o)
		}
		ids = append(ids, id)
	}
	sort.Slice(ids, func(i, j int) bool { return ids[i] < ids[j] })
	return ids
}

// requireVersion checks that the consumer is at version v with v's data.
func requireVersion(t testing.TB, c *Consumer, ch *chain, v int64) {
	t.Helper()
	if got := c.Version(); got != v {
		t.Fatalf("Version() = %s, want %d", ver(got), v)
	}
	if got, want := movieIDs(t, c.Engine()), ch.ids[v]; !slices.Equal(got, want) {
		t.Fatalf("version %d holds movies %v, want %v", v, got, want)
	}
}

func mustNew(t testing.TB, r BlobRetriever, opts ...Option) *Consumer {
	t.Helper()
	c, err := New(r, opts...)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	return c
}
