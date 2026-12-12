// SPDX-License-Identifier: Apache-2.0

package validation

import (
	"cmp"
	"math"
	"slices"
	"unicode/utf16"
)

// javaHashMapOrder returns the positions of keys put into a Java HashMap
// (new HashMap<>()) in the order given, each a distinct key with Java hash
// code hashes[i], in the order the map iterates them: by bucket of the
// spread hash in the final table, then in insertion order.
//
// It follows the table's growth: doubling when the map holds more than
// three quarters of its buckets, and also, while the table has fewer than
// 64 buckets, when a bucket reaches nine entries (where Java resizes rather
// than turn the bucket into a tree). A bucket of nine entries or more in a
// table of 64 buckets or more is a tree in Java, iterated in another order,
// which this does not reproduce.
func javaHashMapOrder(hashes []int32) []int {
	spread := func(h int32) uint32 { u := uint32(h); return u ^ u>>16 }
	capacity := uint32(16)
	counts := make([]int, capacity)
	resize := func(n int) {
		capacity *= 2
		counts = make([]int, capacity)
		for _, h := range hashes[:n] {
			counts[spread(h)&(capacity-1)]++
		}
	}
	for i, h := range hashes {
		b := spread(h) & (capacity - 1)
		counts[b]++
		if counts[b] >= 9 && capacity < 64 {
			resize(i + 1)
		}
		if uint32(i+1) > capacity/4*3 {
			resize(i + 1)
		}
	}
	order := make([]int, len(hashes))
	for i := range order {
		order[i] = i
	}
	slices.SortStableFunc(order, func(a, b int) int {
		return cmp.Compare(spread(hashes[a])&(capacity-1), spread(hashes[b])&(capacity-1))
	})
	return order
}

// javaListHash is Java's List.hashCode of a key's values as Java boxes
// them (Arrays.asList of HollowPrimaryKeyIndex.getRecordKey): nil for null,
// int32 for an INT or a reference's ordinal, and so on. A []byte is a
// byte[] in Java, whose hash code is its identity: it counts as 0 here.
func javaListHash(key []any) int32 {
	h := int32(1)
	for _, v := range key {
		h = 31*h + javaHashCode(v)
	}
	return h
}

func javaHashCode(v any) int32 {
	switch x := v.(type) {
	case int32:
		return x
	case int64:
		return int32(x ^ int64(uint64(x)>>32))
	case bool:
		if x {
			return 1231
		}
		return 1237
	case float32:
		if x != x {
			return 0x7fc00000
		}
		return int32(math.Float32bits(x))
	case float64:
		bits := math.Float64bits(x)
		if x != x {
			bits = 0x7ff8000000000000
		}
		return int32(bits ^ bits>>32)
	case string:
		// Java's String.hashCode, over UTF-16 code units.
		var h int32
		for _, r := range x {
			if r >= 0x10000 {
				hi, lo := utf16.EncodeRune(r)
				h = 31*h + hi
				h = 31*h + lo
				continue
			}
			h = 31*h + r
		}
		return h
	}
	return 0
}
