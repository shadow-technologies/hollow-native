package checksum

import (
	"sort"

	hollowenc "github.com/shadow-technologies/hollow-native/go/internal/encoding"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

type Checksum struct {
	value int32
}

func ForEngine(engine read.Engine) int32 {
	typeSums := make([]struct {
		name string
		sum  int32
	}, 0, len(engine.Types))
	for _, typ := range engine.Types {
		typeSums = append(typeSums, struct {
			name string
			sum  int32
		}{name: typ.Schema.Name, sum: forType(typ)})
	}
	sort.Slice(typeSums, func(i, j int) bool { return typeSums[i].name < typeSums[j].name })
	var total Checksum
	for _, typ := range typeSums {
		total.ApplyInt(typ.sum)
	}
	return total.value
}

func (c *Checksum) ApplyInt(value int32) {
	c.value ^= hollowenc.HashInt(value)
	c.value = hollowenc.HashInt(c.value)
}

func (c *Checksum) ApplyLong(value int64) {
	c.value ^= hollowenc.HashLong(value)
	c.value = hollowenc.HashInt(c.value)
}

func forType(typ read.TypeState) int32 {
	var c Checksum
	switch {
	case typ.Object != nil:
		applyObject(&c, typ.Object)
	case typ.List != nil:
		applyList(&c, typ.List)
	case typ.Set != nil:
		applySet(&c, typ.Set)
	case typ.Map != nil:
		applyMap(&c, typ.Map)
	}
	return c.value
}

func applyObject(c *Checksum, obj *read.ObjectState) {
	fieldIndexes := make([]int, len(obj.Schema.Fields))
	for i := range obj.Schema.Fields {
		fieldIndexes[i] = i
	}
	sort.Slice(fieldIndexes, func(i, j int) bool {
		return obj.Schema.Fields[fieldIndexes[i]].Name < obj.Schema.Fields[fieldIndexes[j]].Name
	})
	for ordinal := int32(0); ordinal <= obj.MaxOrdinal; ordinal++ {
		if !populated(obj.Populated, ordinal) {
			continue
		}
		shard, shardOrdinal := objectShard(obj, ordinal)
		c.ApplyInt(ordinal)
		for _, fieldIdx := range fieldIndexes {
			field := obj.Schema.Fields[fieldIdx]
			bits := shard.BitsPerField[fieldIdx]
			offset := uint64(shardOrdinal)*shard.BitsPerRecord + shard.BitOffsetByField[fieldIdx]
			if field.Type != schema.String && field.Type != schema.Bytes {
				value := shard.Fixed.Get(offset, uint64(bits))
				if value == shard.NullValueByField[fieldIdx] {
					c.ApplyInt(2147483647)
				} else {
					c.ApplyLong(int64(value))
				}
				continue
			}
			c.ApplyInt(varHash(shard, shardOrdinal, fieldIdx))
		}
	}
}

func applyList(c *Checksum, list *read.ListState) {
	for ordinal := int32(0); ordinal < int32(len(list.Populated)*64); ordinal++ {
		if !populated(list.Populated, ordinal) {
			continue
		}
		c.ApplyInt(ordinal)
		for _, element := range list.Elements(ordinal) {
			c.ApplyInt(element)
		}
	}
}

func applySet(c *Checksum, set *read.SetState) {
	for ordinal := int32(0); ordinal < int32(len(set.Populated)*64); ordinal++ {
		if !populated(set.Populated, ordinal) {
			continue
		}
		shard, shardOrdinal := setShard(set, ordinal)
		start := uint64(0)
		if shardOrdinal != 0 {
			start = shard.SetPointerAndSizeData.Get(uint64(shardOrdinal-1)*uint64(shard.BitsPerFixedLengthSetPortion), uint64(shard.BitsPerSetPointer))
		}
		size := shard.SetPointerAndSizeData.Get(uint64(shardOrdinal)*uint64(shard.BitsPerFixedLengthSetPortion)+uint64(shard.BitsPerSetPointer), uint64(shard.BitsPerSetSizeValue))
		numBuckets, _ := hollowenc.HashTableSize(int(size))
		c.ApplyInt(ordinal)
		for i := 0; i < numBuckets; i++ {
			value := shard.ElementData.Get((start+uint64(i))*uint64(shard.BitsPerElement), uint64(shard.BitsPerElement))
			if value != shard.EmptyBucketValue {
				c.ApplyInt(int32(i))
				c.ApplyInt(int32(value))
			}
		}
	}
}

func applyMap(c *Checksum, m *read.MapState) {
	for ordinal := int32(0); ordinal < int32(len(m.Populated)*64); ordinal++ {
		if !populated(m.Populated, ordinal) {
			continue
		}
		shard, shardOrdinal := mapShard(m, ordinal)
		start := uint64(0)
		if shardOrdinal != 0 {
			start = shard.MapPointerAndSizeData.Get(uint64(shardOrdinal-1)*uint64(shard.BitsPerFixedLengthMapPortion), uint64(shard.BitsPerMapPointer))
		}
		size := shard.MapPointerAndSizeData.Get(uint64(shardOrdinal)*uint64(shard.BitsPerFixedLengthMapPortion)+uint64(shard.BitsPerMapPointer), uint64(shard.BitsPerMapSizeValue))
		numBuckets, _ := hollowenc.HashTableSize(int(size))
		c.ApplyInt(ordinal)
		for i := 0; i < numBuckets; i++ {
			offset := (start + uint64(i)) * uint64(shard.BitsPerMapEntry)
			key := shard.EntryData.Get(offset, uint64(shard.BitsPerKeyElement))
			if key != shard.EmptyBucketKeyValue {
				c.ApplyInt(int32(i))
				c.ApplyInt(int32(key))
				c.ApplyInt(int32(shard.EntryData.Get(offset+uint64(shard.BitsPerKeyElement), uint64(shard.BitsPerValueElement))))
			}
		}
	}
}

func objectShard(obj *read.ObjectState, ordinal int32) (*read.ObjectShard, int32) {
	if len(obj.Shards) == 1 {
		return &obj.Shards[0], ordinal
	}
	return &obj.Shards[int(ordinal)&obj.ShardMask], int32(uint32(ordinal) >> obj.ShardShift)
}

func setShard(set *read.SetState, ordinal int32) (*read.SetShard, int32) {
	if len(set.Shards) == 1 {
		return &set.Shards[0], ordinal
	}
	return &set.Shards[int(ordinal)&set.ShardMask], int32(uint32(ordinal) >> set.ShardShift)
}

func mapShard(m *read.MapState, ordinal int32) (*read.MapShard, int32) {
	if len(m.Shards) == 1 {
		return &m.Shards[0], ordinal
	}
	return &m.Shards[int(ordinal)&m.ShardMask], int32(uint32(ordinal) >> m.ShardShift)
}

func varHash(shard *read.ObjectShard, ordinal int32, fieldIdx int) int32 {
	bits := shard.BitsPerField[fieldIdx]
	offset := uint64(ordinal)*shard.BitsPerRecord + shard.BitOffsetByField[fieldIdx]
	end := shard.Fixed.Get(offset, uint64(bits))
	nullBit := uint64(1) << (bits - 1)
	if end&nullBit != 0 {
		return -1
	}
	end &^= nullBit
	start := uint64(0)
	if ordinal != 0 {
		start = shard.Fixed.Get(offset-shard.BitsPerRecord, uint64(bits)) &^ nullBit
	}
	if end < start || int(end) > len(shard.VarData[fieldIdx]) {
		return -1
	}
	return hollowenc.HashBytes(shard.VarData[fieldIdx][start:end])
}

func populated(words []uint64, ordinal int32) bool {
	word := int(ordinal / 64)
	bit := uint(ordinal % 64)
	return word >= 0 && word < len(words) && words[word]&(uint64(1)<<bit) != 0
}
