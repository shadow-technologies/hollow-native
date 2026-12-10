// SPDX-License-Identifier: Apache-2.0

package encoding

import (
	"bytes"
	"encoding/hex"
	"testing"
)

func TestVIntEncodingMatchesJavaBoundaries(t *testing.T) {
	tests := []struct {
		name  string
		value int32
		hex   string
	}{
		{"zero", 0, "00"},
		{"one-byte-max", 0x7f, "7f"},
		{"two-byte-min", 0x80, "8100"},
		{"two-byte-max", 0x3fff, "ff7f"},
		{"three-byte-min", 0x4000, "818000"},
		{"four-byte-min", 0x200000, "81808000"},
		{"five-byte-min", 0x10000000, "8180808000"},
		{"negative-one", -1, "8fffffff7f"},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			var buf bytes.Buffer
			if err := WriteVInt(&buf, tt.value); err != nil {
				t.Fatalf("WriteVInt() error = %v", err)
			}
			if got := hex.EncodeToString(buf.Bytes()); got != tt.hex {
				t.Fatalf("WriteVInt() = %s, want %s", got, tt.hex)
			}
			got, err := ReadVInt(bytes.NewReader(buf.Bytes()))
			if err != nil {
				t.Fatalf("ReadVInt() error = %v", err)
			}
			if got != tt.value {
				t.Fatalf("ReadVInt() = %d, want %d", got, tt.value)
			}
		})
	}
}

func TestVLongEncodingMatchesJavaBoundaries(t *testing.T) {
	tests := []struct {
		name  string
		value int64
		hex   string
	}{
		{"zero", 0, "00"},
		{"one-byte-max", 0x7f, "7f"},
		{"two-byte-min", 0x80, "8100"},
		{"nine-byte-min", 0x0100000000000000, "818080808080808000"},
		{"negative-one", -1, "81ffffffffffffffff7f"},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			var buf bytes.Buffer
			if err := WriteVLong(&buf, tt.value); err != nil {
				t.Fatalf("WriteVLong() error = %v", err)
			}
			if got := hex.EncodeToString(buf.Bytes()); got != tt.hex {
				t.Fatalf("WriteVLong() = %s, want %s", got, tt.hex)
			}
			got, err := ReadVLong(bytes.NewReader(buf.Bytes()))
			if err != nil {
				t.Fatalf("ReadVLong() error = %v", err)
			}
			if got != tt.value {
				t.Fatalf("ReadVLong() = %d, want %d", got, tt.value)
			}
		})
	}
}

func TestReadVIntRejectsNullMarker(t *testing.T) {
	if _, err := ReadVInt(bytes.NewReader([]byte{0x80})); err != ErrNullVarInt {
		t.Fatalf("ReadVInt() error = %v, want %v", err, ErrNullVarInt)
	}
}
