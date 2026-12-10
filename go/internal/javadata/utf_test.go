// SPDX-License-Identifier: Apache-2.0

package javadata

import (
	"bytes"
	"encoding/hex"
	"testing"
)

func TestWriteUTFMatchesJavaModifiedUTF(t *testing.T) {
	tests := []struct {
		name string
		text string
		hex  string
	}{
		{"ascii", "Movie", "00054d6f766965"},
		{"nul", "\x00", "0002c080"},
		{"latin", "é", "0002c3a9"},
		{"supplementary", "😀", "0006eda0bdedb880"},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			var buf bytes.Buffer
			if err := WriteUTF(&buf, tt.text); err != nil {
				t.Fatalf("WriteUTF() error = %v", err)
			}
			if got := hex.EncodeToString(buf.Bytes()); got != tt.hex {
				t.Fatalf("WriteUTF() = %s, want %s", got, tt.hex)
			}
			got, err := ReadUTF(bytes.NewReader(buf.Bytes()))
			if err != nil {
				t.Fatalf("ReadUTF() error = %v", err)
			}
			if got != tt.text {
				t.Fatalf("ReadUTF() = %q, want %q", got, tt.text)
			}
		})
	}
}
