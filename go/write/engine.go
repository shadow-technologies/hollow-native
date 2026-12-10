// SPDX-License-Identifier: Apache-2.0

package write

import (
	"errors"
	"fmt"
	"maps"
	"math"
	"math/rand/v2"
	"slices"
	"sync"
	"sync/atomic"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

// ErrNotAcceptingRecords is returned when records are added to an engine
// that has written a blob in the current cycle. Call PrepareForNextCycle to
// start the next cycle first.
var ErrNotAcceptingRecords = errors.New("hollow write engine has written this cycle's state; call PrepareForNextCycle before adding records")

// ErrAddDuringWrite is returned by a write of a blob when an add of the
// same cycle overlapped a write: the add started before the cycle's first
// blob began and was refused with [ErrNotAcceptingRecords]. The blob is
// consistent but lacks that record, so a cycle that gets this error should
// not be published. It reports a misuse (see the Engine's Concurrency
// section); it is best-effort, as an add can be refused after the last write
// of the cycle has finished.
var ErrAddDuringWrite = errors.New("hollow write engine: records were being added while a blob was written; wait for every add to return before writing")

// Engine is a Hollow write state engine (Java's HollowWriteStateEngine). It
// holds the records of the state being produced and of the state produced in
// the previous cycle, and writes snapshots, deltas and reverse deltas
// between them. The zero Engine is not usable; create one with [New], or
// with [RestoreFromRead] to continue the delta chain of a published state.
//
// A cycle adds every record of the new state (records not added again are
// removed), writes the blobs, and then calls [Engine.PrepareForNextCycle].
// Identical records are stored once and share an ordinal, and a record keeps
// its ordinal for as long as it is added in every cycle; ordinals of removed
// records are reused only in a later cycle. Deltas are therefore independent
// of the order in which records are added.
//
// # Concurrency
//
// Populating a cycle is safe for concurrent use by any number of goroutines,
// as Java's HollowWriteStateEngine.add is: [Engine.Add], [Engine.AddObject],
// [Engine.AddList], [Engine.AddSet], [Engine.AddMap], [Engine.AddString],
// [Engine.AddFlatRecord], [AddStruct], [FlatRecordFromStruct], registering
// types ([Engine.AddType], which [AddStruct] does on first use),
// [Engine.Lookup], [Engine.ObjectRecordAt], [Engine.IsPopulated],
// [Engine.PopulatedCount], [Engine.AddOrdinalFromPreviousCycle],
// [Engine.AddAllObjectsFromPreviousCycle], [Engine.RemoveOrdinalFromThisCycle],
// the header tag methods, and reading the configuration. Goroutines adding to
// the same type proceed in parallel. Identical records added concurrently get
// one ordinal. From one goroutine, ordinals are assigned exactly as they would
// be without concurrency; from several, in an order that depends on the
// interleaving, which changes ordinals but never the data a state holds.
//
// Everything else is a cycle-level operation and exclusive: it must not
// overlap with any other call on the engine, adds included. That covers
// writing blobs ([Engine.WriteSnapshot], [Engine.WriteDelta],
// [Engine.WriteReverseDelta], [Engine.WriteHeader]),
// [Engine.PrepareForNextCycle], [Engine.ResetToLastPrepareForNextCycle],
// [Engine.HasChangedSinceLastCycle], [Engine.RestoreFrom],
// [Engine.ApplyMutations], compaction ([Compactor]), and changing the
// configuration (shard sizes, resharding).
// Wait for every adding goroutine to finish (for example with a
// [sync.WaitGroup]) before starting one.
//
// Writing a blob, [Engine.PrepareForNextCycle] and
// [Engine.ResetToLastPrepareForNextCycle] detect adds that overlap them
// instead of racing with them. They stop accepting records, then wait for
// any add that is storing a record to finish; an add that has not stored
// its record by then is refused with [ErrNotAcceptingRecords] and changes
// nothing. So every add that returned without an error is in the blob, and
// no add lands, in part or whole, in the next cycle: [AddStruct] and
// [Engine.AddFlatRecord] add every record they reference in the cycle they
// started in, or fail (a refused one may have added some of the records it
// references to that cycle, as an add that fails for another reason may).
// An add refused because it overlapped a write also makes the cycle's
// writes return [ErrAddDuringWrite], so that a producer does not publish a
// state missing records whose adds were still running; this is best-effort,
// as such an add can be refused after the cycle's last write has finished.
// Correct use pays nothing for this: an add reads the cycle's phase once
// and checks it again under the ordinal map lock it takes anyway. It is a
// safety net, not a way to synchronize, and the other exclusive operations
// do not check for overlapping adds.
type Engine struct {
	mu    sync.RWMutex // guards registration: types and order
	types map[string]*typeState
	order []*typeState
	// lookup is a copy of types, replaced on registration, that adds read
	// without locking.
	lookup atomic.Pointer[map[string]*typeState]

	tagsMu             sync.Mutex // guards headerTags against concurrent setters
	headerTags         map[string]string
	previousHeaderTags map[string]string
	previousTag        int64
	nextTag            int64

	// phase is the cycle's phase: bit 0 is set once a blob of the current
	// cycle has been written (or the write statistics computed), and adds
	// are refused until the next cycle; the higher bits count the cycles
	// that ended (PrepareForNextCycle, ResetToLastPrepareForNextCycle). An
	// add reads it before it starts and checks it again under the lock of
	// the ordinal map stripe it stores in, so an add overlapping a write or
	// the end of a cycle is refused instead of racing with it; see
	// quiesce.
	phase atomic.Uint64
	// overlapped is set when an add that started before the cycle's first
	// write is refused because of it (refuse); writes then return
	// ErrAddDuringWrite. The next cycle clears it.
	overlapped atomic.Bool

	targetMaxTypeShardSize int64
	allowTypeResharding    atomic.Bool

	// structTypes remembers the struct mappings whose types are registered.
	structTypes sync.Map // *rootMapping -> bool
}

// HeaderTagTypeReshardingInvoked is the header tag of a state in which
// types were resharded. Its value lists each such type with its shard count
// before and after, in the forward direction, separated by spaces:
// "Movie:(2,4) Actor:(8,4)" (HollowStateEngine.HEADER_TAG_TYPE_RESHARDING_INVOKED).
const HeaderTagTypeReshardingInvoked = "hollow.type.resharding.invoked"

// New returns an empty engine, ready to have types registered and records
// added.
func New() *Engine {
	e := &Engine{
		types:                  map[string]*typeState{},
		headerTags:             map[string]string{},
		previousHeaderTags:     map[string]string{},
		previousTag:            -1,
		targetMaxTypeShardSize: math.MaxInt64,
	}
	e.nextTag = e.mintTag()
	return e
}

// SetTargetMaxTypeShardSize sets the size, in bytes, a type's shards should
// stay under. Types without a fixed shard count get the smallest power of two
// shards that keeps each under the target, chosen when the type is first
// written (HollowWriteStateEngine.setTargetMaxTypeShardSize); by default
// every such type has one shard. It has no effect on types whose shard count
// is already fixed, and none when bytes is not positive.
func (e *Engine) SetTargetMaxTypeShardSize(bytes int64) {
	if bytes > 0 {
		e.targetMaxTypeShardSize = bytes
	}
}

// SetTypeResharding allows or forbids resharding (experimental, as in
// Java). When allowed, each cycle that writes a blob recomputes the shard
// count every type would get from the target shard size; where it differs
// from the type's current count, the count doubles or halves (at most one
// step per cycle), the snapshot and delta of the cycle are written with the
// new count, the reverse delta with the old one, and the cycle's header
// tags record the change under HeaderTagTypeReshardingInvoked. This applies
// to types with a fixed shard count (AddTypeWithShards) as well, as it does
// in Java. Consumers must support resharded deltas; the producer requires
// its integrity check to be enabled with resharding.
func (e *Engine) SetTypeResharding(allow bool) {
	e.allowTypeResharding.Store(allow)
}

// TypeResharding reports whether resharding is allowed; see
// SetTypeResharding.
func (e *Engine) TypeResharding() bool {
	return e.allowTypeResharding.Load()
}

// TargetMaxTypeShardSize returns the target shard size; see
// SetTargetMaxTypeShardSize.
func (e *Engine) TargetMaxTypeShardSize() int64 {
	return e.targetMaxTypeShardSize
}

// ShardsPinned reports whether a type's shard count was fixed when it was
// registered (AddTypeWithShards), rather than chosen by the engine.
func (e *Engine) ShardsPinned(typeName string) bool {
	e.mu.RLock()
	defer e.mu.RUnlock()
	ts, ok := e.types[typeName]
	return ok && ts.pinned
}

// AddType registers a type whose shard count is chosen by the engine (see
// [Engine.SetTargetMaxTypeShardSize]). Registering a type again with an identical
// schema is a no-op. It returns an error if the schema is not valid or if a
// type of the same name is registered with a different schema. Types may be
// registered in any order, before or after the types they refer to.
func (e *Engine) AddType(s schema.Schema) error {
	return e.addType(s, 0)
}

// AddTypeWithShards registers a type with a fixed number of shards, which
// must be a positive power of two. Registering a type again with an
// identical schema and shard count is a no-op. It returns an error in the
// cases [Engine.AddType] does, for a shard count that is not a power of two,
// and for a type already registered with a different shard count.
func (e *Engine) AddTypeWithShards(s schema.Schema, numShards int32) error {
	if numShards <= 0 || numShards&(numShards-1) != 0 {
		return fmt.Errorf("type %s: number of shards must be a positive power of two, got %d", s.Name, numShards)
	}
	return e.addType(s, numShards)
}

func (e *Engine) addType(s schema.Schema, numShards int32) error {
	if err := s.Validate(); err != nil {
		return err
	}
	e.mu.Lock()
	defer e.mu.Unlock()
	if existing, ok := e.types[s.Name]; ok {
		if !schemasEqual(existing.schema, s) {
			return fmt.Errorf("type %s is already registered with a different schema", s.Name)
		}
		if numShards != 0 && existing.pinned && existing.numShards != numShards {
			return fmt.Errorf("type %s already has %d shards, cannot change to %d", s.Name, existing.numShards, numShards)
		}
		if numShards != 0 && !existing.pinned {
			if existing.numShards != 0 && existing.numShards != numShards {
				return fmt.Errorf("type %s already has %d shards, cannot change to %d", s.Name, existing.numShards, numShards)
			}
			existing.numShards, existing.resetNumShards, existing.pinned = numShards, numShards, true
		}
		return nil
	}
	ts := newTypeState(e, s, numShards)
	e.types[s.Name] = ts
	e.order = append(e.order, ts)
	lookup := maps.Clone(e.types)
	e.lookup.Store(&lookup)
	return nil
}

// Schemas returns the registered schemas in registration order.
func (e *Engine) Schemas() []schema.Schema {
	e.mu.RLock()
	defer e.mu.RUnlock()
	out := make([]schema.Schema, len(e.order))
	for i, ts := range e.order {
		out[i] = ts.schema
	}
	return out
}

// Schema returns the schema registered for a type.
func (e *Engine) Schema(typeName string) (schema.Schema, bool) {
	e.mu.RLock()
	defer e.mu.RUnlock()
	ts, ok := e.types[typeName]
	if !ok {
		return schema.Schema{}, false
	}
	return ts.schema, true
}

// NumShards returns a type's shard count, or 0 when it has not been chosen
// yet (it is chosen when the type is first written).
func (e *Engine) NumShards(typeName string) int32 {
	e.mu.RLock()
	defer e.mu.RUnlock()
	if ts, ok := e.types[typeName]; ok {
		return ts.numShards
	}
	return 0
}

// SetHeaderTag sets a header tag of the state being produced. Header tags
// are written into every blob of the state (in the blob header) and are
// available to consumers once they reach it.
func (e *Engine) SetHeaderTag(name, value string) {
	e.tagsMu.Lock()
	defer e.tagsMu.Unlock()
	e.headerTags[name] = value
}

// SetHeaderTags sets several header tags.
func (e *Engine) SetHeaderTags(tags map[string]string) {
	e.tagsMu.Lock()
	defer e.tagsMu.Unlock()
	maps.Copy(e.headerTags, tags)
}

// DeleteHeaderTag removes a header tag.
func (e *Engine) DeleteHeaderTag(name string) {
	e.tagsMu.Lock()
	defer e.tagsMu.Unlock()
	delete(e.headerTags, name)
}

// appendHeaderTag appends a value to a header tag, separated by a space
// (HollowWriteStateEngine.appendHeaderTag).
func (e *Engine) appendHeaderTag(name, value string) {
	e.tagsMu.Lock()
	defer e.tagsMu.Unlock()
	if existing, ok := e.headerTags[name]; ok {
		value = existing + " " + value
	}
	e.headerTags[name] = value
}

// HeaderTag returns the value of a header tag of the state being produced.
func (e *Engine) HeaderTag(name string) (string, bool) {
	e.tagsMu.Lock()
	defer e.tagsMu.Unlock()
	v, ok := e.headerTags[name]
	return v, ok
}

// HeaderTags returns a copy of the header tags of the state being produced.
func (e *Engine) HeaderTags() map[string]string {
	e.tagsMu.Lock()
	defer e.tagsMu.Unlock()
	return maps.Clone(e.headerTags)
}

// PreviousHeaderTags returns a copy of the header tags of the previous state,
// which reverse deltas carry.
func (e *Engine) PreviousHeaderTags() map[string]string {
	return maps.Clone(e.previousHeaderTags)
}

// RandomizedTags returns the randomized tag of the previous state (-1 if
// there is none) and of the state being produced. A delta leads from the
// first to the second; a reverse delta the other way.
func (e *Engine) RandomizedTags() (previous, next int64) {
	return e.previousTag, e.nextTag
}

// PrepareForNextCycle ends a cycle whose blobs have been written: the
// current state becomes the previous state, records that were not added in
// it are dropped and their ordinals freed, and the engine accepts the next
// cycle's records. It is a no-op when nothing has been written since the
// last call (HollowWriteStateEngine.prepareForNextCycle).
func (e *Engine) PrepareForNextCycle() {
	if !e.isWriting() {
		return
	}
	e.quiesce()
	e.previousTag = e.nextTag
	e.nextTag = e.mintTag()
	e.previousHeaderTags = maps.Clone(e.headerTags)
	e.forEachType(func(ts *typeState) { ts.prepareForNextCycle() })
	e.endCycle()
}

// ResetToLastPrepareForNextCycle discards everything added since the last
// PrepareForNextCycle, returning to the previous state, for example after a
// failed or unchanged producer cycle.
func (e *Engine) ResetToLastPrepareForNextCycle() {
	e.stopAdds()
	e.forEachType(func(ts *typeState) { ts.resetToLastPrepareForNextCycle() })
	e.nextTag = e.mintTag()
	e.endCycle()
}

// phaseWriting is the bit of Engine.phase set while adds are refused.
const phaseWriting = 1

// isWriting reports whether the engine refuses adds: a blob of the current
// cycle has been written.
func (e *Engine) isWriting() bool { return e.phase.Load()&phaseWriting != 0 }

// stopAdds makes the engine refuse adds, and waits for those already
// storing a record to finish (quiesce). It starts every exclusive operation
// that changes the records: a write, the end of a cycle.
func (e *Engine) stopAdds() {
	if p := e.phase.Load(); p&phaseWriting == 0 {
		e.phase.Store(p | phaseWriting)
	}
	e.quiesce()
}

// endCycle starts the next cycle: adds are accepted again, and adds that
// started in the cycle that ended are refused.
func (e *Engine) endCycle() {
	e.overlapped.Store(false)
	e.phase.Store(e.phase.Load()&^phaseWriting + 2)
}

// refuse returns ErrNotAcceptingRecords for an add that started in phase
// want and found the engine in another phase. When the add's cycle is
// being written, the add overlapped the write, and the writes of the cycle
// report it (ErrAddDuringWrite). Only a misuse reaches this.
func (e *Engine) refuse(want uint64) error {
	if e.phase.Load() == want|phaseWriting {
		e.overlapped.Store(true)
	}
	return ErrNotAcceptingRecords
}

// finishWrite returns err, or ErrAddDuringWrite when an add overlapped a
// write of this cycle.
func (e *Engine) finishWrite(err error) error {
	if err == nil && e.overlapped.Load() {
		return ErrAddDuringWrite
	}
	return err
}

// quiesce waits until no add is storing a record. Adds check the phase
// under an ordinal map stripe's lock before they change anything, so once
// the phase refuses adds, taking every stripe's lock of every type once
// waits for the adds that checked it before; every later one is refused.
// This is what makes a write or PrepareForNextCycle that overlaps adds (a
// misuse; see the Engine's Concurrency section) fail those adds with
// ErrNotAcceptingRecords instead of corrupting the state, at no cost to
// adds that do not overlap one.
func (e *Engine) quiesce() {
	e.forEachType(func(ts *typeState) {
		ts.ords.lockAll()
		ts.ords.unlockAll()
	})
}

// HasChangedSinceLastCycle reports whether the state being produced holds
// different records than the previous state.
func (e *Engine) HasChangedSinceLastCycle() bool {
	e.mu.RLock()
	defer e.mu.RUnlock()
	for _, ts := range e.order {
		if ts.hasChangedSinceLastCycle() {
			return true
		}
	}
	return false
}

// AddAllObjectsFromPreviousCycle adds every record of the previous state to
// the state being produced, keeping its ordinal.
func (e *Engine) AddAllObjectsFromPreviousCycle() error {
	phase := e.phase.Load()
	if phase&phaseWriting != 0 {
		return ErrNotAcceptingRecords
	}
	var err error
	e.forEachType(func(ts *typeState) {
		ts.ords.lockAll()
		if e.phase.Load() != phase {
			err = e.refuse(phase)
		} else {
			ts.current.or(&ts.previous)
		}
		ts.ords.unlockAll()
	})
	return err
}

// AddOrdinalFromPreviousCycle adds the record a type held at ordinal in the
// previous state to the state being produced.
func (e *Engine) AddOrdinalFromPreviousCycle(typeName string, ordinal int32) error {
	phase := e.phase.Load()
	ts, err := e.acceptingType(typeName)
	if err != nil {
		return err
	}
	unlock := ts.lockPopulation()
	if e.phase.Load() != phase {
		unlock()
		return e.refuse(phase)
	}
	if !ts.previous.get(ordinal) {
		unlock()
		return fmt.Errorf("type %s: ordinal %d was not populated in the previous cycle", typeName, ordinal)
	}
	marked := ts.current.atomicSet(ordinal)
	unlock()
	if !marked {
		ts.ords.lockAll()
		defer ts.ords.unlockAll()
		if e.phase.Load() != phase {
			return e.refuse(phase)
		}
		ts.current.grow(ordinal + 1)
		ts.current.set(ordinal)
	}
	return nil
}

// RemoveOrdinalFromThisCycle removes a record from the state being produced.
// Removing an ordinal that holds no record does nothing. It returns an error
// if the type is not registered, or [ErrNotAcceptingRecords] after the
// cycle's first blob was written.
func (e *Engine) RemoveOrdinalFromThisCycle(typeName string, ordinal int32) error {
	phase := e.phase.Load()
	ts, err := e.acceptingType(typeName)
	if err != nil {
		return err
	}
	unlock := ts.lockPopulation()
	defer unlock()
	if e.phase.Load() != phase {
		return e.refuse(phase)
	}
	ts.current.atomicClear(ordinal)
	return nil
}

// IsPopulated reports whether a type's ordinal holds a record of the state
// being produced.
func (e *Engine) IsPopulated(typeName string, ordinal int32) bool {
	ts := e.typeState(typeName)
	if ts == nil {
		return false
	}
	defer ts.lockPopulation()()
	return ts.current.atomicGet(ordinal)
}

// PopulatedCount returns the number of records a type holds in the state
// being produced.
func (e *Engine) PopulatedCount(typeName string) int {
	ts := e.typeState(typeName)
	if ts == nil {
		return 0
	}
	defer ts.lockPopulation()()
	return ts.current.atomicCardinality()
}

func (e *Engine) typeState(name string) *typeState {
	if lookup := e.lookup.Load(); lookup != nil {
		return (*lookup)[name]
	}
	return nil
}

// acceptingType returns a registered type while the engine accepts records.
func (e *Engine) acceptingType(name string) (*typeState, error) {
	if e.isWriting() {
		return nil, ErrNotAcceptingRecords
	}
	ts := e.typeState(name)
	if ts == nil {
		return nil, fmt.Errorf("type %s is not registered", name)
	}
	return ts, nil
}

func (e *Engine) forEachType(fn func(*typeState)) {
	e.mu.RLock()
	defer e.mu.RUnlock()
	for _, ts := range e.order {
		fn(ts)
	}
}

// mintTag returns a new randomized state tag whose high 32 bits are neither
// all zeros, all ones, nor equal to the previous state's
// (HollowWriteStateEngine.mintNewRandomizedStateTag).
func (e *Engine) mintTag() int64 {
	const mask = int64(-1) << 32
	for {
		tag := int64(rand.Uint64())
		hi := tag & mask
		if hi != 0 && hi != mask && hi != e.previousTag&mask {
			return tag
		}
	}
}

func schemasEqual(a, b schema.Schema) bool {
	return a.Kind == b.Kind && a.Name == b.Name &&
		slices.Equal(a.Fields, b.Fields) && slices.Equal(a.PrimaryKey, b.PrimaryKey) &&
		a.Element == b.Element && a.Key == b.Key && a.Value == b.Value &&
		slices.Equal(a.HashKey, b.HashKey)
}
