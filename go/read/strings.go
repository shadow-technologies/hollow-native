// SPDX-License-Identifier: Apache-2.0

package read

import (
	"encoding/binary"
	"unicode/utf16"
	"unicode/utf8"
)

// Hollow stores a string as one variable-length int per UTF-16 code unit.
// ASCII text is therefore stored byte for byte.

// decodeHollowString converts stored string bytes to a Go string. ok is
// false for malformed data.
func decodeHollowString(data []byte) (string, bool) {
	if isASCII(data) {
		return string(data), true
	}
	var stack [256]byte
	buf, ok := appendHollowString(stack[:0], data)
	if !ok {
		return "", false
	}
	return string(buf), true
}

// appendHollowString appends the UTF-8 encoding of stored string bytes.
func appendHollowString(dst, data []byte) ([]byte, bool) {
	if isASCII(data) {
		return append(dst, data...), true
	}
	for i := 0; i < len(data); {
		unit, n, ok := readUnit(data[i:])
		if !ok {
			return dst, false
		}
		i += n
		r := rune(unit)
		if utf16.IsSurrogate(r) {
			r = utf8.RuneError
			if unit < 0xdc00 && i < len(data) {
				if low, m, ok := readUnit(data[i:]); ok && low >= 0xdc00 && low <= 0xdfff {
					r = utf16.DecodeRune(rune(unit), rune(low))
					i += m
				}
			}
		}
		dst = utf8.AppendRune(dst, r)
	}
	return dst, true
}

// readUnit decodes one variable-length UTF-16 code unit.
func readUnit(data []byte) (uint32, int, bool) {
	var v uint32
	for i := 0; i < len(data) && v <= 0xffff; i++ {
		b := data[i]
		v = v<<7 | uint32(b&0x7f)
		if b&0x80 == 0 {
			return v, i + 1, v <= 0xffff
		}
	}
	return 0, 0, false
}

func isASCII(data []byte) bool {
	for len(data) >= 8 {
		if binary.LittleEndian.Uint64(data)&0x8080808080808080 != 0 {
			return false
		}
		data = data[8:]
	}
	for _, b := range data {
		if b >= 0x80 {
			return false
		}
	}
	return true
}
