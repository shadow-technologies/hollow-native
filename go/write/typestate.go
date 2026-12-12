// SPDX-License-Identifier: Apache-2.0

package write

import (
	"fmt"
	"math/bits"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

// typeState holds one type's records (Java's HollowTypeWriteState): the
// ordinal map with every record of the current and previous cycle, and which
// ordinals each cycle populates.
type typeState struct {
	engine *Engine
	schema schema.Schema
	layout *objectLayout // object types only

	// numShards is 0 until chosen; pinned when set at registration. It is
	// the shard count of the state being produced: its snapshot and the
	// delta leading to it are written with it. revNumShards is the shard
	// count of the previous state, which the reverse delta is written with;
	// the two differ only in a cycle that reshards the type. Like Java's
	// revNumShards it keeps its value until the next cycle's write, so a
	// cycle after a reshard counts as changed even when no record changed.
	numShards      int32
	revNumShards   int32
	resetNumShards int32
	pinned         bool

	// freshRestore is set by a restore until the next cycle: the holes of
	// the restored state are handed out largest first, after a reset too,
	// as Java's are.
	freshRestore bool
	// restored is set by a restore under a schema with fields the read
	// state lacks, until the next cycle (see restoredObjects).
	restored *restoredObjects

	ords     *ordinalMap
	current  bitSet
	previous bitSet

	// plan holds what the blob writers need, computed once per cycle when
	// the first blob is written; revPlan is the plan of the reverse delta,
	// the same as plan unless the cycle reshards the type.
	plan    *writePlan
	revPlan *writePlan
}

func newTypeState(e *Engine, s schema.Schema, numShards int32) *typeState {
	ts := &typeState{
		engine:         e,
		schema:         s,
		numShards:      numShards,
		resetNumShards: numShards,
		pinned:         numShards != 0,
		ords:           newOrdinalMap(),
	}
	if s.Kind == schema.ObjectKind {
		ts.layout = newObjectLayout(s)
	}
	return ts
}

// addIn stores a serialized record in the current cycle and returns its
// ordinal, for an add that started in phase want of the engine (see
// Engine.phase): it is refused with ErrNotAcceptingRecords unless the engine
// is still in that phase and accepts records. It is safe for concurrent
// use; see ordinalMap.
func (ts *typeState) addIn(rec []byte, want uint64) (int32, error) {
	if want&phaseWriting != 0 {
		return -1, ErrNotAcceptingRecords
	}
	var ordinal int32
	var err error
	if r := ts.restored; r != nil {
		ordinal, err = r.assign(ts, rec, want)
	} else {
		ordinal, _, err = ts.ords.getOrAssignGuarded(rec, &ts.current, &ts.engine.phase, want)
	}
	switch err {
	case nil:
		return ordinal, nil
	case errPhaseChanged:
		return -1, ts.engine.refuse(want)
	default:
		return -1, fmt.Errorf("type %s: %w", ts.schema.Name, err)
	}
}

// lockPopulation holds the population steady against growth, so that its
// atomic methods can be used alongside concurrent adds; unlock with the
// returned function.
func (ts *typeState) lockPopulation() func() {
	s := &ts.ords.s0
	s.mu.Lock()
	return s.mu.Unlock
}

// maxOrdinal is the largest ordinal Hollow supports (29 bits).
const maxOrdinal = 1<<29 - 1

func (ts *typeState) prepareForNextCycle() {
	ts.ords.compact(&ts.current)
	ts.previous, ts.current = ts.current, ts.previous
	ts.current.clearAll()
	ts.current.grow(int32(len(ts.ords.locs))) // adds mark it without growing it
	ts.resetNumShards = ts.numShards
	ts.freshRestore, ts.restored = false, nil
	ts.plan, ts.revPlan = nil, nil
}

func (ts *typeState) resetToLastPrepareForNextCycle() {
	ts.numShards = ts.resetNumShards
	ts.current.clearAll()
	ts.ords.compact(&ts.previous)
	if ts.restored != nil {
		ts.restored.reset(ts)
	}
	if ts.freshRestore {
		ts.ords.freeLargestFirst()
	}
	ts.plan, ts.revPlan = nil, nil
}

// hasChangedSinceLastCycle reports whether the type must be part of the
// cycle's deltas: its records changed, or its shard count did
// (HollowTypeWriteState.hasChangedSinceLastCycle). A delta has to carry a
// reshard even when no record changed, so that a consumer following the
// chain ends up with the shard count of the snapshot.
func (ts *typeState) hasChangedSinceLastCycle() bool {
	if !ts.current.equal(&ts.previous) {
		return true
	}
	return ts.revNumShards != 0 && ts.numShards != ts.revNumShards
}

// recordSource is a set of records to compute write statistics over: the
// populated ordinals of an ordinal map.
type recordSource struct {
	ords      *ordinalMap
	populated *bitSet
}

// writePlan is what writing a type's blobs needs, computed once per cycle
// over the records of both the previous and the current state (so that the
// field widths fit the target state of a delta and of a reverse delta).
type writePlan struct {
	maxOrdinal int32
	numShards  int32
	object     *objectPlan
	list       *listPlan
	set        *setPlan
	mapPlan    *mapPlan
}

// shardMaxOrdinal returns the highest shard-local ordinal of a shard (-1 if
// the shard holds no ordinal), Java's calcMaxShardOrdinal.
func (p *writePlan) shardMaxOrdinal(shard int32) int32 {
	n := p.maxOrdinal + 1
	perShard := n / p.numShards
	if shard < n&(p.numShards-1) {
		return perShard
	}
	return perShard - 1
}

// prepare computes the write plan for the current cycle and, when the
// engine allows it, reshards the type (HollowTypeWriteState.prepareForWrite
// and gatherShardingStats).
func (ts *typeState) prepare() error {
	if ts.plan != nil {
		return nil
	}
	both := ts.current.clone()
	both.or(&ts.previous)
	src := recordSource{ts.ords, &both}
	plan, projected, err := ts.gatherStatistics(src, ts.ords.maxOrdinal())
	if err != nil {
		return err
	}
	if ts.numShards == 0 {
		ts.numShards = ts.engine.shardsFor(projected)
		ts.revNumShards = ts.numShards
	} else {
		ts.revNumShards = ts.numShards
		if ts.engine.allowTypeResharding.Load() {
			if want := ts.engine.shardsFor(projected); want != ts.numShards {
				// A cycle at most doubles or halves the shard count.
				if want > ts.numShards {
					ts.numShards *= 2
				} else {
					ts.numShards /= 2
				}
				ts.engine.appendHeaderTag(HeaderTagTypeReshardingInvoked,
					fmt.Sprintf("%s:(%d,%d)", ts.schema.Name, ts.revNumShards, ts.numShards))
			}
		}
	}
	ts.plan = plan.withShards(src, ts.numShards)
	ts.revPlan = ts.plan
	if ts.revNumShards != ts.numShards {
		ts.revPlan = plan.withShards(src, ts.revNumShards)
	}
	return nil
}

// shardsFor returns the smallest power of two number of shards that keeps
// a type of the projected size under the target shard size.
func (e *Engine) shardsFor(projected int64) int32 {
	target := e.targetMaxTypeShardSize
	shards := int32(1)
	for target*int64(shards) < projected {
		shards *= 2
	}
	return shards
}

// gatherStatistics returns the shard-independent part of a write plan over
// the given records, and the projected size of the type.
func (ts *typeState) gatherStatistics(src recordSource, maxOrdinal int32) (*writePlan, int64, error) {
	plan := &writePlan{maxOrdinal: maxOrdinal}
	var projected int64
	switch ts.schema.Kind {
	case schema.ObjectKind:
		plan.object, projected = ts.layout.computePlan(src, maxOrdinal)
	case schema.ListKind:
		plan.list, projected = computeListPlan(src, maxOrdinal)
	case schema.SetKind:
		plan.set, projected = computeSetPlan(src, maxOrdinal)
	case schema.MapKind:
		plan.mapPlan, projected = computeMapPlan(src, maxOrdinal)
	default:
		return nil, 0, fmt.Errorf("type %s: unsupported kind %v", ts.schema.Name, ts.schema.Kind)
	}
	return plan, projected, nil
}

// withShards returns a copy of the plan for a shard count, with the
// per-shard totals collection types size their pointers by.
func (p *writePlan) withShards(src recordSource, numShards int32) *writePlan {
	plan := *p
	plan.numShards = numShards
	switch {
	case p.list != nil:
		l := *p.list
		l.shardTotals = shardTotals(src, numShards, listSize)
		l.bitsPerPointer = 1
		if m := maxOf(l.shardTotals); m > 0 {
			l.bitsPerPointer = bitsFor(uint64(m))
		}
		plan.list = &l
	case p.set != nil:
		st := *p.set
		st.shardTotals = shardTotals(src, numShards, setBuckets)
		st.bitsPerPointer = bitsFor(uint64(maxOf(st.shardTotals)))
		plan.set = &st
	case p.mapPlan != nil:
		m := *p.mapPlan
		m.shardTotals = shardTotals(src, numShards, setBuckets)
		m.bitsPerPointer = bitsFor(uint64(maxOf(m.shardTotals)))
		plan.mapPlan = &m
	}
	return &plan
}

// forEachRecord calls fn for every record of src, in ordinal order.
func forEachRecord(src recordSource, fn func(ordinal int32, rec []byte)) {
	for wi, w := range src.populated.words {
		for w != 0 {
			ordinal := int32(wi*64 + bits.TrailingZeros64(w))
			w &= w - 1
			if rec := src.ords.record(ordinal); rec != nil {
				fn(ordinal, rec)
			}
		}
	}
}

// shardTotals sums size(record) per shard over the records of src.
func shardTotals(src recordSource, numShards int32, size func([]byte) int64) []int64 {
	totals := make([]int64, numShards)
	mask := numShards - 1
	forEachRecord(src, func(ordinal int32, rec []byte) {
		totals[ordinal&mask] += size(rec)
	})
	return totals
}

func maxOf(values []int64) int64 {
	var m int64
	for _, v := range values {
		m = max(m, v)
	}
	return m
}
