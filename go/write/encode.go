// SPDX-License-Identifier: Apache-2.0

package write

import (
	"encoding/binary"
	"io"
	"math"
	"math/bits"
)

// Hollow's serialized record format (the bytes a write record produces and
// the ordinal map deduplicates on) is the one Java's *WriteRecord classes
// write:
//
//   - object: every field in schema order. int and long are zig-zag VarInts,
//     a reference is a VarInt ordinal, a boolean one byte (0 or 1), a float or
//     double its big-endian IEEE bits, a string a VarInt byte length followed
//     by one VarInt per UTF-16 code unit, bytes a VarInt length and the raw
//     bytes. Null is the single byte 0x80, except for float and double, which
//     use the reserved NaN patterns below.
//   - list: VarInt size, then each element ordinal as a VarInt.
//   - set: VarInt size, then the element ordinals in ascending order, each as
//     the VarInt difference from the previous one.
//   - map: VarInt size, then the entries ordered by key ordinal and value
//     ordinal, each as the VarInt key difference and the VarInt value.
//
// Java's set and map records also carry a hashed bucket per element. Go
// derives buckets when it writes a blob (from the element ordinal, or from
// the hash key fields), so they are not part of the record and play no part
// in deduplication.

const (
	// nullByte marks a null field in a serialized object record.
	nullByte = 0x80

	// NullFloatBits is the bit pattern Hollow stores for a null float field
	// (HollowObjectWriteRecord.NULL_FLOAT_BITS): the canonical NaN plus one.
	NullFloatBits uint32 = 0x7fc00001
	// NullDoubleBits is the bit pattern Hollow stores for a null double field
	// (HollowObjectWriteRecord.NULL_DOUBLE_BITS).
	NullDoubleBits uint64 = 0x7ff8000000000001

	canonicalNaNFloatBits  uint32 = 0x7fc00000
	canonicalNaNDoubleBits uint64 = 0x7ff8000000000000
)

// floatBits returns Java's Float.floatToIntBits: NaN is canonicalized.
func floatBits(v float32) uint32 {
	if v != v {
		return canonicalNaNFloatBits
	}
	return math.Float32bits(v)
}

// doubleBits returns Java's Double.doubleToLongBits: NaN is canonicalized.
func doubleBits(v float64) uint64 {
	if v != v {
		return canonicalNaNDoubleBits
	}
	return math.Float64bits(v)
}

// appendVarInt appends Hollow's VarInt encoding of v: big-endian groups of
// seven bits, every byte but the last with the high bit set. Negative values
// take five bytes.
func appendVarInt(dst []byte, v int32) []byte {
	return appendVarUint(dst, uint64(uint32(v)))
}

// appendVarLong appends Hollow's VarLong encoding of v (negative values take
// ten bytes).
func appendVarLong(dst []byte, v int64) []byte {
	return appendVarUint(dst, uint64(v))
}

func appendVarUint(dst []byte, u uint64) []byte {
	n := varUintSize(u)
	for i := n - 1; i > 0; i-- {
		dst = append(dst, 0x80|byte(u>>(7*uint(i))))
	}
	return append(dst, byte(u&0x7f))
}

func varUintSize(u uint64) int {
	if u == 0 {
		return 1
	}
	return (bits.Len64(u) + 6) / 7
}

// readVarUint decodes a VarInt/VarLong at b[pos:] and returns the value and
// the position after it. The caller guarantees well-formed input (records are
// produced by this package).
func readVarUint(b []byte, pos int) (uint64, int) {
	var v uint64
	for {
		c := b[pos]
		pos++
		v = v<<7 | uint64(c&0x7f)
		if c&0x80 == 0 {
			return v, pos
		}
	}
}

func readVarInt(b []byte, pos int) (int32, int) {
	v, pos := readVarUint(b, pos)
	return int32(uint32(v)), pos
}

func zigZagInt(v int32) uint32 {
	return uint32((v << 1) ^ (v >> 31))
}

func zigZagLong(v int64) uint64 {
	return uint64((v << 1) ^ (v >> 63))
}

func unZigZagInt(u uint32) int32 {
	return int32(u>>1) ^ -int32(u&1)
}

func unZigZagLong(u uint64) int64 {
	return int64(u>>1) ^ -int64(u&1)
}

// appendHollowString appends the UTF-16 code units of s as VarInts, the way
// HollowObjectWriteRecord.setString does. Invalid UTF-8 bytes are written as
// U+FFFD, as Go's string conversion to UTF-16 would.
func appendHollowString(dst []byte, s string) []byte {
	for i := 0; i < len(s); i++ {
		if c := s[i]; c < 0x80 {
			dst = append(dst, c)
			continue
		}
		// Non-ASCII: fall back to rune decoding for the rest.
		for _, r := range s[i:] {
			switch {
			case r < 0x10000:
				dst = appendVarUint(dst, uint64(r))
			default:
				r -= 0x10000
				dst = appendVarUint(dst, uint64(0xd800+(r>>10)))
				dst = appendVarUint(dst, uint64(0xdc00+(r&0x3ff)))
			}
		}
		return dst
	}
	return dst
}

// decodeHollowString decodes the UTF-16 VarInt encoding of a string.
func decodeHollowString(b []byte) string {
	ascii := true
	for _, c := range b {
		if c >= 0x80 {
			ascii = false
			break
		}
	}
	if ascii {
		return string(b)
	}
	units := make([]uint16, 0, len(b))
	for pos := 0; pos < len(b); {
		var v uint64
		v, pos = readVarUint(b, pos)
		units = append(units, uint16(v))
	}
	return utf16String(units)
}

func utf16String(units []uint16) string {
	runes := make([]rune, 0, len(units))
	for i := 0; i < len(units); i++ {
		u := rune(units[i])
		if u >= 0xd800 && u < 0xdc00 && i+1 < len(units) {
			if l := rune(units[i+1]); l >= 0xdc00 && l < 0xe000 {
				runes = append(runes, 0x10000+(u-0xd800)<<10+(l-0xdc00))
				i++
				continue
			}
		}
		runes = append(runes, u)
	}
	return string(runes)
}

// javaStringHash returns Java's String.hashCode over the UTF-16 VarInt
// encoding of a string.
func javaStringHash(b []byte) int32 {
	var h int32
	for pos := 0; pos < len(b); {
		var v uint64
		v, pos = readVarUint(b, pos)
		h = 31*h + int32(v)
	}
	return h
}

// blobWriter writes Hollow blob primitives to a stream and remembers the
// first error, so the encoders read straight through.
type blobWriter struct {
	w       io.Writer
	err     error
	scratch []byte
}

func (w *blobWriter) write(p []byte) {
	if w.err != nil {
		return
	}
	_, w.err = w.w.Write(p)
}

func (w *blobWriter) varInt(v int32) {
	w.scratch = appendVarInt(w.scratch[:0], v)
	w.write(w.scratch)
}

func (w *blobWriter) varLong(v int64) {
	w.scratch = appendVarLong(w.scratch[:0], v)
	w.write(w.scratch)
}

func (w *blobWriter) int32(v int32) {
	w.scratch = binary.BigEndian.AppendUint32(w.scratch[:0], uint32(v))
	w.write(w.scratch)
}

func (w *blobWriter) int64(v int64) {
	w.scratch = binary.BigEndian.AppendUint64(w.scratch[:0], uint64(v))
	w.write(w.scratch)
}

// longs writes words as big-endian longs, in chunks to limit syscalls on
// unbuffered writers.
func (w *blobWriter) longs(words []uint64) {
	const chunk = 512
	for len(words) > 0 && w.err == nil {
		n := min(len(words), chunk)
		w.scratch = w.scratch[:0]
		for _, word := range words[:n] {
			w.scratch = binary.BigEndian.AppendUint64(w.scratch, word)
		}
		w.write(w.scratch)
		words = words[n:]
	}
}

// fixedLongs writes a FixedLengthElementArray: its VarLong word count and the
// words.
func (w *blobWriter) fixedLongs(words []uint64) {
	w.varLong(int64(len(words)))
	w.longs(words)
}

// bytesWithLength writes a VarLong length and the bytes.
func (w *blobWriter) bytesWithLength(b []byte) {
	w.varLong(int64(len(b)))
	w.write(b)
}
