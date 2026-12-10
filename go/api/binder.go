// SPDX-License-Identifier: Apache-2.0

package api

import (
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// Field describes one field of a generated object type: its name and type in
// the data model the API was generated for.
type Field struct {
	Name string           // the field's name
	Type schema.FieldType // the field's type
}

// Binder resolves the types of a generated API against one read state. It
// is what a generated API's constructor uses; applications do not need it.
//
// A type the state does not hold (filtered out, or not in the data model
// the blobs were produced with) resolves to an empty state, so its records
// read as absent and its fields as null, as Java's missing-type data access
// does.
type Binder struct {
	types map[string]*read.TypeState
}

// Shared empty states for types a read state does not hold. Type states are
// immutable, so one instance serves every API.
var (
	emptyObject = &read.ObjectState{MaxOrdinal: -1}
	emptyList   = &read.ListState{MaxOrdinal: -1}
	emptySet    = &read.SetState{MaxOrdinal: -1}
	emptyMap    = &read.MapState{MaxOrdinal: -1}
)

// NewBinder indexes the types of engine by name.
func NewBinder(engine read.Engine) Binder {
	types := make(map[string]*read.TypeState, len(engine.Types))
	for i := range engine.Types {
		types[engine.Types[i].Schema.Name] = &engine.Types[i]
	}
	return Binder{types: types}
}

// Object returns the state of an object type, or an empty state.
func (b Binder) Object(name string) *read.ObjectState {
	if t := b.types[name]; t != nil && t.Object != nil {
		return t.Object
	}
	return emptyObject
}

// List returns the state of a list type, or an empty state.
func (b Binder) List(name string) *read.ListState {
	if t := b.types[name]; t != nil && t.List != nil {
		return t.List
	}
	return emptyList
}

// Set returns the state of a set type, or an empty state.
func (b Binder) Set(name string) *read.SetState {
	if t := b.types[name]; t != nil && t.Set != nil {
		return t.Set
	}
	return emptySet
}

// Map returns the state of a map type, or an empty state.
func (b Binder) Map(name string) *read.MapState {
	if t := b.types[name]; t != nil && t.Map != nil {
		return t.Map
	}
	return emptyMap
}

// BindFields sets dst[i] to the position of fields[i] in the state's schema,
// or to -1 when the state has no such field or holds it with another type.
// The read package reports a field at position -1 as null, which is how a
// generated accessor reads a field the data does not carry.
func BindFields(s *read.ObjectState, fields []Field, dst []int) {
	for i, f := range fields {
		dst[i] = s.FieldIndex(f.Name)
		if dst[i] >= 0 && s.Schema.Fields[dst[i]].Type != f.Type {
			dst[i] = -1
		}
	}
}
