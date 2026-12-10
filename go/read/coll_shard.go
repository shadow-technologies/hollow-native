// SPDX-License-Identifier: Apache-2.0

package read

import "github.com/shadow-technologies/hollow-native/go/schema"

// collShard is the layout lists, sets and maps share, used to load, apply
// deltas to and reshard them with one implementation. Every shard ordinal has
// a header of ptrBits (end pointer into the units) followed by sizeBits (the
// element count; sets and maps only). Units are list elements, set buckets or
// map entries.
type collShard struct {
	maxOrdinal int32
	ptrBits    uint64
	sizeBits   uint64
	unitBits   uint64
	// keyBits is the width of the part of a unit that marks an empty bucket
	// when all ones: 0 for lists, the whole unit for sets, the key for maps.
	keyBits    uint64
	totalUnits int64
	headers    PackedArray
	units      PackedArray
}

func (c *collShard) headerBits() uint64 { return c.ptrBits + c.sizeBits }

// end returns the end unit of shard ordinal o.
func (c *collShard) end(o int32) uint64 {
	return c.headers.get(uint64(o)*c.headerBits(), widthMask(c.ptrBits))
}

// start returns the first unit of shard ordinal o.
func (c *collShard) start(o int32) uint64 {
	if o == 0 {
		return 0
	}
	return c.end(o - 1)
}

// size returns the stored size of shard ordinal o.
func (c *collShard) size(o int32) uint64 {
	return c.headers.get(uint64(o)*c.headerBits()+c.ptrBits, widthMask(c.sizeBits))
}

// translateUnit re-encodes a unit of src for a shard with dst's widths,
// keeping the empty-bucket marker.
func translateUnit(v uint64, src, dst *collShard) uint64 {
	if src.keyBits == 0 {
		return v
	}
	km := widthMask(src.keyBits)
	key, value := v&km, v>>src.keyBits
	if key == km {
		key = widthMask(dst.keyBits)
	}
	return key | value<<dst.keyBits
}

func listColl(sh *ListShard) collShard {
	return collShard{
		maxOrdinal: sh.MaxOrdinal,
		ptrBits:    uint64(sh.BitsPerListPointer),
		unitBits:   uint64(sh.BitsPerElement),
		totalUnits: sh.TotalNumberOfElements,
		headers:    sh.ListPointerData,
		units:      sh.ElementData,
	}
}

func (c *collShard) listShard() ListShard {
	return ListShard{
		MaxOrdinal:            c.maxOrdinal,
		BitsPerListPointer:    int(c.ptrBits),
		BitsPerElement:        int(c.unitBits),
		TotalNumberOfElements: c.totalUnits,
		ListPointerData:       c.headers,
		ElementData:           c.units,
	}
}

func setColl(sh *SetShard) collShard {
	return collShard{
		maxOrdinal: sh.MaxOrdinal,
		ptrBits:    uint64(sh.BitsPerSetPointer),
		sizeBits:   uint64(sh.BitsPerSetSizeValue),
		unitBits:   uint64(sh.BitsPerElement),
		keyBits:    uint64(sh.BitsPerElement),
		totalUnits: sh.TotalNumberOfBuckets,
		headers:    sh.SetPointerAndSizeData,
		units:      sh.ElementData,
	}
}

func (c *collShard) setShard() SetShard {
	return SetShard{
		MaxOrdinal:                   c.maxOrdinal,
		BitsPerSetPointer:            int(c.ptrBits),
		BitsPerSetSizeValue:          int(c.sizeBits),
		BitsPerFixedLengthSetPortion: int(c.ptrBits + c.sizeBits),
		BitsPerElement:               int(c.unitBits),
		EmptyBucketValue:             widthMask(c.unitBits),
		TotalNumberOfBuckets:         c.totalUnits,
		SetPointerAndSizeData:        c.headers,
		ElementData:                  c.units,
	}
}

func mapColl(sh *MapShard) collShard {
	return collShard{
		maxOrdinal: sh.MaxOrdinal,
		ptrBits:    uint64(sh.BitsPerMapPointer),
		sizeBits:   uint64(sh.BitsPerMapSizeValue),
		unitBits:   uint64(sh.BitsPerMapEntry),
		keyBits:    uint64(sh.BitsPerKeyElement),
		totalUnits: sh.TotalNumberOfBuckets,
		headers:    sh.MapPointerAndSizeData,
		units:      sh.EntryData,
	}
}

func (c *collShard) mapShard() MapShard {
	return MapShard{
		MaxOrdinal:                   c.maxOrdinal,
		BitsPerMapPointer:            int(c.ptrBits),
		BitsPerMapSizeValue:          int(c.sizeBits),
		BitsPerFixedLengthMapPortion: int(c.ptrBits + c.sizeBits),
		BitsPerKeyElement:            int(c.keyBits),
		BitsPerValueElement:          int(c.unitBits - c.keyBits),
		BitsPerMapEntry:              int(c.unitBits),
		EmptyBucketKeyValue:          widthMask(c.keyBits),
		TotalNumberOfBuckets:         c.totalUnits,
		MapPointerAndSizeData:        c.headers,
		EntryData:                    c.units,
	}
}

// collState is a list, set or map state seen through collShard.
type collState struct {
	kind      schema.Kind
	shards    []collShard
	maxOrd    int32
	populated []uint64
}

func collStateOf(ts *TypeState) collState {
	switch {
	case ts.List != nil:
		cs := collState{kind: schema.ListKind, maxOrd: ts.List.MaxOrdinal, populated: ts.List.Populated}
		for i := range ts.List.Shards {
			cs.shards = append(cs.shards, listColl(&ts.List.Shards[i]))
		}
		return cs
	case ts.Set != nil:
		cs := collState{kind: schema.SetKind, maxOrd: ts.Set.MaxOrdinal, populated: ts.Set.Populated}
		for i := range ts.Set.Shards {
			cs.shards = append(cs.shards, setColl(&ts.Set.Shards[i]))
		}
		return cs
	default:
		cs := collState{kind: schema.MapKind, maxOrd: ts.Map.MaxOrdinal, populated: ts.Map.Populated}
		for i := range ts.Map.Shards {
			cs.shards = append(cs.shards, mapColl(&ts.Map.Shards[i]))
		}
		return cs
	}
}

// typeState wraps collection shards back into the exported state.
func (cs *collState) typeState(s schema.Schema) TypeState {
	n := len(cs.shards)
	ts := TypeState{Schema: s, NumShards: int32(n)}
	mask, shift := n-1, shardShift(n)
	switch cs.kind {
	case schema.ListKind:
		st := &ListState{Schema: s, ShardMask: mask, ShardShift: shift, MaxOrdinal: cs.maxOrd, Populated: cs.populated, Shards: make([]ListShard, n)}
		for i := range cs.shards {
			st.Shards[i] = cs.shards[i].listShard()
		}
		ts.List = st
	case schema.SetKind:
		st := &SetState{Schema: s, ShardMask: mask, ShardShift: shift, MaxOrdinal: cs.maxOrd, Populated: cs.populated, Shards: make([]SetShard, n)}
		for i := range cs.shards {
			st.Shards[i] = cs.shards[i].setShard()
		}
		ts.Set = st
	default:
		st := &MapState{Schema: s, ShardMask: mask, ShardShift: shift, MaxOrdinal: cs.maxOrd, Populated: cs.populated, Shards: make([]MapShard, n)}
		for i := range cs.shards {
			st.Shards[i] = cs.shards[i].mapShard()
		}
		ts.Map = st
	}
	return ts
}
