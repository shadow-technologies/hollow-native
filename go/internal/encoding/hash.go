// SPDX-License-Identifier: Apache-2.0

package encoding

import (
	"bytes"
	"fmt"
	"math/bits"
	"unicode/utf16"
)

const murmurHashSeed uint32 = 0xeab524b9

func HashBytes(data []byte) int32 {
	const c1 uint32 = 0xcc9e2d51
	const c2 uint32 = 0x1b873593

	h1 := murmurHashSeed
	roundedEnd := len(data) &^ 3
	for i := 0; i < roundedEnd; i += 4 {
		k1 := uint32(data[i]) | uint32(data[i+1])<<8 | uint32(data[i+2])<<16 | uint32(data[i+3])<<24
		k1 *= c1
		k1 = bits.RotateLeft32(k1, 15)
		k1 *= c2

		h1 ^= k1
		h1 = bits.RotateLeft32(h1, 13)
		h1 = h1*5 + 0xe6546b64
	}

	var k1 uint32
	switch len(data) & 3 {
	case 3:
		k1 = uint32(data[roundedEnd+2]) << 16
		fallthrough
	case 2:
		k1 |= uint32(data[roundedEnd+1]) << 8
		fallthrough
	case 1:
		k1 |= uint32(data[roundedEnd])
		k1 *= c1
		k1 = bits.RotateLeft32(k1, 15)
		k1 *= c2
		h1 ^= k1
	}

	h1 ^= uint32(len(data))
	h1 ^= h1 >> 16
	h1 *= 0x85ebca6b
	h1 ^= h1 >> 13
	h1 *= 0xc2b2ae35
	h1 ^= h1 >> 16
	return int32(h1)
}

func HashString(s string) int32 {
	if s == "" {
		return HashBytes(nil)
	}
	units := utf16.Encode([]rune(s))
	ascii := true
	for _, u := range units {
		if u > 0x7f {
			ascii = false
			break
		}
	}
	if ascii {
		data := make([]byte, len(units))
		for i, u := range units {
			data[i] = byte(u & 0x7f)
		}
		return HashBytes(data)
	}
	var buf bytes.Buffer
	for _, u := range units {
		_ = WriteVInt(&buf, int32(u))
	}
	return HashBytes(buf.Bytes())
}

func HashInt(key int32) int32 {
	u := uint32(key)
	u = ^u + (u << 15)
	u ^= u >> 12
	u += u << 2
	u ^= u >> 4
	u *= 2057
	u ^= u >> 16
	return int32(u)
}

func HashLong(key int64) int32 {
	u := uint64(key)
	u = ^u + (u << 18)
	u ^= u >> 31
	u *= 21
	u ^= u >> 11
	u += u << 6
	u ^= u >> 22
	return int32(u)
}

func HashTableSize(numElements int) (int, error) {
	const maxHashTableSize = int((int64(1) << 30) * 7 / 10)
	if numElements < 0 {
		return 0, fmt.Errorf("cannot be negative; numElements=%d", numElements)
	}
	if numElements > maxHashTableSize {
		return 0, fmt.Errorf("exceeds maximum number of buckets; numElements=%d", numElements)
	}
	if numElements == 0 {
		return 1, nil
	}
	if numElements < 3 {
		return numElements * 2, nil
	}
	sizeAfterLoadFactor := numElements * 10 / 7
	return 1 << bits.Len(uint(sizeAfterLoadFactor-1)), nil
}
