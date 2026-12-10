// SPDX-License-Identifier: Apache-2.0

package read

import (
	"testing"
	"unicode/utf16"
)

// encodeHollowString encodes s the way Java Hollow does: one variable-length
// int per UTF-16 code unit.
func encodeHollowString(units []uint16) []byte {
	var out []byte
	for _, u := range units {
		switch {
		case u < 1<<7:
			out = append(out, byte(u))
		case u < 1<<14:
			out = append(out, 0x80|byte(u>>7), byte(u&0x7f))
		default:
			out = append(out, 0x80|byte(u>>14), 0x80|byte(u>>7&0x7f), byte(u&0x7f))
		}
	}
	return out
}

func TestDecodeHollowString(t *testing.T) {
	for _, tc := range []struct {
		name  string
		units []uint16
		want  string
	}{
		{"empty", nil, ""},
		{"ascii", utf16.Encode([]rune("hello \"x\"")), "hello \"x\""},
		{"two-byte", utf16.Encode([]rune("é ñ")), "é ñ"},
		{"three-byte", utf16.Encode([]rune("€ 日本")), "€ 日本"},
		{"surrogate pair", utf16.Encode([]rune("a😀b")), "a😀b"},
		{"unpaired high surrogate", []uint16{'a', 0xd83d, 'b'}, "a�b"},
		{"unpaired low surrogate", []uint16{0xde00}, "�"},
		{"trailing high surrogate", []uint16{0xd83d}, "�"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			data := encodeHollowString(tc.units)
			got, ok := decodeHollowString(data)
			if !ok || got != tc.want {
				t.Fatalf("decode = %q/%v, want %q", got, ok, tc.want)
			}
			appended, ok := appendHollowString([]byte("x"), data)
			if !ok || string(appended) != "x"+tc.want {
				t.Fatalf("append = %q/%v, want %q", appended, ok, "x"+tc.want)
			}
		})
	}
}

func TestDecodeHollowStringRejectsMalformed(t *testing.T) {
	for _, data := range [][]byte{
		{0x80},             // continuation without end
		{0xff, 0xff, 0x7f}, // code unit above 0xffff
		{'a', 0x81},
	} {
		if got, ok := decodeHollowString(data); ok {
			t.Errorf("decode(%x) = %q, want failure", data, got)
		}
	}
}

func BenchmarkDecodeHollowString(b *testing.B) {
	ascii := []byte("The quick brown fox jumps over the lazy dog")
	mixed := encodeHollowString(utf16.Encode([]rune("Größe 日本 😀 naïve")))
	b.Run("ascii", func(b *testing.B) {
		for range b.N {
			decodeHollowString(ascii)
		}
	})
	b.Run("mixed", func(b *testing.B) {
		for range b.N {
			decodeHollowString(mixed)
		}
	})
}
