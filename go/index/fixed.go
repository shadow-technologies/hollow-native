// SPDX-License-Identifier: Apache-2.0

package index

import "math/bits"

// fixedArray is an array of unsigned values of one bit width packed back to
// back into 64-bit words, the layout of Hollow's fixed-length data
// (FixedLengthElementArray). A padding word after the data lets get read any
// element without a branch. Arrays are written while an index is built and
// never after it is published, so readers need no synchronisation.
type fixedArray struct {
	words []uint64
	width uint64 // bits per element, 0 to 64
	mask  uint64 // all ones of width bits
}

// newFixedArray returns a zeroed array of n elements of width bits.
func newFixedArray(n, width uint64) fixedArray {
	numWords := (n*width+63)/64 + 1
	if numWords < 2 {
		numWords = 2
	}
	return fixedArray{words: make([]uint64, numWords), width: width, mask: widthMask(width)}
}

// get returns element i.
func (a *fixedArray) get(i uint64) uint64 {
	off := i * a.width
	w, s := off>>6, off&63
	return (a.words[w]>>s | a.words[w+1]<<1<<(63-s)) & a.mask
}

// set stores the low width bits of v as element i.
func (a *fixedArray) set(i, v uint64) {
	off := i * a.width
	w, s := off>>6, off&63
	v &= a.mask
	a.words[w] = a.words[w]&^(a.mask<<s) | v<<s
	a.words[w+1] = a.words[w+1]&^(a.mask>>1>>(63-s)) | v>>1>>(63-s)
}

// clone returns a copy that can be modified without affecting a.
func (a *fixedArray) clone() fixedArray {
	c := *a
	c.words = append([]uint64(nil), a.words...)
	return c
}

// heapBytes is the size of the array's memory.
func (a *fixedArray) heapBytes() int64 { return int64(cap(a.words)) * 8 }

// widthMask returns an all-ones mask of width bits (0 for width 0).
func widthMask(width uint64) uint64 { return ^uint64(0) >> (64 - width) }

// bitsFor returns the number of bits needed to represent v.
func bitsFor(v uint64) uint64 { return uint64(bits.Len64(v)) }
