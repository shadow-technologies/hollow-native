// SPDX-License-Identifier: Apache-2.0

package read

import (
	"io"

	"github.com/shadow-technologies/hollow-native/go/blob"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// Engine is a consumer-side Hollow state: the blob header of the latest
// snapshot or delta applied and one [TypeState] per type. Create one with
// [ReadSnapshot]; the zero Engine holds no types.
//
// Type states are immutable. [Engine.ApplyDelta] replaces the states of the
// types a delta changes rather than modifying them, so a copy of an Engine
// (or a TypeState taken from one) keeps observing the state it was taken
// from. An Engine must not be used concurrently with ApplyDelta on the same
// value; copies of it may. The exported fields are for reading: changing
// them, or the states they point to, breaks these guarantees for every copy.
type Engine struct {
	Header blob.Header // header of the last blob read or applied
	Types  []TypeState // the types, in the order of the snapshot

	filtered bool // the snapshot was read with a filter that left something out
}

// Filtered reports whether the engine was read with a filter that left out
// a type or a field of the snapshot ([ReadSnapshotWithFilter]). Such an
// engine holds only part of the published state, and stays that way through
// the deltas applied to it: it can be read, but a producer cannot continue
// the delta chain from it.
func (e Engine) Filtered() bool { return e.filtered }

// TypeState is the state of one type. Exactly one of Object, List, Set and
// Map is set, according to the kind of Schema.
type TypeState struct {
	Schema    schema.Schema // the type's schema, without filtered fields
	NumShards int32         // the number of shards the type is split into
	Object    *ObjectState  // the records of an object type, or nil
	List      *ListState    // the records of a list type, or nil
	Set       *SetState     // the records of a set type, or nil
	Map       *MapState     // the records of a map type, or nil
}

// PopulatedOrdinals returns the ordinals that hold a record, whatever the
// type's kind (Java's HollowTypeReadState.getPopulatedOrdinals). The set is
// the Populated words of the kind's state and must not be modified.
func (t TypeState) PopulatedOrdinals() OrdinalSet {
	switch {
	case t.Object != nil:
		return t.Object.Populated
	case t.List != nil:
		return t.List.Populated
	case t.Set != nil:
		return t.Set.Populated
	case t.Map != nil:
		return t.Map.Populated
	}
	return nil
}

// ReadSnapshot reads a snapshot blob into a new engine.
func ReadSnapshot(r io.Reader) (Engine, error) {
	return readSnapshot(r, Filter{})
}

// ReadSnapshotWithFilter reads a snapshot blob, keeping only the types and
// fields filter includes. Deltas applied later stay filtered.
func ReadSnapshotWithFilter(r io.Reader, filter Filter) (Engine, error) {
	return readSnapshot(r, filter)
}

// Type returns the state of the named type.
func (e Engine) Type(name string) (TypeState, bool) {
	if i := e.typeIndex(name); i >= 0 {
		return e.Types[i], true
	}
	return TypeState{}, false
}

func (e *Engine) typeIndex(name string) int {
	for i := range e.Types {
		if e.Types[i].Schema.Name == name {
			return i
		}
	}
	return -1
}

// bindHashKeys binds the hash key of every set and map type to the object
// states of e, as Java's type states build their key derivers. fresh reports
// whether the state of type i was created for e and may be updated in place;
// the state of a type e shares with another engine is replaced by a copy
// when its key binds differently here.
func (e *Engine) bindHashKeys(fresh func(i int) bool) {
	var byName map[string]*TypeState
	types := func(name string) *TypeState {
		if byName == nil {
			byName = make(map[string]*TypeState, len(e.Types))
			for i := range e.Types {
				byName[e.Types[i].Schema.Name] = &e.Types[i]
			}
		}
		return byName[name]
	}
	for i := range e.Types {
		t := &e.Types[i]
		switch {
		case t.Set != nil && len(t.Set.Schema.HashKey) > 0:
			k := bindHashKey(types, t.Set.Schema.Element, t.Set.Schema.HashKey)
			if k.sameBinding(t.Set.hashKey) {
				continue
			}
			if !fresh(i) {
				c := *t.Set
				t.Set = &c
			}
			t.Set.hashKey = k
		case t.Map != nil && len(t.Map.Schema.HashKey) > 0:
			k := bindHashKey(types, t.Map.Schema.Key, t.Map.Schema.HashKey)
			if k.sameBinding(t.Map.hashKey) {
				continue
			}
			if !fresh(i) {
				c := *t.Map
				t.Map = &c
			}
			t.Map.hashKey = k
		}
	}
}
