// SPDX-License-Identifier: Apache-2.0

package index

import (
	"bytes"
	"hash/maphash"
	"math"
	"math/bits"
	"unicode/utf8"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

// fieldKind is the type of a key field's final value.
type fieldKind uint8

const (
	kindInt fieldKind = iota
	kindLong
	kindRef
	kindBool
	kindFloat
	kindDouble
	kindString // kinds from here on are variable-length
	kindBytes
)

// kindOf maps a schema field type to a key kind.
func kindOf(t schema.FieldType) (fieldKind, bool) {
	switch t {
	case schema.Int:
		return kindInt, true
	case schema.Long:
		return kindLong, true
	case schema.Reference:
		return kindRef, true
	case schema.Boolean:
		return kindBool, true
	case schema.Float:
		return kindFloat, true
	case schema.Double:
		return kindDouble, true
	case schema.String:
		return kindString, true
	case schema.Bytes:
		return kindBytes, true
	}
	return 0, false
}

// String returns the schema name of the kind.
func (k fieldKind) String() string {
	return [...]string{"INT", "LONG", "REFERENCE", "BOOLEAN", "FLOAT", "DOUBLE", "STRING", "BYTES"}[k]
}

// Normalised field values. Hollow's readers fold nulls into values for most
// types, and Java's indexes inherit that: a null INT reads as
// Integer.MIN_VALUE, a null LONG as Long.MIN_VALUE, a null REFERENCE as
// ordinal -1, and a null FLOAT or DOUBLE as NaN. Values are kept in that form,
// with NaN in its canonical bit pattern (Float.floatToIntBits), so equal bits
// mean equal values as Java's Float.equals and HollowReadFieldUtils compare
// them. A null BOOLEAN is the value 2; a null STRING or BYTES is flagged.
const (
	canonicalNaN32 uint64 = 0x7fc00000
	canonicalNaN64 uint64 = 0x7ff8000000000000
	nullBool       uint64 = 2
)

// keyValue is one field of a key in normalised form: fixed-length kinds as
// bits, variable-length kinds as their Hollow-encoded bytes. A query string
// that is pure ASCII is kept as a string (its encoding is the text itself),
// so that looking it up needs no conversion.
type keyValue struct {
	bits  uint64 // fixed-length kinds
	raw   []byte // variable-length kinds, unless isStr
	str   string // an ASCII query string
	isStr bool
	null  bool // a null STRING or BYTES
}

// stringSeed seeds the hash of variable-length values. Hashes only live in
// memory, so a per-process seed is fine.
var stringSeed = maphash.MakeSeed()

// nullVarHash is the hash of a null STRING or BYTES.
const nullVarHash uint64 = 0x5bd1e9955bd1e995

// hash returns the value's hash for kind k.
func (v *keyValue) hash(k fieldKind) uint64 {
	switch {
	case k < kindString:
		return v.bits
	case v.null:
		return nullVarHash
	case v.isStr:
		return maphash.String(stringSeed, v.str)
	default:
		return maphash.Bytes(stringSeed, v.raw)
	}
}

// equal reports whether two values of kind k are equal. w must be a value
// read from a record (not a query).
func (v *keyValue) equal(k fieldKind, w *keyValue) bool {
	switch {
	case k < kindString:
		return v.bits == w.bits
	case v.null || w.null:
		return v.null == w.null
	case v.isStr:
		return string(w.raw) == v.str
	default:
		return bytes.Equal(v.raw, w.raw)
	}
}

// keySeed starts the hash of a key; mix folds each field in.
const keySeed uint64 = 0x243f6a8885a308d3

// mix scrambles x so that every bit of the result depends on every bit of x
// (the wyhash mixing step).
func mix(x uint64) uint64 {
	hi, lo := bits.Mul64(x^0x9e3779b97f4a7c15, 0xd6e8feb86659fd93)
	return hi ^ lo
}

// bucketOf maps a hash to a bucket of a table of size buckets, using the
// hash's high bits (Lemire's multiply-shift range reduction), so tables need
// not be a power of two.
func bucketOf(h, size uint64) uint64 {
	hi, _ := bits.Mul64(h, size)
	return hi
}

// lookupMode selects how a lookup value matches.
type lookupMode uint8

const (
	// primaryKeyLookup matches like HollowPrimaryKeyIndex: values compare
	// with ==, so NaN matches nothing, and a null BOOLEAN or STRING is
	// looked up with nil.
	primaryKeyLookup lookupMode = iota
	// hashLookup matches like HollowHashIndex: values compare with equals,
	// so NaN matches NaN and null floating point fields, and nil matches
	// nothing.
	hashLookup
)

// toQuery converts a lookup value to the normalised form of kind k. ok is
// false when no value of the field can match it: a value of another type,
// an integer out of the field's range, or a nil or NaN the mode does not
// match. A non-ASCII string is encoded into a new slice.
//
// Integer kinds accept any Go integer type; FLOAT and DOUBLE accept float32
// and float64. A FLOAT field matches a float64 value converted to float32.
func toQuery(k fieldKind, x any, mode lookupMode) (v keyValue, ok bool) {
	if x == nil {
		if mode != primaryKeyLookup {
			return v, false
		}
		switch k {
		case kindBool:
			v.bits = nullBool
			return v, true
		case kindString:
			v.null = true
			return v, true
		}
		return v, false
	}
	switch k {
	case kindInt, kindRef, kindLong:
		n, ok := integerOf(x)
		if !ok {
			return v, false
		}
		return int64Query(k, n)
	case kindBool:
		b, ok := x.(bool)
		if !ok {
			return v, false
		}
		return boolQuery(k, b)
	case kindFloat, kindDouble:
		switch t := x.(type) {
		case float64:
			return floatQuery(k, t, mode)
		case float32:
			return floatQuery(k, float64(t), mode)
		}
		return v, false
	case kindString:
		s, ok := x.(string)
		if !ok {
			return v, false
		}
		return stringQuery(k, s)
	case kindBytes:
		b, ok := x.([]byte)
		if !ok {
			return v, false
		}
		return bytesQuery(k, b)
	}
	return v, false
}

// The typed forms of toQuery convert a value of one Go type without boxing
// it. Each reports ok=false for a kind the value cannot be a key of.

// int64Query converts an integer for an INT, LONG or REFERENCE field.
func int64Query(k fieldKind, n int64) (v keyValue, ok bool) {
	switch k {
	case kindInt, kindRef:
		if n < math.MinInt32 || n > math.MaxInt32 {
			return v, false
		}
	case kindLong:
	default:
		return v, false
	}
	v.bits = uint64(n)
	return v, true
}

// boolQuery converts a boolean for a BOOLEAN field.
func boolQuery(k fieldKind, b bool) (v keyValue, ok bool) {
	if k != kindBool {
		return v, false
	}
	if b {
		v.bits = 1
	}
	return v, true
}

// floatQuery converts a floating point value for a FLOAT field (converted
// to float32) or a DOUBLE field.
func floatQuery(k fieldKind, f float64, mode lookupMode) (v keyValue, ok bool) {
	switch k {
	case kindFloat:
		f32 := float32(f)
		if f32 != f32 {
			if mode == primaryKeyLookup {
				return v, false
			}
			v.bits = canonicalNaN32
		} else {
			v.bits = uint64(math.Float32bits(f32))
		}
	case kindDouble:
		if f != f {
			if mode == primaryKeyLookup {
				return v, false
			}
			v.bits = canonicalNaN64
		} else {
			v.bits = math.Float64bits(f)
		}
	default:
		return v, false
	}
	return v, true
}

// stringQuery converts a string for a STRING field. A non-ASCII string is
// encoded into a new slice.
func stringQuery(k fieldKind, s string) (v keyValue, ok bool) {
	if k != kindString {
		return v, false
	}
	if isASCII(s) {
		v.str, v.isStr = s, true
	} else {
		v.raw = appendHollowString(nil, s)
	}
	return v, true
}

// bytesQuery converts a byte slice for a BYTES field; nil matches nothing.
func bytesQuery(k fieldKind, b []byte) (v keyValue, ok bool) {
	if k != kindBytes || b == nil {
		return v, false
	}
	v.raw = b
	return v, true
}

// maxStoredKeyFields is the number of key fields a lookup normalises once;
// further fields of a longer key are normalised at each comparison.
const maxStoredKeyFields = 4

// queryKey is a lookup key normalised for an index's fields.
//
// It is built and returned by value so that it lives on the lookup's stack:
// nothing that refers to the lookup values may reach the heap, or every
// caller of Find would have to allocate the values it passes.
type queryKey struct {
	hash  uint64
	mode  lookupMode
	vals  [maxStoredKeyFields]keyValue
	extra []any // the lookup values, when the key has more fields
}

// newQueryKey normalises lookup values for fields of the given kinds. ok is
// false when no record can match them.
func newQueryKey(kinds []fieldKind, values []any, mode lookupMode) (q queryKey, ok bool) {
	if len(values) != len(kinds) {
		return q, false
	}
	q.mode = mode
	if len(values) > maxStoredKeyFields {
		q.extra = values
	}
	h := keySeed
	for f, k := range kinds {
		v, ok := toQuery(k, values[f], mode)
		if !ok {
			return q, false
		}
		h = mix(h ^ v.hash(k))
		if f < maxStoredKeyFields {
			q.vals[f] = v
		}
	}
	q.hash = h
	return q, true
}

// value returns field f of the key.
func (q *queryKey) value(f int, k fieldKind) keyValue {
	if f < maxStoredKeyFields {
		return q.vals[f]
	}
	v, _ := toQuery(k, q.extra[f], q.mode)
	return v
}

// integerOf returns the value of any Go integer type as an int64.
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
	case uintptr:
		return int64(t), uint64(t) <= math.MaxInt64
	}
	return 0, false
}

func isASCII(s string) bool {
	for i := 0; i < len(s); i++ {
		if s[i] >= utf8.RuneSelf {
			return false
		}
	}
	return true
}

// appendHollowString appends Hollow's encoding of s, one variable-length int
// per UTF-16 code unit, as HollowObjectWriteRecord writes it. Invalid UTF-8
// encodes as U+FFFD, as the Go writer stores it.
func appendHollowString(dst []byte, s string) []byte {
	for _, r := range s {
		if r < 0x10000 {
			dst = appendVarUint(dst, uint32(r))
			continue
		}
		r -= 0x10000
		dst = appendVarUint(dst, uint32(0xd800+(r>>10)))
		dst = appendVarUint(dst, uint32(0xdc00+(r&0x3ff)))
	}
	return dst
}

// appendVarUint appends Hollow's variable-length encoding of v: 7 bits per
// byte, most significant group first, the high bit set on all but the last.
func appendVarUint(dst []byte, v uint32) []byte {
	switch {
	case v < 1<<7:
		return append(dst, byte(v))
	case v < 1<<14:
		return append(dst, byte(v>>7)|0x80, byte(v)&0x7f)
	default:
		return append(dst, byte(v>>14)|0x80, byte(v>>7)|0x80, byte(v)&0x7f)
	}
}
