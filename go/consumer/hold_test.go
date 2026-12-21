// SPDX-License-Identifier: Apache-2.0

package consumer

import (
	"errors"
	"slices"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
)

func ordinalsOf(s read.OrdinalSet) []int32 { return slices.Collect(s.All()) }

func TestHoldTheCurrentVersion(t *testing.T) {
	ch := linearChain(t, 3)
	c := mustNew(t, newMemStore(ch))
	if err := c.RefreshTo(bg, 1); err != nil {
		t.Fatal(err)
	}
	h, err := c.HoldVersion(bg, 1)
	if err != nil {
		t.Fatal(err)
	}
	defer h.Close()
	if h.Version() != 1 || h.TransitionsApplied() != 0 || h.HeaderTags()["version"] != "1" {
		t.Fatalf("hold: version %d, transitions %d, tags %v", h.Version(), h.TransitionsApplied(), h.HeaderTags())
	}
	if err := c.RefreshTo(bg, 3); err != nil {
		t.Fatal(err)
	}
	if got := movieIDs(t, h.Engine()); !slices.Equal(got, ch.ids[1]) {
		t.Fatalf("held version reads %v, want %v", got, ch.ids[1])
	}
	if h.DeltasBehindEngine() != 2 {
		t.Fatalf("DeltasBehindEngine() = %d, want 2", h.DeltasBehindEngine())
	}
	pop, ok := h.PopulatedOrdinals("Movie")
	if !ok || pop.Len() != len(ch.ids[1]) {
		t.Fatalf("PopulatedOrdinals(Movie) = %v, %v", ordinalsOf(pop), ok)
	}
	if _, ok := h.PopulatedOrdinals("Nope"); ok {
		t.Fatalf("PopulatedOrdinals of a missing type")
	}
	stats := c.LongevityStats()
	if stats.OpenHolds != 1 || stats.OldestHoldVersion != 1 || stats.DeltasPastOldestHold != 2 || stats.RetainedDeltas != 2 {
		t.Fatalf("LongevityStats() = %+v", stats)
	}
	h.Close()
	h.Close()
	if stats := c.LongevityStats(); stats.OpenHolds != 0 || stats.RetainedDeltas != 0 || stats.OldestHoldVersion != VersionNone {
		t.Fatalf("LongevityStats() after close = %+v", stats)
	}
	// The engine of a closed hold stays readable.
	if got := movieIDs(t, h.Engine()); !slices.Equal(got, ch.ids[1]) {
		t.Fatalf("closed hold reads %v", got)
	}
}

func TestHoldAnotherVersionRefreshesToIt(t *testing.T) {
	ch := linearChain(t, 4)
	c := mustNew(t, newMemStore(ch))
	h, err := c.HoldVersion(bg, 2)
	if err != nil {
		t.Fatal(err)
	}
	defer h.Close()
	if h.TransitionsApplied() != 1 { // snapshot-2
		t.Fatalf("TransitionsApplied() = %d, want 1", h.TransitionsApplied())
	}
	requireVersion(t, c, ch, 2)
	h4, err := c.HoldVersion(bg, 4)
	if err != nil {
		t.Fatal(err)
	}
	defer h4.Close()
	if h4.TransitionsApplied() != 2 {
		t.Fatalf("TransitionsApplied() = %d, want 2", h4.TransitionsApplied())
	}
	// A version an open hold holds is held at once.
	h2, err := c.HoldVersion(bg, 2)
	if err != nil || h2.TransitionsApplied() != 0 || c.Version() != 4 {
		t.Fatalf("hold of a held version: %v, transitions %d, consumer at %d", err, h2.TransitionsApplied(), c.Version())
	}
	h2.Close()
	if _, err := c.HoldVersion(bg, 9); !errors.Is(err, ErrVersionNotReachable) {
		t.Fatalf("HoldVersion(9) error = %v, want ErrVersionNotReachable", err)
	}
	if _, err := c.HoldVersion(bg, VersionLatest); err == nil {
		t.Fatalf("HoldVersion(VersionLatest) succeeded")
	}
}

// The first hold can start several deltas into a snapshot. A failed
// snapshot plan must restore that hold and its accumulated changes.
func TestFirstHoldAfterDeltasSurvivesFailedSnapshotPlan(t *testing.T) {
	ch := linearChain(t, 5)
	c := mustNew(t, newMemStore(ch.without("snapshot-5").corrupt("delta-4-5")))
	for _, v := range []int64{1, 2} {
		if err := c.RefreshTo(bg, v); err != nil {
			t.Fatal(err)
		}
		if c.holds.current != nil {
			t.Fatal("ordinary refresh allocated a hold lineage")
		}
	}
	h2, err := c.HoldVersion(bg, 2)
	if err != nil {
		t.Fatal(err)
	}
	defer h2.Close()
	if err := c.RefreshTo(bg, 3); err != nil {
		t.Fatal(err)
	}
	c.ForceDoubleSnapshotNextUpdate()
	if _, err := c.HoldVersion(bg, 5); err == nil {
		t.Fatal("hold over a corrupt delta succeeded")
	}
	requireVersion(t, c, ch, 3)
	if stats := c.LongevityStats(); stats.OpenHolds != 1 || stats.OldestHoldVersion != 2 || stats.RetainedDeltas != 1 {
		t.Fatalf("holds after rollback = %+v", stats)
	}
	h3, err := c.HoldVersion(bg, 3)
	if err != nil {
		t.Fatal(err)
	}
	defer h3.Close()
	d, err := h3.DiffFrom(h2)
	if err != nil || !d.Incremental || d.DeltaCount != 1 {
		t.Fatalf("diff after rollback = %+v, %v", d, err)
	}
}

// A diff combines the deltas between two holds.
func TestDiffBetweenHolds(t *testing.T) {
	// Movie ordinals are stable across cycles; ids 1..5 get ordinals as
	// they are first added.
	ch := buildChain(t, []int64{1, 2, 3}, []int64{1, 3, 4}, []int64{1, 4, 5}, []int64{1, 5})
	c := mustNew(t, newMemStore(ch))
	h1, err := c.HoldVersion(bg, 1)
	if err != nil {
		t.Fatal(err)
	}
	defer h1.Close()
	if err := c.RefreshTo(bg, 4); err != nil {
		t.Fatal(err)
	}
	h4, err := c.HoldVersion(bg, 4)
	if err != nil {
		t.Fatal(err)
	}
	defer h4.Close()

	d, err := h4.DiffFrom(h1)
	if err != nil {
		t.Fatal(err)
	}
	if !d.Incremental || d.DeltaCount != 3 || d.FromVersion != 1 || d.ToVersion != 4 {
		t.Fatalf("diff %+v", d)
	}
	// Movies 2 and 3 are gone and 5 is new; 4 came and went. The ordinal
	// of movie 2 is reused for movie 5, so it is both removed and added.
	wantRemoved := []int32{ordinalOf(t, h1, 2), ordinalOf(t, h1, 3)}
	wantAdded := []int32{ordinalOf(t, h4, 5)}
	slices.Sort(wantRemoved)
	if !slices.Contains(wantRemoved, wantAdded[0]) {
		t.Fatalf("fixture: movie 5 does not reuse a removed ordinal")
	}
	if got := ordinalsOf(d.Removed["Movie"]); !slices.Equal(got, wantRemoved) {
		t.Fatalf("removed Movie ordinals %v, want %v", got, wantRemoved)
	}
	if got := ordinalsOf(d.Added["Movie"]); !slices.Equal(got, wantAdded) {
		t.Fatalf("added Movie ordinals %v, want %v", got, wantAdded)
	}
	if !slices.Contains(d.ChangedTypes(), "Movie") || !slices.Contains(d.ChangedTypes(), "String") {
		t.Fatalf("ChangedTypes() = %v", d.ChangedTypes())
	}
	// The reverse diff swaps them.
	r, err := h1.DiffFrom(h4)
	if err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(ordinalsOf(r.Removed["Movie"]), wantAdded) || !slices.Equal(ordinalsOf(r.Added["Movie"]), wantRemoved) {
		t.Fatalf("reverse diff %v / %v", ordinalsOf(r.Removed["Movie"]), ordinalsOf(r.Added["Movie"]))
	}
	h1.Close()
	if _, err := h4.DiffFrom(h1); err == nil {
		t.Fatalf("diff with a closed hold succeeded")
	}
}

// While a hold is open, other refreshes are background refreshes: they
// stop at the lead limit and leave a double snapshot to the next hold.
func TestBackgroundRefreshesWhileAHoldIsOpen(t *testing.T) {
	ch := linearChain(t, 5)
	rec := &recorder{}
	c := mustNew(t, newMemStore(ch.without("delta-3-4")), WithRefreshListener(rec),
		WithHeldVersionsConfig(HeldVersionsConfig{MaxDeltasPastOldestHold: 2}))
	h, err := c.HoldVersion(bg, 1)
	if err != nil {
		t.Fatal(err)
	}
	// Two deltas past the hold reach the lead limit, so the refresh to 5
	// stops at 3.
	if err := c.RefreshTo(bg, 2); err != nil {
		t.Fatal(err)
	}
	if err := c.RefreshTo(bg, 3); err != nil {
		t.Fatal(err)
	}
	rec.take()
	if err := c.RefreshTo(bg, 5); err != nil {
		t.Fatal(err)
	}
	if ev := rec.take(); c.Version() != 3 || len(ev) != 0 {
		t.Fatalf("refresh at the lead limit: version %d, events %v", c.Version(), ev)
	}
	h.Close()
	// With a hold at 3 the refresh to 5 needs a double snapshot (delta-3-4
	// is missing), which a background refresh leaves to the next hold.
	h3, err := c.HoldVersion(bg, 3)
	if err != nil {
		t.Fatal(err)
	}
	defer h3.Close()
	if err := c.RefreshTo(bg, 5); err == nil {
		t.Fatalf("background refresh needing a double snapshot succeeded")
	}
	requireVersion(t, c, ch, 3)
	h5, err := c.HoldVersion(bg, 5)
	if err != nil {
		t.Fatal(err)
	}
	defer h5.Close()
	requireVersion(t, c, ch, 5)
	if got := transitions(rec.take()); got != "snapshot:5" {
		t.Fatalf("hold transitions %s, want snapshot:5", got)
	}
	// Holds on different snapshots have unrelated ordinals.
	d, err := h5.DiffFrom(h3)
	if err != nil || d.Incremental || d.DeltaCount != -1 {
		t.Fatalf("diff across a double snapshot: %+v, %v", d, err)
	}
	// The replaced state's hold no longer falls behind.
	if h3.DeltasBehindEngine() != 0 {
		t.Fatalf("DeltasBehindEngine() of a replaced state's hold = %d", h3.DeltasBehindEngine())
	}
	if got := movieIDs(t, h3.Engine()); !slices.Equal(got, ch.ids[3]) {
		t.Fatalf("hold on the replaced state reads %v", got)
	}
}

// ordinalOf returns the ordinal of the movie with the given id in a hold.
func ordinalOf(t *testing.T, h *VersionHold, id int64) int32 {
	t.Helper()
	movies, _ := h.Engine().Type("Movie")
	for o := range movies.Object.Ordinals() {
		if v, _ := movies.Object.ReadLong(o, "id"); v == id {
			return o
		}
	}
	t.Fatalf("movie %d not in version %d", id, h.Version())
	return -1
}

// A background refresh that would need a forced double snapshot leaves it
// to the next hold.
func TestBackgroundRefreshLeavesAForcedDoubleSnapshotToTheNextHold(t *testing.T) {
	ch := linearChain(t, 3)
	rec := &recorder{}
	c := mustNew(t, newMemStore(ch), WithRefreshListener(rec))
	h, err := c.HoldVersion(bg, 1)
	if err != nil {
		t.Fatal(err)
	}
	defer h.Close()
	c.ForceDoubleSnapshotNextUpdate()
	if err := c.RefreshTo(bg, 2); err == nil {
		t.Fatalf("background refresh needing a double snapshot succeeded")
	}
	requireVersion(t, c, ch, 1)
	h2, err := c.HoldVersion(bg, 2)
	if err != nil {
		t.Fatal(err)
	}
	defer h2.Close()
	requireVersion(t, c, ch, 2)
	if got := transitions(rec.take()); got != "snapshot:1,snapshot:2" {
		t.Fatalf("transitions %s, want snapshot:1,snapshot:2", got)
	}
	// Without open holds of the new state, refreshes are no longer
	// background ones.
	h2.Close()
	if err := c.RefreshTo(bg, 3); err != nil {
		t.Fatal(err)
	}
	requireVersion(t, c, ch, 3)
}
