// SPDX-License-Identifier: Apache-2.0

package encoding

import "testing"

func TestHashCodesMatchJavaFixtures(t *testing.T) {
	tests := []struct {
		name string
		got  int32
		want int32
	}{
		{"HashBytes(Movie)", HashBytes([]byte("Movie")), 1703479209},
		{"HashString(Movie)", HashString("Movie"), 1703479209},
		{"HashString(e-acute)", HashString("é"), 1162466540},
		{"HashInt(12345)", HashInt(12345), 1521615624},
		{"HashLong(1234567890123)", HashLong(1234567890123), -1187240199},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			if tt.got != tt.want {
				t.Fatalf("%s = %d, want %d", tt.name, tt.got, tt.want)
			}
		})
	}
}

func TestHashTableSizeMatchesJavaFixtures(t *testing.T) {
	tests := []struct {
		elements int
		want     int
	}{
		{0, 1},
		{3, 4},
		{100, 256},
	}
	for _, tt := range tests {
		got, err := HashTableSize(tt.elements)
		if err != nil {
			t.Fatalf("HashTableSize(%d) error = %v", tt.elements, err)
		}
		if got != tt.want {
			t.Fatalf("HashTableSize(%d) = %d, want %d", tt.elements, got, tt.want)
		}
	}
}
