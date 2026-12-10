// SPDX-License-Identifier: Apache-2.0

package read

import (
	"encoding/binary"
	"io"
	"unsafe"

	hollowenc "github.com/shadow-technologies/hollow-native/go/internal/encoding"
)

// PackedArray is an immutable array of bit-packed unsigned values, the
// fixed-length data encoding of Hollow: a value of width w at bit offset o
// occupies bits [o, o+w), counted from the least significant bit of word 0.
//
// Arrays built by this package are followed by zero padding words, so that
// any value inside the data, including a zero-width value at its very end,
// can be read without a bounds check. The zero value is an empty array.
type PackedArray struct {
	// words holds the data words followed by packedPadding zero words (when
	// non-empty).
	words []uint64
}

const packedPadding = 2

// newPackedArray returns a zeroed array able to hold bitCount bits.
func newPackedArray(bitCount uint64) PackedArray {
	return PackedArray{words: make([]uint64, (bitCount+63)/64+packedPadding)}
}

// NumWords reports the number of 64-bit data words in the array.
func (a PackedArray) NumWords() int {
	return max(len(a.words)-packedPadding, 0)
}

// bitLen reports the number of addressable data bits.
func (a PackedArray) bitLen() uint64 { return uint64(a.NumWords()) * 64 }

// Get returns the bitWidth-bit value (bitWidth <= 64) starting at bitOffset.
// The value must lie within the array: reading past its data returns
// padding or panics.
func (a PackedArray) Get(bitOffset, bitWidth uint64) uint64 {
	if bitWidth == 0 {
		return 0
	}
	return a.get(bitOffset, widthMask(bitWidth))
}

// get reads the value at off, masked with mask (an all-ones mask of the
// value's width). It relies on the padding words and is branch free.
func (a PackedArray) get(off, mask uint64) uint64 {
	i, s := off>>6, off&63
	return (a.words[i]>>s | a.words[i+1]<<1<<(63-s)) & mask
}

// set stores the low width bits of v at off, replacing what was there.
func (a PackedArray) set(off, width, v uint64) {
	mask := widthMask(width)
	v &= mask
	i, s := off>>6, off&63
	a.words[i] = a.words[i]&^(mask<<s) | v<<s
	a.words[i+1] = a.words[i+1]&^(mask>>(64-s)) | v>>(64-s)
}

// copyBits copies n bits from src at srcOff to a at dstOff, a word at a
// time: the destination is brought to a word boundary, whole words are then
// copied (shifted into place when the two offsets are not equally aligned),
// and the remaining bits are merged in. a and src must not share storage.
func (a PackedArray) copyBits(src PackedArray, srcOff, dstOff, n uint64) {
	if n == 0 {
		return
	}
	if s := dstOff & 63; s != 0 {
		k := min(64-s, n)
		a.set(dstOff, k, src.get(srcOff, widthMask(k)))
		srcOff, dstOff, n = srcOff+k, dstOff+k, n-k
	}
	if words := n >> 6; words > 0 {
		dst := a.words[dstOff>>6 : dstOff>>6+words]
		si := srcOff >> 6
		if s := srcOff & 63; s == 0 {
			copy(dst, src.words[si:si+words])
		} else {
			// The padding word keeps src.words[si+words] in bounds.
			sw := src.words[si : si+words+1]
			for i := range dst {
				dst[i] = sw[i]>>s | sw[i+1]<<(64-s)
			}
		}
		srcOff, dstOff, n = srcOff+words<<6, dstOff+words<<6, n&63
	}
	if n > 0 {
		a.set(dstOff, n, src.get(srcOff, widthMask(n)))
	}
}

// addMany adds delta (two's complement) to count values of the given width,
// the first at off and the rest every stride bits.
func (a PackedArray) addMany(off, width, stride uint64, delta int64, count int) {
	if delta == 0 || count <= 0 || width == 0 {
		return
	}
	mask, d := widthMask(width), uint64(delta)
	words := a.words
	for ; count > 0; count-- {
		i, s := off>>6, off&63
		if s+width <= 64 {
			w := words[i]
			v := (w>>s + d) & mask
			words[i] = w&^(mask<<s) | v<<s
		} else {
			lo, hi := words[i], words[i+1]
			v := (lo>>s | hi<<(64-s)) + d
			words[i] = lo&^(mask<<s) | v<<s
			words[i+1] = hi&^(mask>>(64-s)) | (v&mask)>>(64-s)
		}
		off += stride
	}
}

// Write serializes the array in Hollow's fixed-length data format: the word
// count as a variable-length long, then each word big-endian.
func (a PackedArray) Write(w io.Writer) error {
	bw, ok := w.(io.ByteWriter)
	if !ok {
		bw = byteWriterFunc(func(b byte) error {
			_, err := w.Write([]byte{b})
			return err
		})
	}
	n := a.NumWords()
	if err := hollowenc.WriteVLong(bw, int64(n)); err != nil {
		return err
	}
	var buf [8 * 512]byte
	for start := 0; start < n; start += 512 {
		end := min(start+512, n)
		for i, word := range a.words[start:end] {
			binary.BigEndian.PutUint64(buf[i*8:], word)
		}
		if _, err := w.Write(buf[:(end-start)*8]); err != nil {
			return err
		}
	}
	return nil
}

type byteWriterFunc func(byte) error

func (f byteWriterFunc) WriteByte(b byte) error { return f(b) }

// widthMask returns an all-ones mask of width bits (0 for width 0).
func widthMask(width uint64) uint64 {
	return ^uint64(0) >> (64 - width)
}

// wordBytes returns the memory of words as bytes, for reading serialized
// words in place.
func wordBytes(words []uint64) []byte {
	if len(words) == 0 {
		return nil
	}
	return unsafe.Slice((*byte)(unsafe.Pointer(&words[0])), len(words)*8)
}
