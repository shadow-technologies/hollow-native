package encoding

import (
	"encoding/binary"
	"fmt"
	"io"
)

type FixedLengthArray struct {
	words []uint64
}

func NewFixedLengthArray(bitCount uint64) FixedLengthArray {
	return FixedLengthArray{words: make([]uint64, (bitCount+63)/64)}
}

func ReadFixedLengthArray(r io.Reader) (FixedLengthArray, error) {
	br := ensureByteReader(r)
	count, err := ReadVLong(br)
	if err != nil {
		return FixedLengthArray{}, err
	}
	if count < 0 {
		return FixedLengthArray{}, fmt.Errorf("negative fixed-length word count %d", count)
	}
	words := make([]uint64, count)
	for i := range words {
		var buf [8]byte
		if _, err := io.ReadFull(br, buf[:]); err != nil {
			return FixedLengthArray{}, err
		}
		words[i] = binary.BigEndian.Uint64(buf[:])
	}
	return FixedLengthArray{words: words}, nil
}

func (a FixedLengthArray) Write(w io.Writer) error {
	bw, ok := w.(io.ByteWriter)
	if !ok {
		bw = byteWriter{w: w}
	}
	if err := WriteVLong(bw, int64(len(a.words))); err != nil {
		return err
	}
	var buf [8]byte
	for _, word := range a.words {
		binary.BigEndian.PutUint64(buf[:], word)
		if _, err := w.Write(buf[:]); err != nil {
			return err
		}
	}
	return nil
}

func (a FixedLengthArray) Get(bitOffset, bitWidth uint64) uint64 {
	if bitWidth == 0 {
		return 0
	}
	wordIndex := bitOffset / 64
	shift := bitOffset % 64
	value := a.words[wordIndex] >> shift
	if shift+bitWidth > 64 && int(wordIndex+1) < len(a.words) {
		value |= a.words[wordIndex+1] << (64 - shift)
	}
	if bitWidth >= 64 {
		return value
	}
	return value & ((uint64(1) << bitWidth) - 1)
}

func (a FixedLengthArray) Set(bitOffset, bitWidth, value uint64) {
	if bitWidth == 0 {
		return
	}
	wordIndex := bitOffset / 64
	shift := bitOffset % 64
	mask := uint64(^uint64(0))
	if bitWidth < 64 {
		mask = (uint64(1) << bitWidth) - 1
	}
	value &= mask
	a.words[wordIndex] &^= mask << shift
	a.words[wordIndex] |= value << shift
	if shift+bitWidth > 64 {
		highBits := shift + bitWidth - 64
		highMask := (uint64(1) << highBits) - 1
		a.words[wordIndex+1] &^= highMask
		a.words[wordIndex+1] |= value >> (64 - shift)
	}
}

func (a FixedLengthArray) Words() []uint64 {
	out := make([]uint64, len(a.words))
	copy(out, a.words)
	return out
}
