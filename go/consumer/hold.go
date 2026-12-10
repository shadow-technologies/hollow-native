// SPDX-License-Identifier: Apache-2.0

package consumer

import (
	"context"
	"errors"
	"fmt"
	"maps"
	"math/bits"
	"slices"
	"sync"

	"github.com/shadow-technologies/hollow-native/go/read"
)

// ErrVersionNotReachable is returned by HoldVersion when no transition
// lands on the version.
var ErrVersionNotReachable = errors.New("version not reachable")

// HeldVersionsConfig configures version holds: Java's HeldVersionsConfig.
type HeldVersionsConfig struct {
	// MaxDeltasPastOldestHold stops refreshes other than HoldVersion's once
	// the consumer is this many deltas past its oldest open hold.
	MaxDeltasPastOldestHold int
}

// DefaultHeldVersionsConfig is Java's default.
var DefaultHeldVersionsConfig = HeldVersionsConfig{MaxDeltasPastOldestHold: 120}

// VersionHold keeps one version readable, however far the consumer moves
// on: Java's HollowVersionHold. In Go every engine a consumer hands out
// stays valid, so a hold adds what that alone does not give: holding a
// version by number (refreshing to it if need be), the populated ordinals
// of the held version, diffs between holds, and back-pressure on
// background refreshes while it is open.
type VersionHold struct {
	version            int64
	state              *holder
	lineage            *lineage
	transitionsApplied int
	closeOnce          sync.Once
	closed             bool // guarded by lineage.hv.mu
}

// VersionDiff is the change between two held versions: Java's
// HollowVersionDiff.
type VersionDiff struct {
	FromVersion, ToVersion int64 // the held versions compared
	// Incremental is false when the holds read states of different
	// snapshots, whose ordinals are unrelated; Removed and Added are then
	// empty and DeltaCount is -1.
	Incremental bool
	// DeltaCount is the number of deltas the consumer applied between the
	// two versions.
	DeltaCount int
	// Removed holds, by type, the ordinals whose records the older version
	// has and the newer one does not; read them through the older hold.
	Removed map[string]read.OrdinalSet
	// Added holds, by type, the ordinals whose records the newer version
	// has and the older one does not; read them through the newer hold.
	Added map[string]read.OrdinalSet
}

// ChangedTypes returns the types with removed or added ordinals, sorted.
func (d VersionDiff) ChangedTypes() []string {
	set := make(map[string]struct{}, len(d.Removed)+len(d.Added))
	for t := range d.Removed {
		set[t] = struct{}{}
	}
	for t := range d.Added {
		set[t] = struct{}{}
	}
	return slices.Sorted(maps.Keys(set))
}

// setOrdinal adds ordinal to s.
func setOrdinal(s *read.OrdinalSet, ordinal int32) {
	w := int(ordinal >> 6)
	if w >= len(*s) {
		*s = append(*s, make([]uint64, w+1-len(*s))...)
	}
	(*s)[w] |= 1 << (uint(ordinal) & 63)
}

// clearOrdinal removes ordinal from s.
func clearOrdinal(s read.OrdinalSet, ordinal int32) {
	if w := int(ordinal >> 6); ordinal >= 0 && w < len(s) {
		s[w] &^= 1 << (uint(ordinal) & 63)
	}
}

// LongevityStats describes the consumer's version holds: Java's
// LongevityStats, without its JVM-specific copy and lookup figures.
type LongevityStats struct {
	// OpenHolds counts the holds not yet released.
	OpenHolds int
	// OldestHoldVersion is VersionNone without open holds.
	OldestHoldVersion int64
	// DeltasPastOldestHold counts the deltas applied since the oldest open
	// hold of the current snapshot.
	DeltasPastOldestHold int
	// RetainedDeltas counts the deltas whose added and removed ordinals are
	// kept for diffs.
	RetainedDeltas int
}

// heldVersions is the consumer's hold bookkeeping. Holds and deltas change
// under the refresh lock, and under mu, which Close and the accessors take
// too.
type heldVersions struct {
	c       *Consumer
	mu      sync.Mutex
	current *lineage // the lineage of the published state
	prev    *lineage // the lineage a snapshot plan in progress replaced
}

// lineage is the bookkeeping of one snapshot and the deltas applied to it.
type lineage struct {
	hv       *heldVersions
	id       uint64
	position int64          // deltas applied, which stops when replaced
	holds    []*VersionHold // open holds
	deltas   []deltaRecord  // every delta after the oldest open hold's position
}

// deltaRecord is what a delta changed, for diffs.
type deltaRecord struct {
	position int64 // the position the delta leads to
	removed  map[string][]int32
	added    map[string][]int32
}

func (hv *heldVersions) init(c *Consumer) { hv.c = c }

func (hv *heldVersions) hasOpenHolds() bool {
	hv.mu.Lock()
	defer hv.mu.Unlock()
	return hv.current != nil && len(hv.current.holds) > 0
}

func (hv *heldVersions) atLeadLimit() bool {
	hv.mu.Lock()
	defer hv.mu.Unlock()
	l := hv.current
	if l == nil || len(l.holds) == 0 {
		return false
	}
	return l.position-l.oldestPosition() >= int64(hv.c.heldConfig.MaxDeltasPastOldestHold)
}

// snapshotLoaded starts the bookkeeping of a new snapshot's state; holds of
// the replaced state keep theirs.
func (hv *heldVersions) snapshotLoaded(_, h *holder) {
	hv.mu.Lock()
	defer hv.mu.Unlock()
	hv.prev = hv.current
	hv.current = &lineage{hv: hv, id: h.lineage}
}

// snapshotReverted restores the bookkeeping after a snapshot plan failed.
func (hv *heldVersions) snapshotReverted(*holder) {
	hv.mu.Lock()
	defer hv.mu.Unlock()
	hv.current, hv.prev = hv.prev, nil
}

// deltaApplied records the delta from prev to next while a hold is open.
func (hv *heldVersions) deltaApplied(prev, next *holder) {
	hv.mu.Lock()
	defer hv.mu.Unlock()
	l := hv.current
	if l == nil || l.id != next.lineage {
		l = &lineage{hv: hv, id: next.lineage, position: prev.position}
		hv.current = l
	}
	l.position = next.position
	if len(l.holds) > 0 {
		l.deltas = append(l.deltas, recordDelta(next.position, prev.engine, next.engine))
	}
}

func (l *lineage) oldestPosition() int64 {
	oldest := l.position
	for _, h := range l.holds {
		oldest = min(oldest, h.state.position)
	}
	return oldest
}

// prune drops the delta records no open hold needs.
func (l *lineage) prune() {
	if len(l.holds) == 0 {
		l.deltas = nil
		return
	}
	oldest := l.oldestPosition()
	i := 0
	for i < len(l.deltas) && l.deltas[i].position <= oldest {
		i++
	}
	l.deltas = slices.Clone(l.deltas[i:])
}

// recordDelta lists, for every type the delta replaced, the ordinals it
// removed and added.
func recordDelta(position int64, before, after read.Engine) deltaRecord {
	rec := deltaRecord{position: position, removed: map[string][]int32{}, added: map[string][]int32{}}
	for i := range after.Types {
		t := &after.Types[i]
		old, ok := before.Type(t.Schema.Name)
		if ok && sameTypeState(&old, t) {
			continue
		}
		var was, now []uint64
		if ok {
			was = old.PopulatedOrdinals()
		}
		now = t.PopulatedOrdinals()
		for w := 0; w < max(len(was), len(now)); w++ {
			var a, b uint64
			if w < len(was) {
				a = was[w]
			}
			if w < len(now) {
				b = now[w]
			}
			for x := a &^ b; x != 0; x &= x - 1 {
				rec.removed[t.Schema.Name] = append(rec.removed[t.Schema.Name], int32(w<<6|bits.TrailingZeros64(x)))
			}
			for x := b &^ a; x != 0; x &= x - 1 {
				rec.added[t.Schema.Name] = append(rec.added[t.Schema.Name], int32(w<<6|bits.TrailingZeros64(x)))
			}
		}
	}
	return rec
}

func sameTypeState(a, b *read.TypeState) bool {
	return a.Object == b.Object && a.List == b.List && a.Set == b.Set && a.Map == b.Map
}

// HoldVersion holds version, which stays readable through the hold until it
// is closed. The current version, and any version an open hold of the
// current snapshot already holds, is held at once. Any other version is
// refreshed to first, under the normal update plan; if no transition lands
// on it, the error wraps ErrVersionNotReachable.
//
// Unlike Java, versions the consumer passed through since the oldest open
// hold are not kept unless held: keeping them would cost a copy of every
// type each delta changed, where Java keeps only the removed records.
func (c *Consumer) HoldVersion(ctx context.Context, version int64) (*VersionHold, error) {
	if version == VersionNone || version == VersionLatest {
		return nil, fmt.Errorf("consumer: hold version: %d is not a version", version)
	}
	if err := c.lock(ctx); err != nil {
		return nil, err
	}
	defer c.unlock()
	if h := c.holds.tryHold(version, 0); h != nil {
		return h, nil
	}
	before := c.state.Load()
	if err := c.updateTo(ctx, VersionInfo{Version: version}, true); err != nil {
		return nil, err
	}
	after := c.state.Load()
	applied := 0
	switch {
	case after == nil:
	case before != nil && after.lineage == before.lineage:
		applied = int(after.position - before.position)
	default:
		applied = 1 + int(after.position)
	}
	if h := c.holds.tryHold(version, applied); h != nil {
		return h, nil
	}
	return nil, fmt.Errorf("consumer: cannot hold version %d: %w: no transition lands on it, and the consumer is at %d", version, ErrVersionNotReachable, c.Version())
}

// tryHold holds version if it is the current one, or one an open hold of
// the current lineage holds.
func (hv *heldVersions) tryHold(version int64, transitionsApplied int) *VersionHold {
	cur := hv.c.state.Load()
	if cur == nil || cur.version == VersionNone {
		return nil
	}
	hv.mu.Lock()
	defer hv.mu.Unlock()
	l := hv.current
	if l == nil || l.id != cur.lineage {
		l = &lineage{hv: hv, id: cur.lineage, position: cur.position}
		hv.current = l
	}
	state := cur
	if cur.version != version {
		state = nil
		for _, h := range l.holds {
			if h.version == version && (state == nil || h.state.position > state.position) {
				state = h.state
			}
		}
		if state == nil {
			return nil
		}
	}
	hold := &VersionHold{version: version, state: state, lineage: l, transitionsApplied: transitionsApplied}
	l.holds = append(l.holds, hold)
	return hold
}

// LongevityStats describes the open version holds.
func (c *Consumer) LongevityStats() LongevityStats {
	hv := &c.holds
	hv.mu.Lock()
	defer hv.mu.Unlock()
	stats := LongevityStats{OldestHoldVersion: VersionNone}
	l := hv.current
	if l == nil {
		return stats
	}
	stats.OpenHolds = len(l.holds)
	stats.RetainedDeltas = len(l.deltas)
	if len(l.holds) > 0 {
		oldest := l.holds[0]
		for _, h := range l.holds[1:] {
			if h.state.position < oldest.state.position {
				oldest = h
			}
		}
		stats.OldestHoldVersion = oldest.version
		stats.DeltasPastOldestHold = int(l.position - oldest.state.position)
	}
	return stats
}

// Version returns the held version.
func (h *VersionHold) Version() int64 { return h.version }

// Engine returns the held version's state. It stays valid after Close.
func (h *VersionHold) Engine() read.Engine { return h.state.engine }

// HeaderTags returns a copy of the held version's header tags.
func (h *VersionHold) HeaderTags() map[string]string {
	return maps.Clone(h.state.engine.Header.HeaderTags)
}

// PopulatedOrdinals returns the ordinals of typeName populated in the held
// version, or false if it has no such type.
func (h *VersionHold) PopulatedOrdinals(typeName string) (read.OrdinalSet, bool) {
	t, ok := h.state.engine.Type(typeName)
	if !ok {
		return nil, false
	}
	return t.PopulatedOrdinals(), true
}

// TransitionsApplied returns the transitions HoldVersion applied to reach
// the version: 0 if it held it without a refresh.
func (h *VersionHold) TransitionsApplied() int { return h.transitionsApplied }

// DeltasBehindEngine returns the deltas the consumer applied past the held
// version, until a double snapshot replaced the state the hold descends
// from.
func (h *VersionHold) DeltasBehindEngine() int {
	h.lineage.hv.mu.Lock()
	defer h.lineage.hv.mu.Unlock()
	return int(h.lineage.position - h.state.position)
}

// Close releases the hold. Its engine stays readable; only the bookkeeping
// for diffs and the back-pressure on refreshes end. Closing twice has no
// further effect.
func (h *VersionHold) Close() error {
	h.closeOnce.Do(func() {
		l := h.lineage
		l.hv.mu.Lock()
		defer l.hv.mu.Unlock()
		h.closed = true
		l.holds = slices.DeleteFunc(slices.Clone(l.holds), func(x *VersionHold) bool { return x == h })
		l.prune()
	})
	return nil
}

// DiffFrom returns the changes from an older hold's version to this one,
// combined from the deltas the consumer applied between them. Diff before
// closing either hold.
func (h *VersionHold) DiffFrom(older *VersionHold) (VersionDiff, error) {
	if older == nil {
		return VersionDiff{}, errors.New("consumer: diff from a nil hold")
	}
	d := VersionDiff{FromVersion: older.version, ToVersion: h.version, DeltaCount: -1}
	if older.lineage != h.lineage {
		return d, nil
	}
	l := h.lineage
	l.hv.mu.Lock()
	defer l.hv.mu.Unlock()
	if h.closed || older.closed {
		return VersionDiff{}, errors.New("consumer: diff of a closed hold")
	}
	low, high := min(older.state.position, h.state.position), max(older.state.position, h.state.position)
	var between []deltaRecord
	for _, r := range l.deltas {
		if r.position > low && r.position <= high {
			between = append(between, r)
		}
	}
	if int64(len(between)) != high-low {
		return VersionDiff{}, fmt.Errorf("consumer: the deltas between versions %d and %d are no longer kept", older.version, h.version)
	}
	forward := older.state.position <= h.state.position
	if !forward {
		slices.Reverse(between)
	}
	// An ordinal is removed if its first change is a removal, which takes
	// the record the older version has there, and added if its last change
	// is an addition.
	d.Incremental, d.DeltaCount = true, int(high-low)
	d.Removed, d.Added = map[string]read.OrdinalSet{}, map[string]read.OrdinalSet{}
	changed := map[string]read.OrdinalSet{}
	for _, r := range between {
		removals, additions := r.removed, r.added
		if !forward {
			removals, additions = additions, removals
		}
		for t, ords := range removals {
			ch, add, rem := changed[t], d.Added[t], d.Removed[t]
			for _, o := range ords {
				if !ch.Contains(o) {
					setOrdinal(&rem, o)
				}
				setOrdinal(&ch, o)
				clearOrdinal(add, o)
			}
			changed[t], d.Added[t], d.Removed[t] = ch, add, rem
		}
		for t, ords := range additions {
			ch, add := changed[t], d.Added[t]
			for _, o := range ords {
				setOrdinal(&ch, o)
				setOrdinal(&add, o)
			}
			changed[t], d.Added[t] = ch, add
		}
	}
	for _, m := range []map[string]read.OrdinalSet{d.Removed, d.Added} {
		maps.DeleteFunc(m, func(_ string, s read.OrdinalSet) bool { return s.Len() == 0 })
	}
	return d, nil
}
