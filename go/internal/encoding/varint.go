package encoding

import (
	"errors"
	"fmt"
	"io"
)

var ErrNullVarInt = errors.New("hollow varint null marker")

func WriteVInt(w io.ByteWriter, value int32) error {
	u := uint32(value)
	if value > 0x0fffffff || value < 0 {
		if err := w.WriteByte(0x80 | byte(u>>28)); err != nil {
			return err
		}
	}
	if value > 0x1fffff || value < 0 {
		if err := w.WriteByte(0x80 | byte((u>>21)&0x7f)); err != nil {
			return err
		}
	}
	if value > 0x3fff || value < 0 {
		if err := w.WriteByte(0x80 | byte((u>>14)&0x7f)); err != nil {
			return err
		}
	}
	if value > 0x7f || value < 0 {
		if err := w.WriteByte(0x80 | byte((u>>7)&0x7f)); err != nil {
			return err
		}
	}
	return w.WriteByte(byte(u & 0x7f))
}

func ReadVInt(r io.ByteReader) (int32, error) {
	b, err := r.ReadByte()
	if err != nil {
		return 0, err
	}
	if b == 0x80 {
		return 0, ErrNullVarInt
	}

	value := int32(b & 0x7f)
	for i := 0; b&0x80 != 0; i++ {
		if i >= 4 {
			return 0, fmt.Errorf("hollow vint exceeds 5 bytes")
		}
		b, err = r.ReadByte()
		if err != nil {
			return 0, err
		}
		value <<= 7
		value |= int32(b & 0x7f)
	}
	return value, nil
}

func WriteVLong(w io.ByteWriter, value int64) error {
	u := uint64(value)
	if value < 0 {
		if err := w.WriteByte(0x81); err != nil {
			return err
		}
	}
	thresholds := []struct {
		limit uint64
		shift uint
	}{
		{0x00ffffffffffffff, 56},
		{0x0001ffffffffffff, 49},
		{0x000003ffffffffff, 42},
		{0x00000007ffffffff, 35},
		{0x000000000fffffff, 28},
		{0x00000000001fffff, 21},
		{0x0000000000003fff, 14},
		{0x000000000000007f, 7},
	}
	for _, t := range thresholds {
		if uint64(value) > t.limit || value < 0 {
			if err := w.WriteByte(0x80 | byte((u>>t.shift)&0x7f)); err != nil {
				return err
			}
		}
	}
	return w.WriteByte(byte(u & 0x7f))
}

func ReadVLong(r io.ByteReader) (int64, error) {
	b, err := r.ReadByte()
	if err != nil {
		return 0, err
	}
	if b == 0x80 {
		return 0, ErrNullVarInt
	}

	value := int64(b & 0x7f)
	for i := 0; b&0x80 != 0; i++ {
		if i >= 9 {
			return 0, fmt.Errorf("hollow vlong exceeds 10 bytes")
		}
		b, err = r.ReadByte()
		if err != nil {
			return 0, err
		}
		value <<= 7
		value |= int64(b & 0x7f)
	}
	return value, nil
}

func SizeOfVInt(value int32) int {
	switch {
	case value < 0:
		return 5
	case value < 0x80:
		return 1
	case value < 0x4000:
		return 2
	case value < 0x200000:
		return 3
	case value < 0x10000000:
		return 4
	default:
		return 5
	}
}
