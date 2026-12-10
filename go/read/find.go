// SPDX-License-Identifier: Apache-2.0

package read

import (
	"math"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

// HashKey returns the set type's hash key bound to the read state the set
// belongs to (Java's getKeyDeriver), or nil when the type declares none or it
// cannot be bound.
func (s *SetState) HashKey() *HashKey { return s.hashKey }

// HashKey returns the map type's hash key bound to the read state the map
// belongs to (Java's getKeyDeriver), or nil when the type declares none or it
// cannot be bound.
func (s *MapState) HashKey() *HashKey { return s.hashKey }

// FindElement returns the element of the set at ordinal whose hash key
// fields equal hashKey, in key field order (Java's findElement). ok is false
// when there is none; the section "Hash-key lookups" of the package
// documentation says how values convert and when nothing is found.
func (s *SetState) FindElement(ordinal int32, hashKey ...any) (element int32, ok bool) {
	k := s.hashKey
	if k == nil {
		return -1, false
	}
	h, ok := k.hash(hashKey)
	if !ok {
		return -1, false
	}
	return s.FindElementFunc(ordinal, h, func(e int32) bool { return k.Matches(e, hashKey...) })
}

// FindElementInt64 is FindElement for a hash key of one INT, LONG or
// REFERENCE field.
func (s *SetState) FindElementInt64(ordinal int32, value int64) (element int32, ok bool) {
	k := s.hashKey
	h, ok := k.hashInt64(value)
	if !ok {
		return -1, false
	}
	return s.FindElementFunc(ordinal, h, func(e int32) bool { return k.matchInt64(e, value) })
}

// FindElementString is FindElement for a hash key of one STRING field.
func (s *SetState) FindElementString(ordinal int32, value string) (element int32, ok bool) {
	k := s.hashKey
	if !k.single(schema.String) {
		return -1, false
	}
	return s.FindElementFunc(ordinal, KeyHash(0).String(value), func(e int32) bool { return k.MatchString(0, e, value) })
}

// FindElementFunc probes the set at ordinal for an element whose key has the
// given hash, returning the first element in probe order that match accepts.
// It is the building block of the other lookups, for keys they do not cover
// (generated code uses it): hash is built with KeyHash from the key values,
// and match compares an element's key fields with them through the set's
// HashKey. FindElementFunc does not allocate unless match does.
func (s *SetState) FindElementFunc(ordinal int32, hash KeyHash, match func(element int32) bool) (element int32, ok bool) {
	sh, start, end, ok := s.span(ordinal)
	if !ok || end <= start {
		return -1, false
	}
	eb := uint64(sh.BitsPerElement)
	m := widthMask(eb)
	n := end - start
	b := uint64(uint32(hash)) & (n - 1)
	for range n {
		v := sh.ElementData.get((start+b)*eb, m)
		if v == m {
			break
		}
		if match(int32(v)) {
			return int32(v), true
		}
		b = (b + 1) & (n - 1)
	}
	return -1, false
}

// Contains reports whether the set at ordinal holds the record at element
// (the contains of Java's generated and generic HollowSet). The set is probed
// by the element's hash key, or by its ordinal for a type without one; when
// the declared hash key cannot be bound to this read state the set is
// scanned.
func (s *SetState) Contains(ordinal, element int32) bool {
	if s.hashKey == nil && len(s.Schema.HashKey) > 0 {
		for e := range s.Values(ordinal) {
			if e == element {
				return true
			}
		}
		return false
	}
	_, ok := s.FindElementFunc(ordinal, KeyHash(s.hashKey.recordHash(element)), func(e int32) bool { return e == element })
	return ok
}

// FindEntry returns the entry of the map at ordinal whose key's hash key
// fields equal hashKey, in key field order (Java's findEntry). ok is false
// when there is none; the section "Hash-key lookups" of the package
// documentation says how values convert and when nothing is found.
func (s *MapState) FindEntry(ordinal int32, hashKey ...any) (key, value int32, ok bool) {
	k := s.hashKey
	if k == nil {
		return -1, -1, false
	}
	h, ok := k.hash(hashKey)
	if !ok {
		return -1, -1, false
	}
	return s.FindEntryFunc(ordinal, h, func(e int32) bool { return k.Matches(e, hashKey...) })
}

// FindKey returns the key ordinal of FindEntry (Java's findKey).
func (s *MapState) FindKey(ordinal int32, hashKey ...any) (key int32, ok bool) {
	key, _, ok = s.FindEntry(ordinal, hashKey...)
	return key, ok
}

// FindValue returns the value ordinal of FindEntry (Java's findValue).
func (s *MapState) FindValue(ordinal int32, hashKey ...any) (value int32, ok bool) {
	_, value, ok = s.FindEntry(ordinal, hashKey...)
	return value, ok
}

// FindEntryInt64 is FindEntry for a hash key of one INT, LONG or REFERENCE
// field.
func (s *MapState) FindEntryInt64(ordinal int32, value int64) (key, val int32, ok bool) {
	k := s.hashKey
	h, ok := k.hashInt64(value)
	if !ok {
		return -1, -1, false
	}
	return s.FindEntryFunc(ordinal, h, func(e int32) bool { return k.matchInt64(e, value) })
}

// FindEntryString is FindEntry for a hash key of one STRING field.
func (s *MapState) FindEntryString(ordinal int32, value string) (key, val int32, ok bool) {
	k := s.hashKey
	if !k.single(schema.String) {
		return -1, -1, false
	}
	return s.FindEntryFunc(ordinal, KeyHash(0).String(value), func(e int32) bool { return k.MatchString(0, e, value) })
}

// FindEntryFunc probes the map at ordinal for an entry whose key has the
// given hash, returning the first entry in probe order whose key ordinal
// match accepts. It is to FindEntry what SetState.FindElementFunc is to
// FindElement.
func (s *MapState) FindEntryFunc(ordinal int32, hash KeyHash, match func(key int32) bool) (key, value int32, ok bool) {
	sh, start, end, ok := s.span(ordinal)
	if !ok || end <= start {
		return -1, -1, false
	}
	kb, eb := uint64(sh.BitsPerKeyElement), uint64(sh.BitsPerMapEntry)
	km, vm := widthMask(kb), widthMask(uint64(sh.BitsPerValueElement))
	n := end - start
	b := uint64(uint32(hash)) & (n - 1)
	for range n {
		off := (start + b) * eb
		k := sh.EntryData.get(off, km)
		if k == km {
			break
		}
		if match(int32(k)) {
			return int32(k), int32(sh.EntryData.get(off+kb, vm)), true
		}
		b = (b + 1) & (n - 1)
	}
	return -1, -1, false
}

// Get returns the value the map at ordinal holds for the key record at
// keyOrdinal (the get of Java's generated and generic HollowMap). The map is
// probed by the key's hash key, or by its ordinal for a type without one;
// when the declared hash key cannot be bound to this read state the map is
// scanned.
func (s *MapState) Get(ordinal, keyOrdinal int32) (value int32, ok bool) {
	if s.hashKey == nil && len(s.Schema.HashKey) > 0 {
		for k, v := range s.All(ordinal) {
			if k == keyOrdinal {
				return v, true
			}
		}
		return -1, false
	}
	_, v, ok := s.FindEntryFunc(ordinal, KeyHash(s.hashKey.recordHash(keyOrdinal)), func(k int32) bool { return k == keyOrdinal })
	return v, ok
}

// single reports whether the key is one field of type t.
func (k *HashKey) single(t schema.FieldType) bool {
	return k != nil && len(k.fields) == 1 && k.fields[0].typ == t
}

// hashInt64 hashes an integer lookup value for a key of one INT, LONG or
// REFERENCE field; ok is false for another key or a value out of the field's
// range.
func (k *HashKey) hashInt64(v int64) (KeyHash, bool) {
	if k == nil || len(k.fields) != 1 {
		return 0, false
	}
	switch k.fields[0].typ {
	case schema.Long:
		return KeyHash(0).Long(v), true
	case schema.Int, schema.Reference:
		if v < math.MinInt32 || v > math.MaxInt32 {
			return 0, false
		}
		return KeyHash(0).Int(int32(v)), true
	}
	return 0, false
}

// matchInt64 matches the only field of a key hashInt64 accepted.
func (k *HashKey) matchInt64(ordinal int32, v int64) bool {
	switch k.fields[0].typ {
	case schema.Long:
		return k.MatchLong(0, ordinal, v)
	case schema.Int:
		return k.MatchInt(0, ordinal, int32(v))
	default:
		return k.MatchReference(0, ordinal, int32(v))
	}
}
