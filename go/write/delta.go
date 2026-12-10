// SPDX-License-Identifier: Apache-2.0

package write

import "math/bits"

// deltaSpec describes the delta (or reverse delta) of one type: the ordinals
// it removes and adds, where the added records' bytes come from, and the
// write plan whose widths fit both the origin and the destination state.
type deltaSpec struct {
	plan    *writePlan
	records *ordinalMap // holds the added records
	added   *bitSet
	removed *bitSet
}

// newDeltaSpec returns the spec of the transition from one populated set to
// another over the same ordinal map.
func newDeltaSpec(plan *writePlan, records *ordinalMap, from, to *bitSet) *deltaSpec {
	return &deltaSpec{plan: plan, records: records, added: andNot(to, from), removed: andNot(from, to)}
}

// andNot returns a &^ b.
func andNot(a, b *bitSet) *bitSet {
	out := &bitSet{words: make([]uint64, len(a.words))}
	for i, w := range a.words {
		out.words[i] = w &^ b.wordAt(i)
	}
	return out
}

// forEachInShard calls fn for the members of s in a shard, ascending.
func forEachInShard(s *bitSet, numShards, shard int32, fn func(ordinal int32)) {
	if numShards > 64 {
		// At most one ordinal of the shard per word.
		mask, bit := numShards-1, uint(shard&63)
		for wi, w := range s.words {
			ordinal := int32(wi*64) + int32(bit)
			if ordinal&mask == shard && w&(1<<bit) != 0 {
				fn(ordinal)
			}
		}
		return
	}
	// Bits of the shard within a word: every numShards-th bit from shard.
	var shardBits uint64
	for b := uint64(shard); b < 64; b += uint64(numShards) {
		shardBits |= 1 << b
	}
	for wi, w := range s.words {
		w &= shardBits
		for w != 0 {
			fn(int32(wi*64 + bits.TrailingZeros64(w)))
			w &= w - 1
		}
	}
}

// gapEncode returns the members of s in a shard as the VarInt differences
// between consecutive shard ordinals, and their count.
func gapEncode(s *bitSet, numShards, shard int32) ([]byte, int) {
	var out []byte
	shift := uint(bits.TrailingZeros32(uint32(numShards)))
	previous, count := int32(0), 0
	forEachInShard(s, numShards, shard, func(ordinal int32) {
		shardOrdinal := ordinal >> shift
		out = appendVarInt(out, shardOrdinal-previous)
		previous = shardOrdinal
		count++
	})
	return out, count
}

// shardOrdinals returns the gap-encoded removals and additions of a shard
// and the number of additions.
func (d *deltaSpec) shardOrdinals(shard int32) (removed, added []byte, addedCount int) {
	removed, _ = gapEncode(d.removed, d.plan.numShards, shard)
	added, addedCount = gapEncode(d.added, d.plan.numShards, shard)
	return removed, added, addedCount
}

func (d *deltaSpec) forEachAdded(shard int32, fn func(ordinal int32)) {
	forEachInShard(d.added, d.plan.numShards, shard, fn)
}
