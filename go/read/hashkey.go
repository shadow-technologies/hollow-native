// SPDX-License-Identifier: Apache-2.0

package read

import (
	"bytes"
	"math"

	hollowenc "github.com/shadow-technologies/hollow-native/go/internal/encoding"
	"github.com/shadow-technologies/hollow-native/go/internal/keypath"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// HashKey is the hash key of a set or map type, bound to the object states
// of one read state: Java's HollowPrimaryKeyValueDeriver as
// HollowSetTypeReadState and HollowMapTypeReadState hold it. It reads the
// key fields of an element (or map key) record and tells whether they equal
// given values.
//
// Each key field is a field path from the element type, resolved as Java's
// FieldPaths.createFieldPathForPrimaryKey resolves it: dots follow
// references, and a path that ends at a reference is expanded into the
// referenced type's only field (or single-field primary key) unless it ends
// in "!", in which case the field is the referenced ordinal.
//
// SetState.HashKey and MapState.HashKey return the key of a loaded state. A
// HashKey is immutable and safe for concurrent use.
type HashKey struct {
	fields []hashKeyField
}

// hashKeyField is one key field: the references to follow from the element
// and the field that holds the value.
type hashKeyField struct {
	path []keyStep // every step but the last reads a REFERENCE field
	typ  schema.FieldType
}

type keyStep struct {
	state *ObjectState
	field int
}

// bindHashKey binds the hash key paths of a set or map whose elements (or
// keys) are of elementType. It returns nil when there is no key or a path
// cannot be resolved against the states types returns, where Java has no key
// deriver.
func bindHashKey(types func(name string) *TypeState, elementType string, paths []string) *HashKey {
	if len(paths) == 0 {
		return nil
	}
	lookup := func(name string) (schema.Schema, bool) {
		if t := types(name); t != nil {
			return t.Schema, true
		}
		return schema.Schema{}, false
	}
	k := &HashKey{fields: make([]hashKeyField, len(paths))}
	for i, path := range paths {
		steps, typ, err := keypath.Resolve(lookup, elementType, path)
		if err != nil {
			return nil
		}
		f := hashKeyField{path: make([]keyStep, len(steps)), typ: typ}
		for j, s := range steps {
			t := types(s.Type)
			if t == nil || t.Object == nil {
				return nil
			}
			f.path[j] = keyStep{state: t.Object, field: s.Field}
		}
		k.fields[i] = f
	}
	return k
}

// sameBinding reports whether two keys read the same fields of the same
// states.
func (k *HashKey) sameBinding(o *HashKey) bool {
	if k == nil || o == nil {
		return k == o
	}
	if len(k.fields) != len(o.fields) {
		return false
	}
	for i := range k.fields {
		a, b := &k.fields[i], &o.fields[i]
		if a.typ != b.typ || len(a.path) != len(b.path) {
			return false
		}
		for j := range a.path {
			if a.path[j] != b.path[j] {
				return false
			}
		}
	}
	return true
}

// NumFields returns the number of key fields (0 for a nil HashKey).
func (k *HashKey) NumFields() int {
	if k == nil {
		return 0
	}
	return len(k.fields)
}

// FieldType returns the type of key field i: the type of the field its path
// ends at (REFERENCE for a path ending in "!").
func (k *HashKey) FieldType(i int) schema.FieldType { return k.fields[i].typ }

// HasFieldTypes reports whether the key's fields have exactly the given
// types. It is false for a nil HashKey. Generated code uses it to check that
// the data's hash key is the one it was generated for.
func (k *HashKey) HasFieldTypes(types []schema.FieldType) bool {
	if k == nil || len(types) != len(k.fields) {
		return false
	}
	for i, t := range types {
		if k.fields[i].typ != t {
			return false
		}
	}
	return true
}

// leaf follows key field i's references from an element ordinal to the
// record and field holding the value. ok is false when a reference on the
// way is null.
func (k *HashKey) leaf(i int, ordinal int32) (*ObjectState, int32, int, bool) {
	path := k.fields[i].path
	last := len(path) - 1
	for _, step := range path[:last] {
		ref, ok := step.state.ReadOrdinalByIndex(ordinal, step.field)
		if !ok {
			return nil, 0, 0, false
		}
		ordinal = ref
	}
	return path[last].state, ordinal, path[last].field, true
}

// The Match methods compare key field i of the element (or map key) at
// ordinal with a value, as Java's HollowPrimaryKeyValueDeriver.keyMatches
// does: integers and references by value, a null INT, LONG or REFERENCE
// field reading as math.MinInt32, math.MinInt64 or -1; FLOAT and DOUBLE with
// == (so NaN, and a null field, match nothing, and -0 equals 0); a null
// BOOLEAN, STRING or BYTES field matches no value. A field reached through a
// null reference matches nothing.

// MatchInt reports whether INT key field i of the element at ordinal is v.
func (k *HashKey) MatchInt(i int, ordinal int32, v int32) bool {
	s, o, f, ok := k.leaf(i, ordinal)
	if !ok {
		return false
	}
	got, ok := s.ReadIntByIndex(o, f)
	if !ok {
		got = math.MinInt32
	}
	return got == v
}

// MatchLong reports whether LONG key field i of the element at ordinal is v.
func (k *HashKey) MatchLong(i int, ordinal int32, v int64) bool {
	s, o, f, ok := k.leaf(i, ordinal)
	if !ok {
		return false
	}
	got, ok := s.ReadLongByIndex(o, f)
	if !ok {
		got = math.MinInt64
	}
	return got == v
}

// MatchReference reports whether REFERENCE key field i of the element at
// ordinal refers to the record at ordinal v.
func (k *HashKey) MatchReference(i int, ordinal int32, v int32) bool {
	s, o, f, ok := k.leaf(i, ordinal)
	if !ok {
		return false
	}
	got, ok := s.ReadOrdinalByIndex(o, f)
	if !ok {
		got = -1
	}
	return got == v
}

// MatchBool reports whether BOOLEAN key field i of the element at ordinal
// is v.
func (k *HashKey) MatchBool(i int, ordinal int32, v bool) bool {
	s, o, f, ok := k.leaf(i, ordinal)
	if !ok {
		return false
	}
	got, ok := s.ReadBoolByIndex(o, f)
	return ok && got == v
}

// MatchFloat reports whether FLOAT key field i of the element at ordinal
// equals v.
func (k *HashKey) MatchFloat(i int, ordinal int32, v float32) bool {
	s, o, f, ok := k.leaf(i, ordinal)
	if !ok {
		return false
	}
	got, ok := s.ReadFloatByIndex(o, f)
	return ok && got == v
}

// MatchDouble reports whether DOUBLE key field i of the element at ordinal
// equals v.
func (k *HashKey) MatchDouble(i int, ordinal int32, v float64) bool {
	s, o, f, ok := k.leaf(i, ordinal)
	if !ok {
		return false
	}
	got, ok := s.ReadDoubleByIndex(o, f)
	return ok && got == v
}

// MatchString reports whether STRING key field i of the element at ordinal
// is v. It compares in place, without decoding the stored text.
func (k *HashKey) MatchString(i int, ordinal int32, v string) bool {
	s, o, f, ok := k.leaf(i, ordinal)
	if !ok {
		return false
	}
	raw, ok := s.varValue(o, f)
	return ok && hollowStringEqual(raw, v)
}

// MatchBytes reports whether BYTES key field i of the element at ordinal is
// v. A nil v matches nothing.
func (k *HashKey) MatchBytes(i int, ordinal int32, v []byte) bool {
	if v == nil {
		return false
	}
	s, o, f, ok := k.leaf(i, ordinal)
	if !ok {
		return false
	}
	raw, ok := s.varValue(o, f)
	return ok && bytes.Equal(raw, v)
}

// Matches reports whether the key fields of the element at ordinal equal
// values, in key field order (Java's keyMatches). Values convert as for
// SetState.FindElement; a value of the wrong type, nil, or the wrong number
// of values matches nothing.
func (k *HashKey) Matches(ordinal int32, values ...any) bool {
	if k == nil || len(values) != len(k.fields) {
		return false
	}
	for i, v := range values {
		if !k.matchAny(i, ordinal, v) {
			return false
		}
	}
	return true
}

// matchAny matches key field i against a lookup value, converted as
// keyValueHash converts it.
func (k *HashKey) matchAny(i int, ordinal int32, x any) bool {
	switch k.fields[i].typ {
	case schema.Int:
		n, ok := int32Of(x)
		return ok && k.MatchInt(i, ordinal, n)
	case schema.Reference:
		n, ok := int32Of(x)
		return ok && k.MatchReference(i, ordinal, n)
	case schema.Long:
		n, ok := integerOf(x)
		return ok && k.MatchLong(i, ordinal, n)
	case schema.Boolean:
		b, ok := x.(bool)
		return ok && k.MatchBool(i, ordinal, b)
	case schema.Float:
		f, ok := float32Of(x)
		return ok && k.MatchFloat(i, ordinal, f)
	case schema.Double:
		f, ok := float64Of(x)
		return ok && k.MatchDouble(i, ordinal, f)
	case schema.String:
		s, ok := x.(string)
		return ok && k.MatchString(i, ordinal, s)
	case schema.Bytes:
		b, ok := x.([]byte)
		return ok && k.MatchBytes(i, ordinal, b)
	}
	return false
}

// hash returns the hash of lookup values for the key's fields, as Java's
// SetMapKeyHasher computes it. ok is false when the values cannot be a key:
// the wrong number of them, nil, or a value of the wrong type.
func (k *HashKey) hash(values []any) (KeyHash, bool) {
	if len(values) != len(k.fields) {
		return 0, false
	}
	var h KeyHash
	for i, x := range values {
		switch k.fields[i].typ {
		case schema.Int:
			n, ok := int32Of(x)
			if !ok {
				return 0, false
			}
			h = h.Int(n)
		case schema.Reference:
			n, ok := int32Of(x)
			if !ok {
				return 0, false
			}
			h = h.Reference(n)
		case schema.Long:
			n, ok := integerOf(x)
			if !ok {
				return 0, false
			}
			h = h.Long(n)
		case schema.Boolean:
			b, ok := x.(bool)
			if !ok {
				return 0, false
			}
			h = h.Bool(b)
		case schema.Float:
			f, ok := float32Of(x)
			if !ok {
				return 0, false
			}
			h = h.Float(f)
		case schema.Double:
			f, ok := float64Of(x)
			if !ok {
				return 0, false
			}
			h = h.Double(f)
		case schema.String:
			s, ok := x.(string)
			if !ok {
				return 0, false
			}
			h = h.String(s)
		case schema.Bytes:
			b, ok := x.([]byte)
			if !ok || b == nil {
				return 0, false
			}
			h = h.Bytes(b)
		default:
			return 0, false
		}
	}
	return h, true
}

// recordHash is the bucket hash of an element (or map key) record: its key
// fields hashed as the producer hashes them
// (HollowWriteStateEnginePrimaryKeyHasher), or its ordinal's hash when k is
// nil and the type has no hash key.
func (k *HashKey) recordHash(ordinal int32) int32 {
	if k == nil {
		return hollowenc.HashInt(ordinal)
	}
	var hash int32
	for i := range k.fields {
		hash = hash*31 ^ hollowenc.HashInt(k.fieldHash(i, ordinal))
	}
	return hash
}

// fieldHash is the producer's hash of key field i (before HashCodes.hashInt):
// the value's natural hash, 0 for a null integer or boolean, and the raw
// bits of the null sentinel for a null FLOAT or DOUBLE.
func (k *HashKey) fieldHash(i int, ordinal int32) int32 {
	s, o, f, ok := k.leaf(i, ordinal)
	if !ok {
		return 0
	}
	switch k.fields[i].typ {
	case schema.Int:
		v, _ := s.ReadIntByIndex(o, f)
		return v
	case schema.Long:
		v, _ := s.ReadLongByIndex(o, f)
		return int32(uint64(v) ^ uint64(v)>>32)
	case schema.Boolean:
		v, ok := s.ReadBoolByIndex(o, f)
		switch {
		case !ok:
			return 0
		case v:
			return 1231
		default:
			return 1237
		}
	case schema.Float:
		v, _ := s.rawValue(o, f)
		return int32(uint32(v))
	case schema.Double:
		v, _ := s.rawValue(o, f)
		return int32(v ^ v>>32)
	case schema.String:
		raw, ok := s.varValue(o, f)
		if !ok {
			return 0
		}
		return storedStringHash(raw)
	case schema.Bytes:
		raw, ok := s.varValue(o, f)
		if !ok {
			return 0
		}
		return hollowenc.HashBytes(raw)
	default:
		v, ok := s.ReadOrdinalByIndex(o, f)
		if !ok {
			return 0
		}
		return v
	}
}

// KeyHash is the hash of a hash-key lookup, as Java's SetMapKeyHasher
// computes it: start from KeyHash(0) and add each key field's value in key
// field order, with the method for the field's type. SetState.FindElementFunc
// and MapState.FindEntryFunc probe by it.
//
//	h := read.KeyHash(0).Int(year).String(category)
type KeyHash int32

func (h KeyHash) add(fieldHash int32) KeyHash {
	return h*31 ^ KeyHash(hollowenc.HashInt(fieldHash))
}

// Int adds an INT key field.
func (h KeyHash) Int(v int32) KeyHash { return h.add(v) }

// Long adds a LONG key field.
func (h KeyHash) Long(v int64) KeyHash { return h.add(int32(uint64(v) ^ uint64(v)>>32)) }

// Reference adds a REFERENCE key field (a path ending in "!"): the
// referenced ordinal.
func (h KeyHash) Reference(ordinal int32) KeyHash { return h.add(ordinal) }

// Bool adds a BOOLEAN key field.
func (h KeyHash) Bool(v bool) KeyHash {
	if v {
		return h.add(1231)
	}
	return h.add(1237)
}

// Float adds a FLOAT key field, hashed by its raw bits.
func (h KeyHash) Float(v float32) KeyHash { return h.add(int32(math.Float32bits(v))) }

// Double adds a DOUBLE key field, hashed by its raw bits.
func (h KeyHash) Double(v float64) KeyHash {
	b := math.Float64bits(v)
	return h.add(int32(b ^ b>>32))
}

// String adds a STRING key field: Java's String.hashCode, over the UTF-16
// code units of v.
func (h KeyHash) String(v string) KeyHash { return h.add(javaStringHash(v)) }

// Bytes adds a BYTES key field.
func (h KeyHash) Bytes(v []byte) KeyHash { return h.add(hollowenc.HashBytes(v)) }

// javaStringHash is Java's String.hashCode of UTF-8 text. Invalid UTF-8
// hashes as U+FFFD, the text Hollow stores for it.
func javaStringHash(s string) int32 {
	var h int32
	for _, r := range s {
		if r >= 0x10000 {
			r -= 0x10000
			h = 31*h + int32(0xd800+(r>>10))
			h = 31*h + int32(0xdc00+(r&0x3ff))
		} else {
			h = 31*h + r
		}
	}
	return h
}

// storedStringHash is Java's String.hashCode of a stored string, computed
// over its encoded UTF-16 code units (the producer's
// getNaturalStringHashCode).
func storedStringHash(data []byte) int32 {
	var h int32
	for i := 0; i < len(data); {
		unit, n, ok := readUnit(data[i:])
		if !ok {
			return h
		}
		h = 31*h + int32(unit)
		i += n
	}
	return h
}

// hollowStringEqual reports whether stored string bytes hold the text s,
// comparing UTF-16 code units without decoding or allocating.
func hollowStringEqual(data []byte, s string) bool {
	if isASCII(data) {
		return string(data) == s
	}
	i := 0
	unit := func(want uint32) bool {
		u, n, ok := readUnit(data[i:])
		if !ok || u != want {
			return false
		}
		i += n
		return true
	}
	for _, r := range s {
		if r < 0x10000 {
			if !unit(uint32(r)) {
				return false
			}
			continue
		}
		r -= 0x10000
		if !unit(uint32(0xd800+(r>>10))) || !unit(uint32(0xdc00+(r&0x3ff))) {
			return false
		}
	}
	return i == len(data)
}

// Lookup value conversions. Integer fields accept any Go integer type in the
// field's range; FLOAT and DOUBLE fields accept float32 and float64 (a FLOAT
// field matches a float64 converted to float32), as the index package's
// lookups do.

func int32Of(x any) (int32, bool) {
	n, ok := integerOf(x)
	if !ok || n < math.MinInt32 || n > math.MaxInt32 {
		return 0, false
	}
	return int32(n), true
}

func integerOf(x any) (int64, bool) {
	switch t := x.(type) {
	case int64:
		return t, true
	case int32:
		return int64(t), true
	case int:
		return int64(t), true
	case int16:
		return int64(t), true
	case int8:
		return int64(t), true
	case uint64:
		return int64(t), t <= math.MaxInt64
	case uint32:
		return int64(t), true
	case uint:
		return int64(t), uint64(t) <= math.MaxInt64
	case uint16:
		return int64(t), true
	case uint8:
		return int64(t), true
	}
	return 0, false
}

func float32Of(x any) (float32, bool) {
	switch t := x.(type) {
	case float32:
		return t, true
	case float64:
		return float32(t), true
	}
	return 0, false
}

func float64Of(x any) (float64, bool) {
	switch t := x.(type) {
	case float64:
		return t, true
	case float32:
		return float64(t), true
	}
	return 0, false
}
