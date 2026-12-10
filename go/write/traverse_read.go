// SPDX-License-Identifier: Apache-2.0

package write

import (
	"math/bits"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// The traversals of traverse.go over a read state instead of the engine's
// previous records, for a prior state whose data model differs from the
// engine's: Java's TransitiveSetTraverser always works on the prior read
// state, so the records it reaches through types and fields the engine no
// longer has count too.

// readTraversal is a read state prepared for the traversals: its types in
// dependency order and, per type, the index (in order) of the type each
// reference slot points at, or -1 when the state lacks that type.
type readTraversal struct {
	types   []read.TypeState
	targets [][]int
	// refFields holds, per object type, the field index of each reference
	// slot.
	refFields [][]int
}

func newReadTraversal(state *read.Engine) *readTraversal {
	names := dependencyOrderedNames(state)
	index := make(map[string]int, len(names))
	t := &readTraversal{
		types:     make([]read.TypeState, len(names)),
		targets:   make([][]int, len(names)),
		refFields: make([][]int, len(names)),
	}
	for i, name := range names {
		t.types[i], _ = state.Type(name)
		index[name] = i
	}
	for i, ts := range t.types {
		refs := schemaReferences(ts.Schema)
		t.targets[i] = make([]int, len(refs))
		for slot, name := range refs {
			if j, ok := index[name]; ok {
				t.targets[i][slot] = j
			} else {
				t.targets[i][slot] = -1
			}
		}
		if ts.Schema.Kind == schema.ObjectKind {
			for f, field := range ts.Schema.Fields {
				if field.Type == schema.Reference {
					t.refFields[i] = append(t.refFields[i], f)
				}
			}
		}
	}
	return t
}

// forEachReference calls fn for every reference of a populated record of
// type i, with the reference slot (see referencedTypes) and the ordinal.
func (t *readTraversal) forEachReference(i int, ordinal int32, buf *readTraversalBuffers, fn func(slot int, ref int32)) {
	ts := t.types[i]
	switch {
	case ts.Object != nil:
		for slot, f := range t.refFields[i] {
			if ref, ok := ts.Object.ReadOrdinalByIndex(ordinal, f); ok {
				fn(slot, ref)
			}
		}
	case ts.List != nil:
		buf.elements = ts.List.AppendElements(buf.elements[:0], ordinal)
		for _, el := range buf.elements {
			fn(0, el)
		}
	case ts.Set != nil:
		buf.elements = ts.Set.AppendElements(buf.elements[:0], ordinal)
		for _, el := range buf.elements {
			fn(0, el)
		}
	case ts.Map != nil:
		buf.entries = ts.Map.AppendEntries(buf.entries[:0], ordinal)
		for _, en := range buf.entries {
			fn(0, en.KeyOrdinal)
			fn(1, en.ValueOrdinal)
		}
	}
}

type readTraversalBuffers struct {
	elements []int32
	entries  []read.MapEntry
}

// populated reports whether ordinal is a record of type i.
func (t *readTraversal) populated(i int, ordinal int32) bool {
	return t.types[i].PopulatedOrdinals().Contains(ordinal)
}

// addTransitiveMatches adds to m (sets indexed like t.types) every record
// that a record in m references, transitively
// (TransitiveSetTraverser.addTransitiveMatches).
func (t *readTraversal) addTransitiveMatches(m []*bitSet) {
	var buf readTraversalBuffers
	for i := len(t.types) - 1; i >= 0; i-- {
		matches := m[i]
		if matches == nil || matches.cardinality() == 0 || len(t.targets[i]) == 0 {
			continue
		}
		targets := t.targets[i]
		matches.forEachOrdinal(func(ordinal int32) {
			if !t.populated(i, ordinal) {
				return
			}
			t.forEachReference(i, ordinal, &buf, func(slot int, ref int32) {
				if j := targets[slot]; j >= 0 {
					if m[j] == nil {
						m[j] = &bitSet{}
					}
					m[j].set(ref)
				}
			})
		})
	}
}

// removeReferencedOutsideClosure removes from m every record that a record
// of the state outside m references
// (TransitiveSetTraverser.removeReferencedOutsideClosure). A record's own
// type is not considered, as in Java.
func (t *readTraversal) removeReferencedOutsideClosure(m []*bitSet) {
	var buf readTraversalBuffers
	for i := len(t.types) - 1; i >= 0; i-- {
		targets := t.targets[i]
		relevant := false
		for _, j := range targets {
			if j >= 0 && j != i && m[j] != nil && m[j].cardinality() > 0 {
				relevant = true
			}
		}
		if !relevant {
			continue
		}
		inClosure := m[i]
		populated := t.types[i].PopulatedOrdinals()
		for wi, w := range populated {
			for ; w != 0; w &= w - 1 {
				ordinal := int32(wi*64 + bits.TrailingZeros64(w))
				if inClosure != nil && inClosure.get(ordinal) {
					continue
				}
				t.forEachReference(i, ordinal, &buf, func(slot int, ref int32) {
					if j := targets[slot]; j >= 0 && j != i && m[j] != nil {
						m[j].clear(ref)
					}
				})
			}
		}
	}
}
