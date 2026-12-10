// SPDX-License-Identifier: Apache-2.0

package read

import (
	"math/bits"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

// fieldKind is a field type as a small integer, so that the by-name readers
// check a field's type with an integer comparison instead of a string one.
type fieldKind uint8

const (
	kindOther fieldKind = iota // a type no reader reads
	kindReference
	kindInt
	kindLong
	kindBoolean
	kindFloat
	kindDouble
	kindString
	kindBytes
)

func kindOf(t schema.FieldType) fieldKind {
	switch t {
	case schema.Reference:
		return kindReference
	case schema.Int:
		return kindInt
	case schema.Long:
		return kindLong
	case schema.Boolean:
		return kindBoolean
	case schema.Float:
		return kindFloat
	case schema.Double:
		return kindDouble
	case schema.String:
		return kindString
	case schema.Bytes:
		return kindBytes
	}
	return kindOther
}

// fieldLookup finds the fields of an object schema by name and kind, for the
// by-name readers. It is built once when a snapshot is loaded and shared by
// every state a delta derives from that one, since they keep the same
// Schema.Fields.
//
// A name is matched by its length and two words of its bytes (nameWords),
// which identify a name of up to 16 bytes exactly; a longer one is compared
// in full once those match. Narrow types are scanned; wide ones go through
// a small open-addressing table.
type fieldLookup struct {
	fields *schema.Field // &Fields[0] of the fields it was built from
	keys   []fieldKey    // by field position
	slots  []int32       // nil, or a table of key positions+1 (0 is empty)
	shift  uint8         // 64 - log2(len(slots))
}

type fieldKey struct {
	meta       uint64 // len(name)<<8 | kind
	head, tail uint64 // nameWords(name)
}

// fieldLookupScanMax is the widest type that is scanned rather than hashed.
const fieldLookupScanMax = 8

func newFieldLookup(fields []schema.Field) *fieldLookup {
	if len(fields) == 0 {
		return nil
	}
	l := &fieldLookup{fields: &fields[0], keys: make([]fieldKey, len(fields))}
	for i := range fields {
		name := fields[i].Name
		head, tail := nameWords(name)
		l.keys[i] = fieldKey{uint64(len(name))<<8 | uint64(kindOf(fields[i].Type)), head, tail}
	}
	if len(fields) > fieldLookupScanMax {
		size := 1 << bits.Len(uint(2*len(fields)-1)) // a power of two, at least twice the fields
		l.slots = make([]int32, size)
		l.shift = uint8(64 - bits.TrailingZeros(uint(size)))
		for i := range l.keys {
			k := &l.keys[i]
			h := k.hash() >> l.shift
			for l.slots[h] != 0 {
				h = (h + 1) & uint64(size-1)
			}
			l.slots[h] = int32(i + 1)
		}
	}
	return l
}

func (k *fieldKey) hash() uint64 {
	return (k.head ^ bits.RotateLeft64(k.tail, 29) ^ k.meta) * 0x9e3779b97f4a7c15
}

// find returns the position of the field of fields named name when it has
// kind k, or -1. It uses the lookup when it was built from fields, and
// scans them otherwise: for a state built or changed elsewhere, or a nil
// lookup.
func (l *fieldLookup) find(name string, k fieldKind, fields []schema.Field) int {
	if l == nil || len(fields) != len(l.keys) || &fields[0] != l.fields {
		return scanFields(fields, name, k)
	}
	// nameWords(name), written out: a call would cost as much as the scan.
	n := len(name)
	meta := uint64(n)<<8 | uint64(k)
	var head, tail uint64
	switch {
	case n >= 8:
		head, tail = load64(name), load64(name[n-8:])
	case n >= 4:
		head = uint64(load32(name)) | uint64(load32(name[n-4:]))<<32
	case n > 0:
		head = uint64(name[0]) | uint64(name[n/2])<<8 | uint64(name[n-1])<<16
	}
	keys := l.keys
	if l.slots == nil {
		for i := range keys {
			if e := &keys[i]; e.meta == meta && e.head == head && e.tail == tail && (n <= 16 || fields[i].Name == name) {
				return i
			}
		}
		return -1
	}
	key := fieldKey{meta, head, tail}
	mask := uint64(len(l.slots) - 1)
	for h := key.hash() >> l.shift; ; h = (h + 1) & mask {
		j := int(l.slots[h]) - 1
		if j < 0 {
			return -1
		}
		if e := &keys[j]; e.meta == meta && e.head == head && e.tail == tail && (n <= 16 || fields[j].Name == name) {
			return j
		}
	}
}

// scanFields is find without a lookup, kept out of line to keep find short.
//
//go:noinline
func scanFields(fields []schema.Field, name string, k fieldKind) int {
	for i := range fields {
		if f := &fields[i]; f.Name == name {
			if kindOf(f.Type) != k {
				return -1
			}
			return i
		}
	}
	return -1
}

// nameWords returns two words of s's bytes that, with len(s), identify s
// exactly when it has at most 16 bytes: overlapping loads from its start
// and its end.
func nameWords(s string) (head, tail uint64) {
	switch n := len(s); {
	case n >= 8:
		return load64(s), load64(s[n-8:])
	case n >= 4:
		return uint64(load32(s)) | uint64(load32(s[n-4:]))<<32, 0
	case n > 0:
		return uint64(s[0]) | uint64(s[n/2])<<8 | uint64(s[n-1])<<16, 0
	}
	return 0, 0
}

func load32(s string) uint32 {
	_ = s[3]
	return uint32(s[0]) | uint32(s[1])<<8 | uint32(s[2])<<16 | uint32(s[3])<<24
}

func load64(s string) uint64 {
	_ = s[7]
	return uint64(s[0]) | uint64(s[1])<<8 | uint64(s[2])<<16 | uint64(s[3])<<24 |
		uint64(s[4])<<32 | uint64(s[5])<<40 | uint64(s[6])<<48 | uint64(s[7])<<56
}
