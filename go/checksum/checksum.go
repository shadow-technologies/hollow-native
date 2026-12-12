// SPDX-License-Identifier: Apache-2.0

package checksum

import (
	"slices"
	"sort"

	hollowenc "github.com/shadow-technologies/hollow-native/go/internal/encoding"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// Checksum accumulates values the way Java's HollowChecksum does: each value
// is hashed and folded into the running value, so the result depends on the
// order of the values. The zero Checksum is ready to use.
type Checksum struct {
	value int32
}

// ApplyInt folds an int into the checksum.
func (c *Checksum) ApplyInt(value int32) {
	c.value ^= hollowenc.HashInt(value)
	c.value = hollowenc.HashInt(c.value)
}

// ApplyLong folds a long into the checksum.
func (c *Checksum) ApplyLong(value int64) {
	c.value ^= hollowenc.HashLong(value)
	c.value = hollowenc.HashInt(c.value)
}

// Value returns the checksum so far.
func (c *Checksum) Value() int32 { return c.value }

// ForEngine returns the checksum of every type of the engine: each type's
// checksum, folded in type name order. It equals Java's
// HollowChecksum.forStateEngineWithCommonSchemas(engine, engine).
func ForEngine(engine read.Engine) int32 {
	types := slices.Clone(engine.Types)
	sort.Slice(types, func(i, j int) bool { return types[i].Schema.Name < types[j].Schema.Name })
	var total Checksum
	for _, typ := range types {
		total.ApplyInt(ForType(typ))
	}
	return total.value
}

// ForEngineWithCommonSchemas returns the checksum of engine over the types
// and fields it has in common with other: each type's checksum against the
// other's schema of the type (ForTypeWithSchema), folded in type name
// order, leaving out the types other lacks and those ForTypeWithSchema
// leaves out. It is Java's
// HollowChecksum.forStateEngineWithCommonSchemas(engine, other) wherever
// Java computes one; where Java throws, it leaves the type out (see
// ForTypeWithSchema). Only other's schemas are read.
//
// Two states that hold the same data in what they have in common have the
// same checksum computed against each other, whatever else each holds:
// ForEngineWithCommonSchemas(a, b) == ForEngineWithCommonSchemas(b, a).
func ForEngineWithCommonSchemas(engine, other read.Engine) int32 {
	types := slices.Clone(engine.Types)
	sort.Slice(types, func(i, j int) bool { return types[i].Schema.Name < types[j].Schema.Name })
	var total Checksum
	for _, typ := range types {
		theirs, ok := other.Type(typ.Schema.Name)
		if !ok {
			continue
		}
		if sum, ok := ForTypeWithSchema(typ, theirs.Schema); ok {
			total.ApplyInt(sum)
		}
	}
	return total.value
}

// ForType returns the checksum of one type against its own schema
// (HollowTypeReadState.getChecksum). Shards are folded in order, each over
// its populated ordinals in ascending order.
func ForType(typ read.TypeState) int32 {
	sum, _ := ForTypeWithSchema(typ, typ.Schema)
	return sum
}

// ForTypeWithSchema returns the checksum of one type against another
// schema of it, with (HollowTypeReadState.getChecksum(withSchema)), and
// whether the type is covered at all:
//
//   - an object type is checksummed over the fields both schemas have with
//     the same type (and, for a reference, the same referenced type), as
//     Java's does over HollowObjectSchema.findCommonSchema;
//   - a list, set or map type is checksummed only when the two schemas are
//     equal (element types, key and value types, hash key); otherwise it
//     is left out, where Java throws ("cannot calculate checksum with
//     unequal schemas");
//   - a type whose kind differs in with is left out, where Java throws.
//
// Java also throws for an object field of the same name with another type;
// such a field is left out here, the other fields kept. Whether a type is
// covered depends on the two schemas only.
func ForTypeWithSchema(typ read.TypeState, with schema.Schema) (int32, bool) {
	if typ.Schema.Kind != with.Kind || with.Kind != schema.ObjectKind && !schemasEqual(typ.Schema, with) {
		return 0, false
	}
	var c Checksum
	switch {
	case typ.Object != nil:
		applyObject(&c, typ.Object, commonFields(typ.Object.Schema, with))
	case typ.List != nil:
		l := typ.List
		for s := range l.Shards {
			forShardOrdinals(l.Populated, len(l.Shards), s, func(ordinal int32) {
				c.ApplyInt(ordinal)
				for e := range l.Values(ordinal) {
					c.ApplyInt(e)
				}
			})
		}
	case typ.Set != nil:
		st := typ.Set
		for s := range st.Shards {
			sh := &st.Shards[s]
			forShardOrdinals(st.Populated, len(st.Shards), s, func(ordinal int32) {
				start, end, size := bucketRange(&sh.SetPointerAndSizeData, uint64(ordinal)>>st.ShardShift,
					sh.BitsPerFixedLengthSetPortion, sh.BitsPerSetPointer, sh.BitsPerSetSizeValue)
				c.ApplyInt(ordinal)
				eb := uint64(sh.BitsPerElement)
				for i := uint64(0); i < hashTableSize(size, end-start); i++ {
					if v := sh.ElementData.Get((start+i)*eb, eb); v != sh.EmptyBucketValue {
						c.ApplyInt(int32(i))
						c.ApplyInt(int32(v))
					}
				}
			})
		}
	case typ.Map != nil:
		m := typ.Map
		for s := range m.Shards {
			sh := &m.Shards[s]
			forShardOrdinals(m.Populated, len(m.Shards), s, func(ordinal int32) {
				start, end, size := bucketRange(&sh.MapPointerAndSizeData, uint64(ordinal)>>m.ShardShift,
					sh.BitsPerFixedLengthMapPortion, sh.BitsPerMapPointer, sh.BitsPerMapSizeValue)
				c.ApplyInt(ordinal)
				eb, kb, vb := uint64(sh.BitsPerMapEntry), uint64(sh.BitsPerKeyElement), uint64(sh.BitsPerValueElement)
				for i := uint64(0); i < hashTableSize(size, end-start); i++ {
					off := (start + i) * eb
					if k := sh.EntryData.Get(off, kb); k != sh.EmptyBucketKeyValue {
						c.ApplyInt(int32(i))
						c.ApplyInt(int32(k))
						c.ApplyInt(int32(sh.EntryData.Get(off+kb, vb)))
					}
				}
			})
		}
	}
	return c.value, true
}

// schemasEqual reports whether two list, set or map schemas are equal, as
// Java's HollowSchema.equals compares them.
func schemasEqual(a, b schema.Schema) bool {
	return a.Name == b.Name && a.Kind == b.Kind && a.Element == b.Element &&
		a.Key == b.Key && a.Value == b.Value && slices.Equal(a.HashKey, b.HashKey)
}

// commonFields returns the positions in s of the fields with has with the
// same name and type (and referenced type), in field name order.
func commonFields(s, with schema.Schema) []int {
	var fields []int
	for i, f := range s.Fields {
		for _, g := range with.Fields {
			if g.Name == f.Name {
				if g.Type == f.Type && (f.Type != schema.Reference || g.ReferencedType == f.ReferencedType) {
					fields = append(fields, i)
				}
				break
			}
		}
	}
	sort.Slice(fields, func(i, j int) bool { return s.Fields[fields[i]].Name < s.Fields[fields[j]].Name })
	return fields
}

// forShardOrdinals calls fn for the populated ordinals of shard s, in
// ascending order.
func forShardOrdinals(populated []uint64, numShards, s int, fn func(int32)) {
	mask := int32(numShards - 1)
	for ordinal := range read.PopulatedOrdinals(populated) {
		if ordinal&mask == int32(s) {
			fn(ordinal)
		}
	}
}

// bucketRange returns the bucket range and stored size of a set or map
// shard ordinal.
func bucketRange(data *read.PackedArray, so uint64, stride, ptrBits, sizeBits int) (start, end, size uint64) {
	if so > 0 {
		start = data.Get((so-1)*uint64(stride), uint64(ptrBits))
	}
	end = data.Get(so*uint64(stride), uint64(ptrBits))
	size = data.Get(so*uint64(stride)+uint64(ptrBits), uint64(sizeBits))
	return start, end, size
}

// hashTableSize is Java's HashCodes.hashTableSize(size), the number of
// buckets the checksum visits, bounded by the buckets the record has.
func hashTableSize(size, buckets uint64) uint64 {
	n, err := hollowenc.HashTableSize(int(min(size, 1<<30)))
	if err != nil {
		return buckets
	}
	return min(uint64(n), buckets)
}

// applyObject folds an object type: per shard and ordinal, the ordinal, then
// each of the given fields (in field-name order). A fixed-length field
// contributes its raw value, or Integer.MAX_VALUE when all ones; a
// variable-length field the hash of its bytes, or -1 when null.
func applyObject(c *Checksum, obj *read.ObjectState, fields []int) {
	for s := range obj.Shards {
		sh := &obj.Shards[s]
		forShardOrdinals(obj.Populated, len(obj.Shards), s, func(ordinal int32) {
			so := uint64(uint32(ordinal) >> obj.ShardShift)
			c.ApplyInt(ordinal)
			for _, f := range fields {
				bits := uint64(sh.BitsPerField[f])
				off := so*sh.BitsPerRecord + sh.BitOffsetByField[f]
				switch obj.Schema.Fields[f].Type {
				case schema.String, schema.Bytes:
					c.ApplyInt(varHash(sh, so, off, bits, f))
				default:
					if v := sh.Fixed.Get(off, bits); v == sh.NullValueByField[f] {
						c.ApplyInt(1<<31 - 1)
					} else {
						c.ApplyLong(int64(v))
					}
				}
			}
		})
	}
}

func varHash(sh *read.ObjectShard, so, off, bits uint64, f int) int32 {
	nullBit := uint64(1) << ((bits - 1) & 63)
	end := sh.Fixed.Get(off, bits)
	if end&nullBit != 0 {
		return -1
	}
	var start uint64
	if so != 0 {
		start = sh.Fixed.Get(off-sh.BitsPerRecord, bits) &^ nullBit
	}
	data := sh.VarData[f]
	if start > end || end > uint64(len(data)) {
		return -1
	}
	return hollowenc.HashBytes(data[start:end])
}
