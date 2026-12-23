// SPDX-License-Identifier: Apache-2.0

package read

import (
	"iter"
	"math"
	"math/bits"
)

// isPopulated reports whether ordinal's bit is set; out-of-range ordinals,
// negative ones included, are not populated.
func isPopulated(words []uint64, ordinal int32) bool {
	w := uint(ordinal) >> 6
	return w < uint(len(words)) && words[w]>>(uint(ordinal)&63)&1 != 0
}

// OrdinalSet is a read-only set of ordinals, as a bit set: bit o%64 of
// word o/64 is set when ordinal o is in the set. It is the type of the
// ordinal sets the producer (producer.ReadState) and the consumer
// (consumer.VersionHold) report; a type state's Populated words are one.
type OrdinalSet []uint64

// Contains reports whether ordinal is in the set.
func (s OrdinalSet) Contains(ordinal int32) bool {
	w := int(ordinal >> 6)
	return ordinal >= 0 && w < len(s) && s[w]&(1<<(uint(ordinal)&63)) != 0
}

// Len returns the number of ordinals in the set.
func (s OrdinalSet) Len() int { return populatedCount(s) }

// All yields the ordinals in ascending order.
func (s OrdinalSet) All() iter.Seq[int32] { return populatedOrdinals(s) }

// PopulatedOrdinals iterates the ordinals set in a populated-ordinals bit
// set (such as ObjectState.Populated) in ascending order.
func PopulatedOrdinals(words []uint64) iter.Seq[int32] { return populatedOrdinals(words) }

// populatedOrdinals iterates the set bits of words in ascending order.
func populatedOrdinals(words []uint64) iter.Seq[int32] {
	return func(yield func(int32) bool) {
		for w, word := range words {
			for word != 0 {
				bit := bits.TrailingZeros64(word)
				if !yield(int32(w<<6 + bit)) {
					return
				}
				word &= word - 1
			}
		}
	}
}

// populatedCount returns the number of set bits.
func populatedCount(words []uint64) int {
	n := 0
	for _, w := range words {
		n += bits.OnesCount64(w)
	}
	return n
}

// lastPopulated returns the highest ordinal set in words, or -1 if empty.
func lastPopulated(words []uint64) int32 {
	for i := len(words) - 1; i >= 0; i-- {
		if words[i] != 0 {
			return int32(i*64 + bits.Len64(words[i]) - 1)
		}
	}
	return -1
}

// trimPopulated clears every bit above maxOrdinal and drops trailing words
// that are no longer needed.
func trimPopulated(words []uint64, maxOrdinal int32) []uint64 {
	if maxOrdinal < 0 {
		return words[:0]
	}
	need := int(maxOrdinal>>6) + 1
	if len(words) > need {
		words = words[:need]
	}
	if len(words) == need {
		if keep := uint(maxOrdinal&63) + 1; keep < 64 {
			words[need-1] &= 1<<keep - 1
		}
	}
	return words
}

// checkShardBounds verifies that every populated ordinal falls inside the
// data of its shard, so reads of populated records never leave the arrays.
func checkShardBounds(words []uint64, shardMaxOrdinals []int32) error {
	mask := int32(len(shardMaxOrdinals) - 1)
	shift := uint(bits.TrailingZeros32(uint32(len(shardMaxOrdinals))))
	// Every ordinal up to the smallest shard limit is in bounds; only the
	// bits above it need checking one by one.
	safe := int64(math.MaxInt32)
	for i, m := range shardMaxOrdinals {
		last := int64(m)<<shift | int64(i)
		// Joining all shards must still leave room for the exclusive end.
		if last >= math.MaxInt32 {
			return corruptf("shard %d reaches ordinal %d out of range", i, last)
		}
		safe = min(safe, last)
	}
	first := 0
	if safe >= 0 {
		first = int(safe >> 6)
	}
	for w := first; w < len(words); w++ {
		word := words[w]
		for word != 0 {
			ordinal := int32(w<<6 + bits.TrailingZeros64(word))
			word &= word - 1
			if int64(ordinal) > safe && ordinal>>shift > shardMaxOrdinals[ordinal&mask] {
				return corruptf("populated ordinal %d has no record data", ordinal)
			}
		}
	}
	return nil
}

// shardShift returns log2(numShards).
func shardShift(numShards int) uint { return uint(bits.TrailingZeros(uint(numShards))) }
