// SPDX-License-Identifier: Apache-2.0

package write

import (
	"cmp"
	"math/bits"
	"slices"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

// ordinalSets holds a set of ordinals per type, for the traversals below
// (the Go counterpart of the Map<String, BitSet> Java's
// TransitiveSetTraverser works on).
type ordinalSets map[*typeState]*bitSet

// get returns the set of a type, creating it if needed.
func (m ordinalSets) get(ts *typeState) *bitSet {
	s := m[ts]
	if s == nil {
		s = &bitSet{}
		m[ts] = s
	}
	return s
}

// referencedTypes returns the names of the types a type's records point at,
// one per reference slot: each reference field of an object, the element of
// a list or set, the key and the value of a map.
func (ts *typeState) referencedTypes() []string {
	s := ts.schema
	switch s.Kind {
	case schema.ObjectKind:
		var out []string
		for _, f := range s.Fields {
			if f.Type == schema.Reference {
				out = append(out, f.ReferencedType)
			}
		}
		return out
	case schema.ListKind, schema.SetKind:
		return []string{s.Element}
	case schema.MapKind:
		return []string{s.Key, s.Value}
	}
	return nil
}

// referenceTargets resolves referencedTypes to type states (nil for a type
// the engine does not have).
func (e *Engine) referenceTargets(ts *typeState) []*typeState {
	names := ts.referencedTypes()
	out := make([]*typeState, len(names))
	for i, name := range names {
		out[i] = e.typeState(name)
	}
	return out
}

// forEachReference calls fn for every non-null reference of a serialized
// record, with the reference slot (see referencedTypes) and the ordinal.
func (ts *typeState) forEachReference(rec []byte, fn func(slot int, ordinal int32)) {
	switch ts.schema.Kind {
	case schema.ObjectKind:
		pos, slot := 0, 0
		for _, t := range ts.layout.types {
			if t == schema.Reference {
				if rec[pos] != nullByte {
					ordinal, _ := readVarInt(rec, pos)
					fn(slot, ordinal)
				}
				slot++
			}
			pos = skipField(rec, pos, t)
		}
	case schema.ListKind:
		listElements(rec, func(el int32) { fn(0, el) })
	case schema.SetKind:
		setElements(rec, func(el int32) { fn(0, el) })
	case schema.MapKind:
		mapEntries(rec, func(k, v int32) {
			fn(0, k)
			fn(1, v)
		})
	}
}

// forEachOrdinal calls fn for each member of s, ascending.
func (s *bitSet) forEachOrdinal(fn func(ordinal int32)) {
	for wi, w := range s.words {
		for w != 0 {
			fn(int32(wi*64 + bits.TrailingZeros64(w)))
			w &= w - 1
		}
	}
}

// addTransitiveMatches adds to m every record of the previous state that a
// record in m references, transitively
// (TransitiveSetTraverser.addTransitiveMatches).
func (e *Engine) addTransitiveMatches(m ordinalSets) {
	order := e.dependencyOrder()
	for i := len(order) - 1; i >= 0; i-- {
		ts := order[i]
		matches := m[ts]
		if matches == nil || matches.cardinality() == 0 {
			continue
		}
		targets := e.referenceTargets(ts)
		if len(targets) == 0 {
			continue
		}
		matches.forEachOrdinal(func(ordinal int32) {
			rec := ts.ords.record(ordinal)
			if rec == nil {
				return
			}
			ts.forEachReference(rec, func(slot int, ref int32) {
				if t := targets[slot]; t != nil {
					m.get(t).set(ref)
				}
			})
		})
	}
}

// removeReferencedOutsideClosure removes from m every record that a record
// of the previous state outside m references
// (TransitiveSetTraverser.removeReferencedOutsideClosure). A record's own
// type is not considered, as in Java.
func (e *Engine) removeReferencedOutsideClosure(m ordinalSets) {
	order := e.dependencyOrder()
	// Referencers come before what they reference, so a type's set is final
	// by the time its records are scanned.
	for i := len(order) - 1; i >= 0; i-- {
		ts := order[i]
		targets := e.referenceTargets(ts)
		relevant := false
		for _, t := range targets {
			if t != nil && t != ts && m[t] != nil && m[t].cardinality() > 0 {
				relevant = true
			}
		}
		if !relevant {
			continue
		}
		inClosure := m[ts]
		ts.previous.forEachOrdinal(func(ordinal int32) {
			if inClosure != nil && inClosure.get(ordinal) {
				return
			}
			rec := ts.ords.record(ordinal)
			if rec == nil {
				return
			}
			ts.forEachReference(rec, func(slot int, ref int32) {
				if t := targets[slot]; t != nil && t != ts {
					if s := m[t]; s != nil {
						s.clear(ref)
					}
				}
			})
		})
	}
}

// addReferencingOutsideClosure adds to m every record of the previous state
// that references a record in m, transitively
// (TransitiveSetTraverser.addReferencingOutsideClosure).
func (e *Engine) addReferencingOutsideClosure(m ordinalSets) {
	for _, ts := range e.dependencyOrder() {
		targets := e.referenceTargets(ts)
		relevant := false
		for _, t := range targets {
			if t != nil && t != ts && m[t] != nil && m[t].cardinality() > 0 {
				relevant = true
			}
		}
		if !relevant {
			continue
		}
		matches := m.get(ts)
		var add []int32
		ts.previous.forEachOrdinal(func(ordinal int32) {
			if matches.get(ordinal) {
				return
			}
			rec := ts.ords.record(ordinal)
			if rec == nil {
				return
			}
			found := false
			ts.forEachReference(rec, func(slot int, ref int32) {
				if t := targets[slot]; !found && t != nil && t != ts && m[t] != nil && m[t].get(ref) {
					found = true
				}
			})
			if found {
				add = append(add, ordinal)
			}
		})
		for _, ordinal := range add {
			matches.set(ordinal)
		}
	}
}

// dependencyOrder returns the types with every type after the types it
// references, by name among types at the same depth
// (HollowSchemaSorter.dependencyOrderedSchemaList); reference cycles are
// broken arbitrarily.
func (e *Engine) dependencyOrder() []*typeState {
	types := e.orderedTypes()
	slices.SortFunc(types, func(a, b *typeState) int { return cmp.Compare(a.schema.Name, b.schema.Name) })
	byName := make(map[string]*typeState, len(types))
	for _, ts := range types {
		byName[ts.schema.Name] = ts
	}
	out := make([]*typeState, 0, len(types))
	visited := map[*typeState]bool{}
	var visit func(*typeState)
	visit = func(ts *typeState) {
		if visited[ts] {
			return
		}
		visited[ts] = true
		for _, name := range ts.referencedTypes() {
			if dep := byName[name]; dep != nil {
				visit(dep)
			}
		}
		out = append(out, ts)
	}
	for _, ts := range types {
		visit(ts)
	}
	return out
}

// remapRecord appends rec with each reference replaced by lookup(slot
// type, ordinal), and reports whether any changed. Set and map records are
// re-sorted, since they are stored in ordinal order.
func (ts *typeState) remapRecord(dst, rec []byte, lookup func(slot int, ordinal int32) int32) ([]byte, bool) {
	changed := false
	switch ts.schema.Kind {
	case schema.ObjectKind:
		pos, slot := 0, 0
		for _, t := range ts.layout.types {
			end := skipField(rec, pos, t)
			if t == schema.Reference {
				if rec[pos] != nullByte {
					ordinal, _ := readVarInt(rec, pos)
					to := lookup(slot, ordinal)
					changed = changed || to != ordinal
					dst = appendVarInt(dst, to)
				} else {
					dst = append(dst, nullByte)
				}
				slot++
			} else {
				dst = append(dst, rec[pos:end]...)
			}
			pos = end
		}
	case schema.ListKind:
		dst = appendVarInt(dst, recordSize(rec))
		listElements(rec, func(el int32) {
			to := lookup(0, el)
			changed = changed || to != el
			dst = appendVarInt(dst, to)
		})
	case schema.SetKind:
		elements := make([]Ref, 0, recordSize(rec))
		setElements(rec, func(el int32) {
			to := lookup(0, el)
			changed = changed || to != el
			elements = append(elements, Ref(to))
		})
		dst = appendSetRecord(dst, elements)
	case schema.MapKind:
		entries := make([]MapEntry, 0, recordSize(rec))
		mapEntries(rec, func(k, v int32) {
			nk, nv := lookup(0, k), lookup(1, v)
			changed = changed || nk != k || nv != v
			entries = append(entries, MapEntry{Ref(nk), Ref(nv)})
		})
		dst = appendMapRecord(dst, entries)
	}
	return dst, changed
}
