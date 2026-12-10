// SPDX-License-Identifier: Apache-2.0

package write

import (
	"math/bits"
	"sync/atomic"
)

// bitSet is a growable set of ordinals.
//
// The plain methods are for exclusive use. The atomic ones let goroutines
// adding records set and read members concurrently; they never grow the
// set, so the words cannot be replaced under them (a type's population only
// grows with every stripe lock of its ordinal map held).
type bitSet struct {
	words []uint64
}

// atomicSet adds i and reports true, or reports false when i is beyond the
// set's words.
func (s *bitSet) atomicSet(i int32) bool {
	w := int(i >> 6)
	if w >= len(s.words) {
		return false
	}
	// Records added again are common; reading first keeps the word's cache
	// line shared between goroutines instead of writing it each time.
	if bit := uint64(1) << (uint(i) & 63); atomic.LoadUint64(&s.words[w])&bit == 0 {
		atomic.OrUint64(&s.words[w], bit)
	}
	return true
}

// atomicClear removes i.
func (s *bitSet) atomicClear(i int32) {
	if w := int(i >> 6); w < len(s.words) {
		atomic.AndUint64(&s.words[w], ^(uint64(1) << (uint(i) & 63)))
	}
}

// atomicGet reports whether i is a member.
func (s *bitSet) atomicGet(i int32) bool {
	w := int(i >> 6)
	return w < len(s.words) && atomic.LoadUint64(&s.words[w])&(1<<(uint(i)&63)) != 0
}

// atomicCardinality counts the members.
func (s *bitSet) atomicCardinality() int {
	n := 0
	for i := range s.words {
		n += bits.OnesCount64(atomic.LoadUint64(&s.words[i]))
	}
	return n
}

// grow makes room for members below n.
func (s *bitSet) grow(n int32) {
	need := int(n+63) >> 6
	if need > len(s.words) {
		grown := make([]uint64, max(need, 2*len(s.words)))
		copy(grown, s.words)
		s.words = grown
	}
}

func (s *bitSet) get(i int32) bool {
	w := int(i >> 6)
	return w < len(s.words) && s.words[w]&(1<<(uint(i)&63)) != 0
}

func (s *bitSet) set(i int32) {
	w := int(i >> 6)
	if w >= len(s.words) {
		n := max(w+1, 2*len(s.words))
		grown := make([]uint64, n)
		copy(grown, s.words)
		s.words = grown
	}
	s.words[w] |= 1 << (uint(i) & 63)
}

func (s *bitSet) clear(i int32) {
	w := int(i >> 6)
	if w < len(s.words) {
		s.words[w] &^= 1 << (uint(i) & 63)
	}
}

func (s *bitSet) clearAll() {
	clear(s.words)
}

// or adds every member of o.
func (s *bitSet) or(o *bitSet) {
	if len(o.words) > len(s.words) {
		grown := make([]uint64, len(o.words))
		copy(grown, s.words)
		s.words = grown
	}
	for i, w := range o.words {
		s.words[i] |= w
	}
}

func (s *bitSet) equal(o *bitSet) bool {
	a, b := s.words, o.words
	if len(a) < len(b) {
		a, b = b, a
	}
	for i := range b {
		if a[i] != b[i] {
			return false
		}
	}
	for _, w := range a[len(b):] {
		if w != 0 {
			return false
		}
	}
	return true
}

func (s *bitSet) cardinality() int {
	n := 0
	for _, w := range s.words {
		n += bits.OnesCount64(w)
	}
	return n
}

// length returns one past the highest member, or 0 when empty.
func (s *bitSet) length() int32 {
	for i := len(s.words) - 1; i >= 0; i-- {
		if w := s.words[i]; w != 0 {
			return int32(i*64 + bits.Len64(w))
		}
	}
	return 0
}

// wordAt returns word i, or 0 beyond the end.
func (s *bitSet) wordAt(i int) uint64 {
	if i < len(s.words) {
		return s.words[i]
	}
	return 0
}

// trimmedWords returns the words up to the highest non-zero one.
func (s *bitSet) trimmedWords() []uint64 {
	n := len(s.words)
	for n > 0 && s.words[n-1] == 0 {
		n--
	}
	return s.words[:n]
}

func (s *bitSet) clone() bitSet {
	return bitSet{words: append([]uint64(nil), s.trimmedWords()...)}
}

// bitsFor returns the number of bits needed to represent v (0 for 0), Java's
// 64 - Long.numberOfLeadingZeros(v).
func bitsFor(v uint64) int {
	return bits.Len64(v)
}

// fixedBits is an in-memory FixedLengthElementArray: values of arbitrary
// width packed little-endian into 64-bit words.
type fixedBits struct {
	words []uint64
}

// reset sizes the array for numBits zeroed bits, reusing storage.
func (a *fixedBits) reset(numBits uint64) {
	n := int((numBits + 63) / 64)
	if cap(a.words) < n {
		a.words = make([]uint64, n)
		return
	}
	a.words = a.words[:n]
	clear(a.words)
}

// set stores value in width bits at bit offset off. The target bits must be
// zero (the array is filled once, front to back, or cleared first).
func (a *fixedBits) set(off uint64, width int, value uint64) {
	if width == 0 {
		return
	}
	if width < 64 {
		value &= (1 << uint(width)) - 1
	}
	w, shift := off>>6, uint(off&63)
	a.words[w] |= value << shift
	if shift+uint(width) > 64 {
		a.words[w+1] |= value >> (64 - shift)
	}
}

// get reads width bits at bit offset off.
func (a *fixedBits) get(off uint64, width int) uint64 {
	if width == 0 {
		return 0
	}
	w, shift := off>>6, uint(off&63)
	v := a.words[w] >> shift
	if shift+uint(width) > 64 {
		v |= a.words[w+1] << (64 - shift)
	}
	if width < 64 {
		v &= (1 << uint(width)) - 1
	}
	return v
}

// clearBits zeroes width bits at off.
func (a *fixedBits) clearBits(off uint64, width int) {
	if width == 0 {
		return
	}
	mask := ^uint64(0)
	if width < 64 {
		mask = (1 << uint(width)) - 1
	}
	w, shift := off>>6, uint(off&63)
	a.words[w] &^= mask << shift
	if shift+uint(width) > 64 {
		a.words[w+1] &^= mask >> (64 - shift)
	}
}

// numLongs is the number of words Java writes for numBits bits.
func numLongs(numBits uint64) int {
	if numBits == 0 {
		return 0
	}
	return int((numBits-1)/64 + 1)
}
