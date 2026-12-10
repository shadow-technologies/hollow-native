// SPDX-License-Identifier: Apache-2.0

package api

import (
	"iter"

	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/read"
)

// UniqueKeyIndex finds the record of a type with a given key, returned as
// a generated record handle: Java's UniqueKeyIndex (and the generated
// <Type>PrimaryKeyIndex). Generated packages create one with
// New<Type>UniqueKeyIndex, or as their typed <Type>PrimaryKeyIndex.
//
// The index follows its binding: built at the binding's current version, it
// is updated on every transition the binding applies, and a lookup returns a
// record of the API version it found the key in.
//
// Lookups do not allocate, except to encode a non-ASCII string: Find takes
// the key's values as index.UniqueKey.Find does, and values passed directly
// in the call are not boxed on the heap; the typed lookups (FindInt64,
// FindString, ...) serve keys of one field.
type UniqueKeyIndex[A API, H any] struct {
	b      *Binding[A]
	handle func(A, int32) H
	idx    *index.UniqueKey
}

// follow registers an index's delta-update listener with a binding's
// registrar, unless the binding is static.
func follow(b interface{ static() bool }, r Registrar, listen func(Registrar) error) error {
	if b.static() {
		return nil
	}
	return listen(r)
}

// NewUniqueKeyIndex indexes typeName by the given field paths. handle turns
// an ordinal of an API version into the generated record handle.
func NewUniqueKeyIndex[A API, H any](b *Binding[A], typeName string, handle func(A, int32) H, fields ...string) (*UniqueKeyIndex[A, H], error) {
	return newKeyIndex(b, handle, func(engine read.Engine) (*index.UniqueKey, error) {
		return index.NewUniqueKey(engine, typeName, fields...)
	})
}

// NewPrimaryKeyIndex indexes typeName by the primary key its schema
// declares.
func NewPrimaryKeyIndex[A API, H any](b *Binding[A], typeName string, handle func(A, int32) H) (*UniqueKeyIndex[A, H], error) {
	return newKeyIndex(b, handle, func(engine read.Engine) (*index.UniqueKey, error) {
		idx, err := index.NewPrimaryKey(engine, typeName)
		if err != nil {
			return nil, err
		}
		return idx.UniqueKey, nil
	})
}

func newKeyIndex[A API, H any](b *Binding[A], handle func(A, int32) H, build func(read.Engine) (*index.UniqueKey, error)) (*UniqueKeyIndex[A, H], error) {
	u := &UniqueKeyIndex[A, H]{b: b, handle: handle}
	err := b.attach(func(engine read.Engine, r Registrar) error {
		idx, err := build(engine)
		if err != nil {
			return err
		}
		if err := follow(b, r, func(r Registrar) error { return idx.ListenForDeltaUpdates(r) }); err != nil {
			return err
		}
		u.idx = idx
		return nil
	})
	if err != nil {
		return nil, err
	}
	return u, nil
}

// Find returns the record whose key fields equal values (in the order the
// index was created with), or false if there is none. Values convert as for
// index.UniqueKey.Find.
func (u *UniqueKeyIndex[A, H]) Find(values ...any) (H, bool) {
	var (
		ordinal int32
		ok      bool
	)
	a := u.b.lookup(func() { ordinal, ok = u.idx.Find(values...) })
	return u.record(a, ordinal, ok)
}

// FindInt64 is Find for a key of one INT, LONG or REFERENCE field.
func (u *UniqueKeyIndex[A, H]) FindInt64(value int64) (H, bool) {
	var (
		ordinal int32
		ok      bool
	)
	a := u.b.lookup(func() { ordinal, ok = u.idx.FindInt64(value) })
	return u.record(a, ordinal, ok)
}

// FindString is Find for a key of one STRING field.
func (u *UniqueKeyIndex[A, H]) FindString(value string) (H, bool) {
	var (
		ordinal int32
		ok      bool
	)
	a := u.b.lookup(func() { ordinal, ok = u.idx.FindString(value) })
	return u.record(a, ordinal, ok)
}

// FindBool is Find for a key of one BOOLEAN field.
func (u *UniqueKeyIndex[A, H]) FindBool(value bool) (H, bool) {
	var (
		ordinal int32
		ok      bool
	)
	a := u.b.lookup(func() { ordinal, ok = u.idx.FindBool(value) })
	return u.record(a, ordinal, ok)
}

// FindFloat64 is Find for a key of one FLOAT or DOUBLE field.
func (u *UniqueKeyIndex[A, H]) FindFloat64(value float64) (H, bool) {
	var (
		ordinal int32
		ok      bool
	)
	a := u.b.lookup(func() { ordinal, ok = u.idx.FindFloat64(value) })
	return u.record(a, ordinal, ok)
}

// FindBytes is Find for a key of one BYTES field.
func (u *UniqueKeyIndex[A, H]) FindBytes(value []byte) (H, bool) {
	var (
		ordinal int32
		ok      bool
	)
	a := u.b.lookup(func() { ordinal, ok = u.idx.FindBytes(value) })
	return u.record(a, ordinal, ok)
}

func (u *UniqueKeyIndex[A, H]) record(a A, ordinal int32, ok bool) (H, bool) {
	if !ok {
		var zero H
		return zero, false
	}
	return u.handle(a, ordinal), true
}

// Close stops the index from following its binding.
func (u *UniqueKeyIndex[A, H]) Close() { u.idx.DetachFromDeltaUpdates() }

// HashIndex finds the records of a type whose fields (or field paths)
// equal given values, or the records a select path reaches from them,
// returned as generated record handles: Java's HashIndex and
// HashIndexSelect. Generated packages create one with New<Type>HashIndex;
// NewHashIndexSelect creates one that selects.
//
// Like UniqueKeyIndex it follows its binding, and a lookup returns records
// of the API version the match was computed for. FindMatches and the typed
// lookups (FindMatchesInt64, ...) do not allocate, except to encode a
// non-ASCII string; Find copies the records into a new slice.
type HashIndex[A API, H any] struct {
	b      *Binding[A]
	handle func(A, int32) H
	idx    *index.HashIndex
}

// NewHashIndex indexes typeName by the given match paths; a lookup returns
// the matching records of typeName.
func NewHashIndex[A API, H any](b *Binding[A], typeName string, handle func(A, int32) H, matchPaths ...string) (*HashIndex[A, H], error) {
	return NewHashIndexSelect(b, typeName, "", handle, matchPaths...)
}

// NewHashIndexSelect indexes typeName by the given match paths and selects
// along selectPath, as index.NewHashIndex does (Java's HollowHashIndex
// with a select field, and the generated API's HashIndexSelect): a lookup
// returns the records selectPath reaches from the matching records, which
// may be of another type, so handle makes handles of the selected type.
// For example, with typeName "Movie", selectPath "actors.element" and
// match path "title", a lookup by title returns the movie's actors.
func NewHashIndexSelect[A API, H any](b *Binding[A], typeName, selectPath string, handle func(A, int32) H, matchPaths ...string) (*HashIndex[A, H], error) {
	h := &HashIndex[A, H]{b: b, handle: handle}
	err := b.attach(func(engine read.Engine, r Registrar) error {
		idx, err := index.NewHashIndex(engine, typeName, selectPath, matchPaths...)
		if err != nil {
			return err
		}
		if err := follow(b, r, func(r Registrar) error { return idx.ListenForDeltaUpdates(r) }); err != nil {
			return err
		}
		h.idx = idx
		return nil
	})
	if err != nil {
		return nil, err
	}
	return h, nil
}

// HashMatches is the result of a HashIndex lookup: the matching records of
// one API version, in ascending ordinal order. It is a small value that
// reads the index state of that version; the zero value is empty.
type HashMatches[A API, H any] struct {
	api    A
	handle func(A, int32) H
	m      index.HashMatches
}

// Len returns the number of records.
func (m HashMatches[A, H]) Len() int { return m.m.Len() }

// At returns the i-th record; i must be in [0, Len()).
func (m HashMatches[A, H]) At(i int) H { return m.handle(m.api, m.m.At(i)) }

// All iterates the records.
func (m HashMatches[A, H]) All() iter.Seq[H] {
	return func(yield func(H) bool) {
		for i := range m.m.Len() {
			if !yield(m.handle(m.api, m.m.At(i))) {
				return
			}
		}
	}
}

// API returns the API version the records belong to (the zero A for an
// empty result).
func (m HashMatches[A, H]) API() A { return m.api }

// FindMatches returns the records matching values, in match path order.
// Values convert as for index.HashIndex.FindMatches.
func (h *HashIndex[A, H]) FindMatches(values ...any) HashMatches[A, H] {
	var m index.HashMatches
	a := h.b.lookup(func() { m = h.idx.FindMatches(values...) })
	return h.matches(a, m)
}

// FindMatchesInt64 is FindMatches for one INT, LONG or REFERENCE match field.
func (h *HashIndex[A, H]) FindMatchesInt64(value int64) HashMatches[A, H] {
	var m index.HashMatches
	a := h.b.lookup(func() { m = h.idx.FindMatchesInt64(value) })
	return h.matches(a, m)
}

// FindMatchesString is FindMatches for one STRING match field.
func (h *HashIndex[A, H]) FindMatchesString(value string) HashMatches[A, H] {
	var m index.HashMatches
	a := h.b.lookup(func() { m = h.idx.FindMatchesString(value) })
	return h.matches(a, m)
}

// FindMatchesBool is FindMatches for one BOOLEAN match field.
func (h *HashIndex[A, H]) FindMatchesBool(value bool) HashMatches[A, H] {
	var m index.HashMatches
	a := h.b.lookup(func() { m = h.idx.FindMatchesBool(value) })
	return h.matches(a, m)
}

// FindMatchesFloat64 is FindMatches for one FLOAT or DOUBLE match field.
func (h *HashIndex[A, H]) FindMatchesFloat64(value float64) HashMatches[A, H] {
	var m index.HashMatches
	a := h.b.lookup(func() { m = h.idx.FindMatchesFloat64(value) })
	return h.matches(a, m)
}

// FindMatchesBytes is FindMatches for one BYTES match field.
func (h *HashIndex[A, H]) FindMatchesBytes(value []byte) HashMatches[A, H] {
	var m index.HashMatches
	a := h.b.lookup(func() { m = h.idx.FindMatchesBytes(value) })
	return h.matches(a, m)
}

func (h *HashIndex[A, H]) matches(a A, m index.HashMatches) HashMatches[A, H] {
	if m.Len() == 0 {
		return HashMatches[A, H]{}
	}
	return HashMatches[A, H]{api: a, handle: h.handle, m: m}
}

// Find returns the records matching values, in ascending ordinal order, in
// a new slice (nil when there are none).
func (h *HashIndex[A, H]) Find(values ...any) []H {
	m := h.FindMatches(values...)
	if m.Len() == 0 {
		return nil
	}
	out := make([]H, 0, m.Len())
	for r := range m.All() {
		out = append(out, r)
	}
	return out
}

// Close stops the index from following its binding.
func (h *HashIndex[A, H]) Close() { h.idx.DetachFromDeltaUpdates() }
