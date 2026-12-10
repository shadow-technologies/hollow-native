// SPDX-License-Identifier: Apache-2.0

package read

import (
	"math/rand/v2"
	"testing"
)

// bitModel is a naive bit-per-byte reference for PackedArray.
type bitModel []byte

func (m bitModel) get(off, width uint64) uint64 {
	var v uint64
	for i := uint64(0); i < width; i++ {
		v |= uint64(m[off+i]) << i
	}
	return v
}

func (m bitModel) set(off, width, v uint64) {
	for i := uint64(0); i < width; i++ {
		m[off+i] = byte(v >> i & 1)
	}
}

func TestPackedArrayMatchesModel(t *testing.T) {
	rng := rand.New(rand.NewPCG(1, 2))
	for round := 0; round < 200; round++ {
		size := uint64(rng.IntN(700))
		a := newPackedArray(size)
		m := make(bitModel, size)
		for op := 0; op < 200; op++ {
			width := uint64(rng.IntN(65))
			if width > size {
				width = size
			}
			off := uint64(rng.Int64N(int64(size-width) + 1))
			switch rng.IntN(4) {
			case 0:
				v := rng.Uint64()
				a.set(off, width, v)
				m.set(off, width, v)
			case 1:
				if got, want := a.Get(off, width), m.get(off, width); got != want {
					t.Fatalf("Get(%d, %d) = %x, want %x", off, width, got, want)
				}
			case 2:
				n := uint64(rng.Int64N(int64(size) + 1))
				srcOff := uint64(rng.Int64N(int64(size-n) + 1))
				dstOff := uint64(rng.Int64N(int64(size-n) + 1))
				if rng.IntN(3) == 0 {
					srcOff, dstOff = srcOff&^63, dstOff&^63
					n = min(n, size-max(srcOff, dstOff))
				}
				src := newPackedArray(size)
				sm := make(bitModel, size)
				for i := uint64(0); i < size; i += 64 {
					w := min(64, size-i)
					v := rng.Uint64()
					src.set(i, w, v)
					sm.set(i, w, v)
				}
				a.copyBits(src, srcOff, dstOff, n)
				copy(m[dstOff:dstOff+n], sm[srcOff:srcOff+n])
			case 3:
				if width == 0 {
					continue
				}
				count := rng.IntN(5)
				stride := width + uint64(rng.IntN(8))
				for count > 0 && off+uint64(count-1)*stride+width > size {
					count--
				}
				delta := rng.Int64N(1000) - 500
				a.addMany(off, width, stride, delta, count)
				for k := 0; k < count; k++ {
					o := off + uint64(k)*stride
					m.set(o, width, m.get(o, width)+uint64(delta))
				}
			}
		}
		for off := uint64(0); off < size; off++ {
			if got, want := a.Get(off, 1), m.get(off, 1); got != want {
				t.Fatalf("round %d: bit %d = %d, want %d", round, off, got, want)
			}
		}
		// Padding stays zero, so reads at the very end stay in bounds.
		if got := a.Get(size, 0); got != 0 {
			t.Fatalf("zero-width read at end = %d", got)
		}
	}
}

func TestWidthMask(t *testing.T) {
	for w, want := range map[uint64]uint64{0: 0, 1: 1, 7: 0x7f, 63: 1<<63 - 1, 64: ^uint64(0)} {
		if got := widthMask(w); got != want {
			t.Errorf("widthMask(%d) = %x, want %x", w, got, want)
		}
	}
}
