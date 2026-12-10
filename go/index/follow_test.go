// SPDX-License-Identifier: Apache-2.0

package index

import (
	"bytes"
	"context"
	"fmt"
	"io"
	"math"
	"math/rand"
	"slices"
	"sync"
	"sync/atomic"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// chainRetriever serves a chain of states produced by one write engine.
type chainRetriever struct {
	snapshots map[int64][]byte
	deltas    map[[2]int64][]byte
	noDeltas  bool // offer no deltas, so that consumers take snapshots
}

func (r *chainRetriever) SnapshotBlob(_ context.Context, desired int64) (consumer.Blob, bool, error) {
	for v := desired; v > 0; v-- {
		if _, ok := r.snapshots[v]; ok {
			return consumer.SnapshotOf(v), true, nil
		}
	}
	return consumer.Blob{}, false, nil
}

func (r *chainRetriever) DeltaBlob(_ context.Context, current, _ int64) (consumer.Blob, bool, error) {
	if _, ok := r.deltas[[2]int64{current, current + 1}]; ok && !r.noDeltas {
		return consumer.DeltaOf(current, current+1), true, nil
	}
	return consumer.Blob{}, false, nil
}

func (r *chainRetriever) ReverseDeltaBlob(context.Context, int64, int64) (consumer.Blob, bool, error) {
	return consumer.Blob{}, false, nil
}

func (r *chainRetriever) OpenBlob(_ context.Context, b consumer.Blob) (io.ReadCloser, error) {
	data, ok := r.deltas[[2]int64{b.FromVersion, b.ToVersion}]
	if b.IsSnapshot() {
		data, ok = r.snapshots[b.ToVersion]
	}
	if !ok {
		return nil, fmt.Errorf("%s not found", b)
	}
	return io.NopCloser(bytes.NewReader(data)), nil
}

type movie struct {
	id    int64
	title string
	year  int32
}

// movieChain produces versions 1..len(states) of a Movie type and an Other
// type, the given movies at each version. otherChanges lists versions at
// which only Other changes.
func movieChain(t testing.TB, states [][]movie, nullTitles bool) *chainRetriever {
	t.Helper()
	w := write.New()
	movieSchema := mustSchema(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
		{Name: "year", Type: schema.Int},
	}, "id"))
	for _, s := range []schema.Schema{
		mustSchema(schema.Object("String", []schema.Field{{Name: "value", Type: schema.String}})),
		movieSchema,
		mustSchema(schema.Object("Other", []schema.Field{{Name: "n", Type: schema.Int}})),
	} {
		if err := w.AddType(s); err != nil {
			t.Fatal(err)
		}
	}
	r := &chainRetriever{snapshots: map[int64][]byte{}, deltas: map[[2]int64][]byte{}}
	for v, movies := range states {
		version := int64(v + 1)
		for _, m := range movies {
			rec := write.Record{"id": m.id, "year": m.year}
			if !(nullTitles && m.title == "") {
				title, err := w.AddString(m.title)
				if err != nil {
					t.Fatal(err)
				}
				rec["title"] = write.Ref(title)
			}
			if _, err := w.Add("Movie", rec); err != nil {
				t.Fatal(err)
			}
		}
		if _, err := w.Add("Other", write.Record{"n": int32(version)}); err != nil {
			t.Fatal(err)
		}
		var snap, delta bytes.Buffer
		if err := w.WriteSnapshot(&snap); err != nil {
			t.Fatal(err)
		}
		r.snapshots[version] = snap.Bytes()
		if version > 1 {
			if err := w.WriteDelta(&delta); err != nil {
				t.Fatal(err)
			}
			r.deltas[[2]int64{version - 1, version}] = delta.Bytes()
		}
		w.PrepareForNextCycle()
	}
	return r
}

// churn returns the next state: a fraction of the movies removed, as many
// added, and some changed (same id, new year).
func churn(rng *rand.Rand, prev []movie, removeFrac, changeFrac float64, nextID *int64) []movie {
	var next []movie
	for _, m := range prev {
		switch x := rng.Float64(); {
		case x < removeFrac:
		case x < removeFrac+changeFrac:
			m.year = int32(1900 + rng.Intn(50))
			next = append(next, m)
		default:
			next = append(next, m)
		}
	}
	for len(next) < len(prev) {
		*nextID++
		next = append(next, movie{id: *nextID * 7, title: fmt.Sprintf("title-%d", *nextID), year: int32(1900 + rng.Intn(50))})
	}
	rng.Shuffle(len(next), func(i, j int) { next[i], next[j] = next[j], next[i] })
	return next
}

func initialMovies(rng *rand.Rand, n int, nextID *int64) []movie {
	var ms []movie
	for range n {
		*nextID++
		ms = append(ms, movie{id: *nextID * 7, title: fmt.Sprintf("title-%d", *nextID), year: int32(1900 + rng.Intn(50))})
	}
	return ms
}

func newConsumerAt(t testing.TB, r *chainRetriever, version int64, opts ...consumer.Option) *consumer.Consumer {
	t.Helper()
	c, err := consumer.New(r, opts...)
	if err != nil {
		t.Fatal(err)
	}
	if err := c.RefreshTo(context.Background(), version); err != nil {
		t.Fatal(err)
	}
	return c
}

// checkUniqueAgainstFresh compares every lookup of idx with an index built
// from scratch on engine.
func checkUniqueAgainstFresh(t *testing.T, idx *UniqueKey, engine read.Engine, keys [][]any) {
	t.Helper()
	fresh, err := NewUniqueKey(engine, idx.TypeName(), idx.Fields()...)
	if err != nil {
		t.Fatal(err)
	}
	for _, k := range keys {
		got, gotOK := idx.Find(k...)
		want, wantOK := fresh.Find(k...)
		if got == want && gotOK == wantOK {
			continue
		}
		// Of records sharing a key, either may be found.
		gotKey, _ := idx.RecordKey(got)
		wantKey, _ := fresh.RecordKey(want)
		if gotOK != wantOK || fmt.Sprint(gotKey) != fmt.Sprint(wantKey) {
			t.Fatalf("Find(%v) = %d/%v, fresh index %d/%v", k, got, gotOK, want, wantOK)
		}
	}
	// The table holds every record exactly once.
	s := idx.state.Load()
	seen := map[int32]bool{}
	for b := uint64(0); b < s.size; b++ {
		if v := s.slots.get(b); v != 0 {
			o := s.slotOrdinal(v)
			if seen[o] || !s.root.IsPopulated(o) {
				t.Fatalf("bucket %d holds ordinal %d: duplicate or not populated", b, o)
			}
			seen[o] = true
		}
	}
	if len(seen) != s.root.PopulatedCount() || s.count != len(seen) {
		t.Fatalf("table holds %d records (count %d), state has %d", len(seen), s.count, s.root.PopulatedCount())
	}
	if got, want := fmt.Sprint(idx.DuplicateKeys(0)), fmt.Sprint(fresh.DuplicateKeys(0)); got != want {
		t.Fatalf("DuplicateKeys = %s, fresh index %s", got, want)
	}
}

func TestUniqueKeyFollowsDeltasIncrementally(t *testing.T) {
	rng := rand.New(rand.NewSource(7))
	var nextID int64
	states := [][]movie{initialMovies(rng, 2000, &nextID)}
	for v := 1; v < 12; v++ {
		prev := states[len(states)-1]
		switch v {
		case 4:
			states = append(states, slices.Clone(prev)) // Movie unchanged
		case 8:
			states = append(states, churn(rng, prev, 0.3, 0, &nextID)) // too much churn
		default:
			states = append(states, churn(rng, prev, 0.03, 0.02, &nextID))
		}
	}
	r := movieChain(t, states, false)
	c := newConsumerAt(t, r, 1)

	byID, err := NewUniqueKey(c.Engine(), "Movie", "id")
	if err != nil {
		t.Fatal(err)
	}
	byTitle, err := NewUniqueKey(c.Engine(), "Movie", "title") // expands to title.value
	if err != nil {
		t.Fatal(err)
	}
	byYearID, err := NewUniqueKey(c.Engine(), "Movie", "year", "id")
	if err != nil {
		t.Fatal(err)
	}
	byYear, err := NewUniqueKey(c.Engine(), "Movie", "year") // many duplicates
	if err != nil {
		t.Fatal(err)
	}
	indexes := []*UniqueKey{byID, byTitle, byYearID, byYear}
	for _, idx := range indexes {
		if err := idx.ListenForDeltaUpdates(c); err != nil {
			t.Fatal(err)
		}
		defer idx.DetachFromDeltaUpdates()
	}
	var idKeys, titleKeys, yearIDKeys, yearKeys [][]any
	for _, st := range states {
		for _, m := range st {
			idKeys = append(idKeys, []any{m.id})
			titleKeys = append(titleKeys, []any{m.title})
			yearIDKeys = append(yearIDKeys, []any{m.year, m.id})
		}
	}
	idKeys = append(idKeys, []any{int64(-5)}, []any{int64(3)})
	for y := int32(1890); y < 1960; y++ {
		yearKeys = append(yearKeys, []any{y})
	}
	keys := [][][]any{idKeys, titleKeys, yearIDKeys, yearKeys}

	// Java's rule: a delta is applied incrementally unless it removes more
	// than a tenth of the records or the ordinals need more bits.
	wantRebuilt := 0
	for v := int64(2); v <= int64(len(states)); v++ {
		before, _ := c.Engine().Type("Movie")
		if err := c.RefreshTo(context.Background(), v); err != nil {
			t.Fatal(err)
		}
		after, _ := c.Engine().Type("Movie")
		removed := 0
		for o := range before.Object.Ordinals() {
			if !after.Object.IsPopulated(o) {
				removed++
			}
		}
		if removed*10 > before.Object.PopulatedCount() || bitsFor(uint64(before.Object.MaxOrdinal)+1) != bitsFor(uint64(after.Object.MaxOrdinal)+1) {
			wantRebuilt++
		}
		for n, idx := range indexes {
			if err := idx.LifecycleError(); err != nil {
				t.Fatalf("version %d: LifecycleError() = %v", v, err)
			}
			checkUniqueAgainstFresh(t, idx, c.Engine(), keys[n])
		}
	}
	if wantRebuilt < 1 || wantRebuilt > 3 {
		t.Fatalf("the chain needs %d rebuilds; the test wants some deltas of each kind", wantRebuilt)
	}
	for _, idx := range indexes {
		stats := idx.deltaCounts.Load()
		if stats.rebuilt != wantRebuilt || stats.incremental != len(states)-1-wantRebuilt {
			t.Errorf("%v: %d incremental updates and %d rebuilds, want %d and %d", idx.Fields(), stats.incremental, stats.rebuilt, len(states)-1-wantRebuilt, wantRebuilt)
		}
	}
}

func TestUniqueKeyDeltaUpdatePolicyAndFallbacks(t *testing.T) {
	rng := rand.New(rand.NewSource(3))
	var nextID int64
	states := [][]movie{initialMovies(rng, 300, &nextID)}
	for range 4 {
		states = append(states, churn(rng, states[len(states)-1], 0.02, 0.02, &nextID))
	}
	r := movieChain(t, states, false)

	t.Run("policy declines", func(t *testing.T) {
		c := newConsumerAt(t, r, 1)
		idx, err := NewUniqueKey(c.Engine(), "Movie", "id")
		if err != nil {
			t.Fatal(err)
		}
		var asked atomic.Int32
		idx.SetAllowDeltaUpdate(func() bool { asked.Add(1); return false })
		if err := idx.ListenForDeltaUpdates(c); err != nil {
			t.Fatal(err)
		}
		defer idx.DetachFromDeltaUpdates()
		if err := c.RefreshTo(context.Background(), 3); err != nil {
			t.Fatal(err)
		}
		if stats := idx.deltaCounts.Load(); stats.rebuilt != 2 || stats.incremental != 0 || asked.Load() != 2 {
			t.Fatalf("stats %+v, policy asked %d times; want 2 rebuilds", *stats, asked.Load())
		}
		idx.SetAllowDeltaUpdate(nil)
		if err := c.RefreshTo(context.Background(), 4); err != nil {
			t.Fatal(err)
		}
		if stats := idx.deltaCounts.Load(); stats.incremental != 1 {
			t.Fatalf("stats %+v, want an incremental update once allowed", *stats)
		}
		checkUniqueAgainstFresh(t, idx, c.Engine(), [][]any{{states[3][0].id}, {states[0][0].id}})
	})

	t.Run("index behind the consumer", func(t *testing.T) {
		// Built on version 1, listening from version 2: the next delta does
		// not follow the index's state, so the index rebuilds.
		c := newConsumerAt(t, r, 1)
		idx, err := NewUniqueKey(c.Engine(), "Movie", "id")
		if err != nil {
			t.Fatal(err)
		}
		if err := c.RefreshTo(context.Background(), 2); err != nil {
			t.Fatal(err)
		}
		if err := idx.ListenForDeltaUpdates(c); err != nil {
			t.Fatal(err)
		}
		defer idx.DetachFromDeltaUpdates()
		if err := c.RefreshTo(context.Background(), 3); err != nil {
			t.Fatal(err)
		}
		if stats := idx.deltaCounts.Load(); stats.rebuilt != 1 || stats.incremental != 0 {
			t.Fatalf("stats %+v, want a rebuild", *stats)
		}
		var keys [][]any
		for _, st := range states {
			for _, m := range st {
				keys = append(keys, []any{m.id})
			}
		}
		checkUniqueAgainstFresh(t, idx, c.Engine(), keys)
	})

	t.Run("snapshot", func(t *testing.T) {
		c := newConsumerAt(t, r, 1)
		idx, err := NewUniqueKey(c.Engine(), "Movie", "id")
		if err != nil {
			t.Fatal(err)
		}
		if err := idx.ListenForDeltaUpdates(c); err != nil {
			t.Fatal(err)
		}
		defer idx.DetachFromDeltaUpdates()
		// A consumer that cannot use deltas takes snapshots.
		c2 := newConsumerAt(t, &chainRetriever{snapshots: r.snapshots, deltas: r.deltas, noDeltas: true}, 1,
			consumer.WithDoubleSnapshotConfig(consumer.DoubleSnapshotConfig{AllowDoubleSnapshot: true}))
		if err := idx.ListenForDeltaUpdates(c2); err != nil {
			t.Fatal(err)
		}
		if err := c2.RefreshTo(context.Background(), 4); err != nil {
			t.Fatal(err)
		}
		if stats := idx.deltaCounts.Load(); stats.rebuilt != 1 {
			t.Fatalf("stats %+v, want a rebuild after the snapshot", *stats)
		}
		checkUniqueAgainstFresh(t, idx, c2.Engine(), [][]any{{states[3][0].id}, {states[0][0].id}})
		// Listening to c2 replaced the registration with c.
		if err := c.RefreshTo(context.Background(), 2); err != nil {
			t.Fatal(err)
		}
		checkUniqueAgainstFresh(t, idx, c2.Engine(), [][]any{{states[3][0].id}, {states[0][0].id}})
	})
}

func TestUniqueKeyUpdateFailureKeepsTheIndex(t *testing.T) {
	rng := rand.New(rand.NewSource(5))
	var nextID int64
	v1 := initialMovies(rng, 50, &nextID)
	v2 := slices.Clone(v1)
	v2 = append(v2, movie{id: -1, title: "", year: 1999}) // a null title
	r := movieChain(t, [][]movie{v1, v2, v1}, true)
	c := newConsumerAt(t, r, 1)
	idx, err := NewUniqueKey(c.Engine(), "Movie", "title")
	if err != nil {
		t.Fatal(err)
	}
	if err := idx.ListenForDeltaUpdates(c); err != nil {
		t.Fatal(err)
	}
	defer idx.DetachFromDeltaUpdates()
	if err := c.RefreshTo(context.Background(), 2); err != nil {
		t.Fatal(err)
	}
	if err := idx.LifecycleError(); err == nil {
		t.Fatal("LifecycleError() = nil after a delta adding a null key")
	}
	if _, ok := idx.Find(v1[0].title); !ok {
		t.Fatal("the index stopped answering after a failed update")
	}
	if _, err := NewUniqueKey(c.Engine(), "Movie", "title"); err == nil {
		t.Fatal("NewUniqueKey() over a null key field succeeded")
	}
	// The next update succeeds and clears the error.
	if err := c.RefreshTo(context.Background(), 3); err != nil {
		t.Fatal(err)
	}
	if err := idx.LifecycleError(); err != nil {
		t.Fatalf("LifecycleError() = %v after a good update", err)
	}
	checkUniqueAgainstFresh(t, idx, c.Engine(), [][]any{{v1[0].title}, {v1[1].title}})
}

func TestDetachStopsFollowing(t *testing.T) {
	rng := rand.New(rand.NewSource(9))
	var nextID int64
	v1 := initialMovies(rng, 20, &nextID)
	v2 := churn(rng, v1, 0.5, 0, &nextID)
	r := movieChain(t, [][]movie{v1, v2}, false)
	c := newConsumerAt(t, r, 1)
	u, _ := NewUniqueKey(c.Engine(), "Movie", "id")
	h, _ := NewHashIndex(c.Engine(), "Movie", "", "year")
	for _, l := range []interface {
		ListenForDeltaUpdates(Registrar) error
		DetachFromDeltaUpdates()
	}{u, h} {
		if err := l.ListenForDeltaUpdates(c); err != nil {
			t.Fatal(err)
		}
		if err := l.ListenForDeltaUpdates(c); err != nil { // idempotent
			t.Fatal(err)
		}
		l.DetachFromDeltaUpdates()
		l.DetachFromDeltaUpdates()
	}
	before := u.state.Load()
	beforeHash := h.state.Load()
	if err := c.RefreshTo(context.Background(), 2); err != nil {
		t.Fatal(err)
	}
	if u.state.Load() != before || h.state.Load() != beforeHash {
		t.Fatal("a detached index followed a refresh")
	}
	if err := u.ListenForDeltaUpdates(nil); err == nil {
		t.Fatal("ListenForDeltaUpdates(nil) succeeded")
	}
	var nilConsumer *consumer.Consumer
	if err := h.ListenForDeltaUpdates(nilConsumer); err == nil {
		t.Fatal("ListenForDeltaUpdates(nil *Consumer) succeeded")
	}
}

// Lookups run while the indexes follow a chain of deltas; each must give an
// answer of a state the index held during the lookup. Run with -race.
func TestLookupsDuringUpdatesSeeOneState(t *testing.T) {
	rng := rand.New(rand.NewSource(11))
	var nextID int64
	states := [][]movie{initialMovies(rng, 1500, &nextID)}
	for v := 1; v < 10; v++ {
		frac := 0.03
		if v == 5 {
			frac = 0.4
		}
		states = append(states, churn(rng, states[len(states)-1], frac, 0.03, &nextID))
	}
	r := movieChain(t, states, false)
	c := newConsumerAt(t, r, 1)
	u, err := NewUniqueKey(c.Engine(), "Movie", "id")
	if err != nil {
		t.Fatal(err)
	}
	h, err := NewHashIndex(c.Engine(), "Movie", "", "year")
	if err != nil {
		t.Fatal(err)
	}
	if err := u.ListenForDeltaUpdates(c); err != nil {
		t.Fatal(err)
	}
	defer u.DetachFromDeltaUpdates()
	if err := h.ListenForDeltaUpdates(c); err != nil {
		t.Fatal(err)
	}
	defer h.DetachFromDeltaUpdates()

	// The answers of each version, from indexes built for it.
	var ids []int64
	for _, st := range states {
		for _, m := range st {
			ids = append(ids, m.id)
		}
	}
	ids = slices.Compact(slices.Sorted(slices.Values(ids)))
	uniqueAnswers := make([]map[int64]int32, len(states))
	hashAnswers := make([]map[int32]string, len(states))
	for v := range states {
		e := newConsumerAt(t, r, int64(v+1)).Engine()
		fu, _ := NewUniqueKey(e, "Movie", "id")
		fh, _ := NewHashIndex(e, "Movie", "", "year")
		uniqueAnswers[v] = map[int64]int32{}
		for _, id := range ids {
			o, _ := fu.Find(id)
			uniqueAnswers[v][id] = o
		}
		hashAnswers[v] = map[int32]string{}
		for y := int32(1900); y < 1950; y++ {
			hashAnswers[v][y] = fmt.Sprint(fh.FindOrdinals(y))
		}
	}

	var version atomic.Int32 // the version index the consumer is at or past
	var wg sync.WaitGroup
	stop := make(chan struct{})
	for g := range 4 {
		wg.Add(1)
		go func(g int) {
			defer wg.Done()
			rng := rand.New(rand.NewSource(int64(g)))
			for {
				select {
				case <-stop:
					return
				default:
				}
				lo := int(version.Load())
				id := ids[rng.Intn(len(ids))]
				year := int32(1900 + rng.Intn(50))
				o, ok := u.Find(id)
				if !ok {
					o = -1
				}
				ords := fmt.Sprint(h.FindOrdinals(year))
				hi := min(int(version.Load())+1, len(states)-1)
				uniqueOK, hashOK := false, false
				for v := lo; v <= hi; v++ {
					uniqueOK = uniqueOK || uniqueAnswers[v][id] == o
					hashOK = hashOK || hashAnswers[v][year] == ords
				}
				if !uniqueOK {
					t.Errorf("Find(%d) = %d, no version in [%d, %d] gives that", id, o, lo+1, hi+1)
					return
				}
				if !hashOK {
					t.Errorf("FindOrdinals(%d) = %s, no version in [%d, %d] gives that", year, ords, lo+1, hi+1)
					return
				}
			}
		}(g)
	}
	for v := 1; v < len(states); v++ {
		if err := c.RefreshTo(context.Background(), int64(v+1)); err != nil {
			t.Fatal(err)
		}
		version.Store(int32(v))
	}
	close(stop)
	wg.Wait()
	if stats := u.deltaCounts.Load(); stats.incremental == 0 || stats.rebuilt == 0 {
		t.Fatalf("stats %+v: want both incremental updates and a rebuild", *stats)
	}
}

// A lookup's result carries the state it was found in, so that a reader
// following a consumer reads the records from the state that holds them,
// even after the index has moved on.
func TestLookupResultsCarryTheirState(t *testing.T) {
	r := movieChain(t, [][]movie{
		{{1, "a", 2001}, {2, "b", 2002}},
		{{2, "b", 2002}, {3, "c", 2003}},
	}, false)
	c := newConsumerAt(t, r, 1)
	pk, err := NewUniqueKey(c.Engine(), "Movie", "id")
	if err != nil {
		t.Fatal(err)
	}
	byYear, err := NewHashIndex(c.Engine(), "Movie", "", "year")
	if err != nil {
		t.Fatal(err)
	}
	for _, f := range []interface{ ListenForDeltaUpdates(Registrar) error }{pk, byYear} {
		if err := f.ListenForDeltaUpdates(c); err != nil {
			t.Fatal(err)
		}
	}
	m1 := pk.FindMatch(int64(1))
	h1 := byYear.FindMatches(int32(2001))
	miss := byYear.FindMatches(int32(1999))
	if !m1.Found || h1.Len() != 1 || miss.Len() != 0 {
		t.Fatalf("lookups at version 1: %+v, %d, %d", m1, h1.Len(), miss.Len())
	}
	// An index built directly over an engine has no version unless the
	// header records one; following the consumer gives it the version.
	if err := c.RefreshTo(context.Background(), 2); err != nil {
		t.Fatal(err)
	}
	m2 := pk.FindMatch(int64(3))
	h2 := byYear.FindMatches(int32(2003))
	if !m2.Found || m2.State().Version != 2 || h2.State().Version != 2 || byYear.FindMatches(int32(1)).State().Version != 2 {
		t.Fatalf("lookups at version 2 report versions %d, %d", m2.State().Version, h2.State().Version)
	}
	// The results taken at version 1 still read version 1's records,
	// although movie 1 is gone from version 2.
	read1 := func(s State, ordinal int32) int64 {
		movies, _ := s.Engine.Type("Movie")
		id, _ := movies.Object.ReadLong(ordinal, "id")
		return id
	}
	if id := read1(m1.State(), m1.Ordinal); id != 1 {
		t.Fatalf("FindMatch at version 1 reads movie %d", id)
	}
	if id := read1(h1.State(), h1.At(0)); id != 1 {
		t.Fatalf("FindMatches at version 1 reads movie %d", id)
	}
	if id := read1(m2.State(), m2.Ordinal); id != 3 {
		t.Fatalf("FindMatch at version 2 reads movie %d", id)
	}
	if (Match{}).State().Version != math.MinInt64 || (HashMatches{}).State().Version != math.MinInt64 {
		t.Fatal("zero results report a version")
	}
}

func TestStateOfReadsTheVersionHeaderTag(t *testing.T) {
	var e read.Engine
	if v := stateOf(e).Version; v != math.MinInt64 {
		t.Fatalf("no tag: version %d", v)
	}
	e.Header.HeaderTags = map[string]string{headerTagToVersion: "42"}
	if v := stateOf(e).Version; v != 42 {
		t.Fatalf("tagged: version %d", v)
	}
}
