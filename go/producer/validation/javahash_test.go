// SPDX-License-Identifier: Apache-2.0

package validation

import (
	"slices"
	"testing"
)

// Java's List.hashCode of boxed key values, which orders the keys the
// incremental duplicate check lists: values from Java's specification.
func TestJavaListHash(t *testing.T) {
	for _, c := range []struct {
		key  []any
		want int32
	}{
		{[]any{int32(1)}, 32},
		{[]any{int64(1) << 32}, 31 + 1},
		{[]any{int64(-1)}, 31},
		{[]any{true}, 31 + 1231},
		{[]any{false}, 31 + 1237},
		{[]any{float32(1)}, 31 + 1065353216},
		{[]any{float64(1)}, 31 + 1072693248},
		{[]any{"hello"}, 31 + 99162322},
		{[]any{"\U0001F600"}, 31 + (0xD83D*31 + 0xDE00)},
		{[]any{nil, int32(3)}, 31*31 + 3},
	} {
		if got := javaListHash(c.key); got != c.want {
			t.Errorf("javaListHash(%v) = %d, want %d", c.key, got, c.want)
		}
	}
}

// The iteration order of a HashMap: by bucket, then insertion order; the
// table doubles past three quarters full, and below 64 buckets when a
// bucket reaches nine entries.
func TestJavaHashMapOrder(t *testing.T) {
	for _, c := range []struct {
		hashes []int32
		want   []int
	}{
		{[]int32{17, 3}, []int{0, 1}},                                            // buckets 1, 3
		{[]int32{17, 3, 1}, []int{0, 2, 1}},                                      // 17 and 1 share bucket 1
		{[]int32{0, 16, 32, 48, 64, 80, 96, 112}, []int{0, 1, 2, 3, 4, 5, 6, 7}}, // eight in bucket 0
		{[]int32{0, 16, 32, 48, 64, 80, 96, 112, 128}, []int{0, 2, 4, 6, 8, 1, 3, 5, 7}},
		{[]int32{1<<16 | 2, 1}, []int{1, 0}}, // the high half is spread: bucket 3 after 1
	} {
		if got := javaHashMapOrder(c.hashes); !slices.Equal(got, c.want) {
			t.Errorf("javaHashMapOrder(%v) = %v, want %v", c.hashes, got, c.want)
		}
	}
	// Thirteen keys outgrow 16 buckets: 16 moves from bucket 0 to 16.
	hashes := []int32{16, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11}
	if got, want := javaHashMapOrder(hashes), []int{1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 0}; !slices.Equal(got, want) {
		t.Errorf("after growing to 32 buckets: %v, want %v", got, want)
	}
}
