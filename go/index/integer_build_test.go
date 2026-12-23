// SPDX-License-Identifier: Apache-2.0

package index

import (
	"slices"
	"testing"
)

func TestUniqueIntegerBuildMatchesGeneralPath(t *testing.T) {
	// Includes a null, which Hollow hashes as the minimum integer.
	engine := nullableKeyEngine(t)
	for _, field := range []string{"i", "l"} {
		idx, err := NewUniqueKey(engine, "K", field)
		if err != nil {
			t.Fatal(err)
		}
		got := idx.state.Load()
		want := *got
		want.slots = newFixedArray(got.size, got.slots.width)
		for ordinal := range got.root.Ordinals() {
			hash, err := want.recordHash(ordinal)
			if err != nil {
				t.Fatal(err)
			}
			want.insert(hash, ordinal)
		}
		if !slices.Equal(got.slots.words, want.slots.words) {
			t.Fatalf("specialized and general builds differ for %s", field)
		}
	}
}
