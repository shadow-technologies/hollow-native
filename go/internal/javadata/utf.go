// SPDX-License-Identifier: Apache-2.0

package javadata

import (
	"encoding/binary"
	"fmt"
	"io"
	"unicode/utf16"
)

func WriteUTF(w io.Writer, s string) error {
	units := utf16.Encode([]rune(s))
	encoded := make([]byte, 0, len(s))
	for _, u := range units {
		switch {
		case u >= 0x0001 && u <= 0x007f:
			encoded = append(encoded, byte(u))
		case u <= 0x07ff:
			encoded = append(encoded, 0xc0|byte(u>>6), 0x80|byte(u&0x3f))
		default:
			encoded = append(encoded, 0xe0|byte(u>>12), 0x80|byte((u>>6)&0x3f), 0x80|byte(u&0x3f))
		}
	}
	if len(encoded) > 0xffff {
		return fmt.Errorf("java modified utf length %d exceeds 65535", len(encoded))
	}
	var prefix [2]byte
	binary.BigEndian.PutUint16(prefix[:], uint16(len(encoded)))
	if _, err := w.Write(prefix[:]); err != nil {
		return err
	}
	_, err := w.Write(encoded)
	return err
}

func ReadUTF(r io.Reader) (string, error) {
	var prefix [2]byte
	if _, err := io.ReadFull(r, prefix[:]); err != nil {
		return "", err
	}
	n := int(binary.BigEndian.Uint16(prefix[:]))
	data := make([]byte, n)
	if _, err := io.ReadFull(r, data); err != nil {
		return "", err
	}

	units := make([]uint16, 0, n)
	for i := 0; i < len(data); {
		b := data[i]
		switch {
		case b>>7 == 0:
			if b == 0 {
				return "", fmt.Errorf("invalid zero byte in java modified utf")
			}
			units = append(units, uint16(b))
			i++
		case b>>5 == 0x6:
			if i+1 >= len(data) || data[i+1]&0xc0 != 0x80 {
				return "", fmt.Errorf("invalid two-byte java modified utf sequence")
			}
			u := (uint16(b&0x1f) << 6) | uint16(data[i+1]&0x3f)
			units = append(units, u)
			i += 2
		case b>>4 == 0xe:
			if i+2 >= len(data) || data[i+1]&0xc0 != 0x80 || data[i+2]&0xc0 != 0x80 {
				return "", fmt.Errorf("invalid three-byte java modified utf sequence")
			}
			u := (uint16(b&0x0f) << 12) | (uint16(data[i+1]&0x3f) << 6) | uint16(data[i+2]&0x3f)
			units = append(units, u)
			i += 3
		default:
			return "", fmt.Errorf("invalid java modified utf leading byte 0x%02x", b)
		}
	}

	return string(utf16.Decode(units)), nil
}
