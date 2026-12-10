// SPDX-License-Identifier: Apache-2.0

package read

import "math/bits"

// Java Hollow changes a type's shard count when a delta arrives with a
// different one (HollowTypeReshardingStrategy) and then applies the delta
// shard by shard. These functions redistribute a state's records over n
// shards by copying them record by record; reads are unchanged.

// reshardMaxOrdinals returns, for each of n new shards, the highest shard
// ordinal needed to hold every record of the old shards.
func reshardMaxOrdinals(oldMax []int32, n int) []int32 {
	oldN := len(oldMax)
	oldShift := shardShift(oldN)
	globalMax := int64(-1)
	for s, m := range oldMax {
		if m >= 0 {
			globalMax = max(globalMax, int64(m)<<oldShift|int64(s))
		}
	}
	shift := shardShift(n)
	out := make([]int32, n)
	for s := range out {
		out[s] = -1
		if globalMax >= int64(s) {
			out[s] = int32((globalMax - int64(s)) >> shift)
		}
	}
	return out
}

// oldLocation maps new shard s, shard ordinal o (of n shards) to its old
// shard and shard ordinal, or ok=false when the old shards do not hold it.
func oldLocation(s int, o int32, n int, oldMax []int32) (int, int32, bool) {
	g := int64(o)<<shardShift(n) | int64(s)
	oldS := int(g & int64(len(oldMax)-1))
	oldO := int32(g >> shardShift(len(oldMax)))
	return oldS, oldO, oldO <= oldMax[oldS]
}

// reshardObjects redistributes an object state's records over n shards.
// Field widths become the widest of the old shards'.
func reshardObjects(st *ObjectState, n int) []ObjectShard {
	old := st.Shards
	oldMax := make([]int32, len(old))
	for i := range old {
		oldMax[i] = old[i].MaxOrdinal
	}
	newMax := reshardMaxOrdinals(oldMax, n)
	nf := len(old[0].fields)
	widths := make([]uint64, nf)
	for i := range old {
		for f := range widths {
			widths[f] = max(widths[f], old[i].fields[f].bits)
		}
	}
	out := make([]ObjectShard, n)
	for s := range out {
		// Size each variable-length field, then copy.
		totals := make([]uint64, nf)
		for o := int32(0); o <= newMax[s]; o++ {
			if os, oo, ok := oldLocation(s, o, n, oldMax); ok {
				for f := range totals {
					if old[os].fields[f].isVar {
						totals[f] += old[os].varEnd(oo, f) - old[os].varStart(oo, f)
					}
				}
			}
		}
		layout := make([]fieldLayout, nf)
		varData := make([][]byte, nf)
		var offset uint64
		for f := range layout {
			w := widths[f]
			isVar := old[0].fields[f].isVar
			if isVar {
				w = max(w, uint64(bits.Len64(totals[f]))+1)
				varData[f] = make([]byte, totals[f])
			}
			layout[f] = makeFieldLayout(isVar, offset, w)
			offset += w
		}
		b := objectBuilder{
			out:     shardFromLayout(newMax[s], layout, offset, newPackedArray(offset*uint64(newMax[s]+1)), varData),
			written: make([]uint64, nf),
		}
		maps := make([]recordMap, len(old))
		for i := range old {
			maps[i] = newRecordMap(old[i].fields, layout)
		}
		for o := int32(0); o <= newMax[s]; o++ {
			if os, oo, ok := oldLocation(s, o, n, oldMax); ok {
				b.copyRecord(&old[os], &maps[os], oo, o)
			} else {
				b.writeEmpty(o)
			}
		}
		out[s] = b.out
	}
	return out
}

// reshardColls redistributes list, set or map shards over n shards. Widths
// become the widest of the old shards'.
func reshardColls(old []collShard, n int) []collShard {
	oldMax := make([]int32, len(old))
	var sizeBits, keyBits, valueBits, ptrBits uint64
	for i := range old {
		oldMax[i] = old[i].maxOrdinal
		sizeBits = max(sizeBits, old[i].sizeBits)
		keyBits = max(keyBits, old[i].keyBits)
		valueBits = max(valueBits, old[i].unitBits-old[i].keyBits)
		ptrBits = max(ptrBits, old[i].ptrBits)
	}
	newMax := reshardMaxOrdinals(oldMax, n)
	out := make([]collShard, n)
	for s := range out {
		var total uint64
		for o := int32(0); o <= newMax[s]; o++ {
			if os, oo, ok := oldLocation(s, o, n, oldMax); ok {
				total += old[os].end(oo) - old[os].start(oo)
			}
		}
		c := collShard{
			maxOrdinal: newMax[s],
			ptrBits:    max(ptrBits, uint64(bits.Len64(total))),
			sizeBits:   sizeBits,
			unitBits:   keyBits + valueBits,
			keyBits:    keyBits,
			totalUnits: int64(total),
		}
		c.headers = newPackedArray(c.headerBits() * uint64(c.maxOrdinal+1))
		c.units = newPackedArray(c.unitBits * total)
		b := collBuilder{out: &c}
		for o := int32(0); o <= newMax[s]; o++ {
			os, oo, ok := oldLocation(s, o, n, oldMax)
			if !ok {
				b.writeHeader(o, 0)
				continue
			}
			b.copyRecord(&old[os], oo, o)
		}
		out[s] = c
	}
	return out
}
