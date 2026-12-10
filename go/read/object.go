// SPDX-License-Identifier: Apache-2.0

package read

import (
	"iter"
	"math"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

// Null sentinels of FLOAT and DOUBLE fields: Hollow stores a null float or
// double as these reserved NaN bit patterns (HollowObjectWriteRecord).
const (
	NullFloatBits  uint32 = 0x7fc00001
	NullDoubleBits uint64 = 0x7ff8000000000001
)

// ObjectState holds the records of an OBJECT type.
//
// Records are addressed by ordinal; Read methods report ok=false for a null
// field and for an ordinal that is not populated.
//
// The by-name readers ([ObjectState.ReadInt], [ObjectState.ReadString], and
// so on) also report ok=false for a field the type does not have or that has
// another type. The by-index readers (ReadIntByIndex and so on) are the fast
// path and do not check the field's type: reading a field with the reader
// of another type returns a meaningless value, as Java's
// HollowObjectTypeDataAccess does. Resolve the index once, with
// [ObjectState.FieldIndex], and check its type in Schema.Fields; generated
// APIs do this when they bind to a state.
//
// The state is immutable:
// Engine.ApplyDelta builds a new ObjectState for a changed type, so a state
// obtained earlier stays valid and unchanged.
type ObjectState struct {
	// Schema is the type's schema, without the fields a filter excluded.
	Schema schema.Schema
	// Shards hold the record data; ordinal o lives in shard o&ShardMask at
	// shard ordinal o>>ShardShift.
	Shards     []ObjectShard
	ShardMask  int  // len(Shards)-1; the number of shards is a power of two
	ShardShift uint // log2(len(Shards))
	// MaxOrdinal is the highest ordinal the state has room for (-1 if none).
	MaxOrdinal int32
	// Populated has bit o set when ordinal o holds a record.
	Populated []uint64

	lookup *fieldLookup // finds Schema.Fields by name, for the by-name readers
}

// ObjectShard is one shard of an object type, in Hollow's packed layout:
// a fixed-length record of BitsPerRecord bits per shard ordinal, and one byte
// array per variable-length (STRING, BYTES) field, whose fixed-length slot
// holds the end offset of the record's bytes with the top bit marking null.
//
// Shards are read-only.
type ObjectShard struct {
	MaxOrdinal       int32    // highest shard ordinal (-1 if none)
	BitsPerField     []int    // width of each field, in schema order
	BitOffsetByField []uint64 // offset of each field within a record
	// NullValueByField is the all-ones value of each field's width, which
	// marks null for INT, LONG, BOOLEAN and REFERENCE fields.
	NullValueByField []uint64
	BitsPerRecord    uint64      // width of a fixed-length record
	Fixed            PackedArray // the fixed-length records, by shard ordinal
	VarData          [][]byte    // the bytes of each variable-length field

	fields []fieldLayout
}

// fieldLayout is the per-field geometry the read path needs, kept together.
type fieldLayout struct {
	offset  uint64 // bit offset within a record
	bits    uint64
	mask    uint64 // all ones of the field width; null for fixed fields
	nullBit uint64 // null flag of a variable-length field
	isVar   bool
	present bool // false for a field a delta does not carry
}

// newObjectShard assembles a shard whose fields are laid out contiguously
// in schema order with the given widths.
func newObjectShard(s schema.Schema, maxOrdinal int32, bits []uint64, fixed PackedArray, varData [][]byte) ObjectShard {
	layout := make([]fieldLayout, len(bits))
	var offset uint64
	for i, b := range bits {
		layout[i] = makeFieldLayout(isVarType(s.Fields[i].Type), offset, b)
		offset += b
	}
	return shardFromLayout(maxOrdinal, layout, offset, fixed, varData)
}

// isVarType reports whether a field type is stored as variable-length data.
func isVarType(t schema.FieldType) bool { return t == schema.String || t == schema.Bytes }

func makeFieldLayout(isVar bool, offset, bits uint64) fieldLayout {
	f := fieldLayout{offset: offset, bits: bits, mask: widthMask(bits), isVar: isVar, present: true}
	if isVar {
		// As in Java, a zero-width field has its "null bit" at bit 63, which
		// is never set: every value reads as empty.
		f.nullBit = 1 << ((bits - 1) & 63)
	}
	return f
}

func shardFromLayout(maxOrdinal int32, layout []fieldLayout, bitsPerRecord uint64, fixed PackedArray, varData [][]byte) ObjectShard {
	sh := ObjectShard{
		MaxOrdinal:       maxOrdinal,
		BitsPerField:     make([]int, len(layout)),
		BitOffsetByField: make([]uint64, len(layout)),
		NullValueByField: make([]uint64, len(layout)),
		BitsPerRecord:    bitsPerRecord,
		Fixed:            fixed,
		VarData:          varData,
		fields:           layout,
	}
	for i, f := range layout {
		sh.BitsPerField[i] = int(f.bits)
		sh.BitOffsetByField[i] = f.offset
		sh.NullValueByField[i] = f.mask
	}
	return sh
}

// varEnd returns the end offset of record rec's bytes for field f.
func (sh *ObjectShard) varEnd(rec int32, f int) uint64 {
	l := &sh.fields[f]
	return sh.Fixed.get(uint64(rec)*sh.BitsPerRecord+l.offset, l.mask) &^ l.nullBit
}

// varStart returns the start offset of record rec's bytes for field f.
func (sh *ObjectShard) varStart(rec int32, f int) uint64 {
	if rec == 0 {
		return 0
	}
	return sh.varEnd(rec-1, f)
}

// FieldIndex returns the position of the named field, or -1.
func (s *ObjectState) FieldIndex(name string) int {
	for i := range s.Schema.Fields {
		if s.Schema.Fields[i].Name == name {
			return i
		}
	}
	return -1
}

// fieldOf returns the position of the named field when it has kind k, or
// -1: FieldIndex, checking the type of the field it finds.
//
// The by-name readers repeat the body of their by-index reader rather than
// call it when it is not inlined: the call costs as much as the lookup.
func (s *ObjectState) fieldOf(name string, k fieldKind) int {
	return s.lookup.find(name, k, s.Schema.Fields)
}

// IsPopulated reports whether ordinal holds a record.
func (s *ObjectState) IsPopulated(ordinal int32) bool { return isPopulated(s.Populated, ordinal) }

// Ordinals iterates the populated ordinals in ascending order.
func (s *ObjectState) Ordinals() iter.Seq[int32] { return populatedOrdinals(s.Populated) }

// PopulatedCount returns the number of records.
func (s *ObjectState) PopulatedCount() int { return populatedCount(s.Populated) }

// locate returns the shard holding a populated ordinal and the bit offset of
// its record.
func (s *ObjectState) locate(ordinal int32) (*ObjectShard, uint64, bool) {
	if !isPopulated(s.Populated, ordinal) {
		return nil, 0, false
	}
	sh := &s.Shards[int(ordinal)&s.ShardMask]
	return sh, uint64(uint32(ordinal)>>s.ShardShift) * sh.BitsPerRecord, true
}

// fixedValue returns the raw value of a fixed-length field, with ok=false
// when the ordinal is not populated or the value is all ones.
func (s *ObjectState) fixedValue(ordinal int32, field int) (uint64, bool) {
	sh, rec, ok := s.locate(ordinal)
	if !ok || uint(field) >= uint(len(sh.fields)) {
		return 0, false
	}
	f := &sh.fields[field]
	v := sh.Fixed.get(rec+f.offset, f.mask)
	return v, v != f.mask
}

// rawValue returns the raw value of a fixed-length field.
func (s *ObjectState) rawValue(ordinal int32, field int) (uint64, bool) {
	sh, rec, ok := s.locate(ordinal)
	if !ok || uint(field) >= uint(len(sh.fields)) {
		return 0, false
	}
	f := &sh.fields[field]
	return sh.Fixed.get(rec+f.offset, f.mask), true
}

// varValue returns the bytes of a variable-length field (aliasing the
// state's memory), with ok=false when null or not populated.
func (s *ObjectState) varValue(ordinal int32, field int) ([]byte, bool) {
	sh, rec, ok := s.locate(ordinal)
	if !ok || uint(field) >= uint(len(sh.fields)) {
		return nil, false
	}
	f := &sh.fields[field]
	off := rec + f.offset
	end := sh.Fixed.get(off, f.mask)
	if end&f.nullBit != 0 {
		return nil, false
	}
	var start uint64
	if rec != 0 {
		start = sh.Fixed.get(off-sh.BitsPerRecord, f.mask) &^ f.nullBit
	}
	data := sh.VarData[field]
	if start > end || end > uint64(len(data)) {
		return nil, false
	}
	return data[start:end:end], true
}

// ReadOrdinal reads a REFERENCE field by name. ok is false when the record is not
// populated, when the value is null, and when the type has no field of that
// name or the field is not a REFERENCE field: unlike Java's by-name getters, it
// never reinterprets the bits of a field of another type.
func (s *ObjectState) ReadOrdinal(ordinal int32, field string) (int32, bool) {
	return s.ReadOrdinalByIndex(ordinal, s.fieldOf(field, kindReference))
}

// ReadOrdinalByIndex returns the ordinal a REFERENCE field points to.
func (s *ObjectState) ReadOrdinalByIndex(ordinal int32, fieldIdx int) (int32, bool) {
	v, ok := s.fixedValue(ordinal, fieldIdx)
	if !ok {
		return -1, false
	}
	return int32(v), true
}

// ReadInt reads an INT field by name. ok is false when the record is not
// populated, when the value is null, and when the type has no field of that
// name or the field is not an INT field: unlike Java's by-name getters, it
// never reinterprets the bits of a field of another type.
func (s *ObjectState) ReadInt(ordinal int32, field string) (int32, bool) {
	v, ok := s.fixedValue(ordinal, s.fieldOf(field, kindInt))
	if !ok {
		return 0, false
	}
	return int32(uint32(v)>>1) ^ -int32(v&1), true
}

// ReadIntByIndex reads an INT field.
func (s *ObjectState) ReadIntByIndex(ordinal int32, fieldIdx int) (int32, bool) {
	v, ok := s.fixedValue(ordinal, fieldIdx)
	if !ok {
		return 0, false
	}
	return int32(uint32(v)>>1) ^ -int32(v&1), true
}

// ReadLong reads a LONG field by name. ok is false when the record is not
// populated, when the value is null, and when the type has no field of that
// name or the field is not a LONG field: unlike Java's by-name getters, it
// never reinterprets the bits of a field of another type.
func (s *ObjectState) ReadLong(ordinal int32, field string) (int64, bool) {
	v, ok := s.fixedValue(ordinal, s.fieldOf(field, kindLong))
	if !ok {
		return 0, false
	}
	return int64(v>>1) ^ -int64(v&1), true
}

// ReadLongByIndex reads a LONG field.
func (s *ObjectState) ReadLongByIndex(ordinal int32, fieldIdx int) (int64, bool) {
	v, ok := s.fixedValue(ordinal, fieldIdx)
	if !ok {
		return 0, false
	}
	return int64(v>>1) ^ -int64(v&1), true
}

// ReadBool reads a BOOLEAN field by name. ok is false when the record is not
// populated, when the value is null, and when the type has no field of that
// name or the field is not a BOOLEAN field: unlike Java's by-name getters, it
// never reinterprets the bits of a field of another type.
func (s *ObjectState) ReadBool(ordinal int32, field string) (bool, bool) {
	return s.ReadBoolByIndex(ordinal, s.fieldOf(field, kindBoolean))
}

// ReadBoolByIndex reads a BOOLEAN field.
func (s *ObjectState) ReadBoolByIndex(ordinal int32, fieldIdx int) (bool, bool) {
	v, ok := s.fixedValue(ordinal, fieldIdx)
	if !ok {
		return false, false
	}
	return v == 1, true
}

// ReadFloat reads a FLOAT field by name. ok is false when the record is not
// populated, when the value is null, and when the type has no field of that
// name or the field is not a FLOAT field: unlike Java's by-name getters, it
// never reinterprets the bits of a field of another type.
func (s *ObjectState) ReadFloat(ordinal int32, field string) (float32, bool) {
	v, ok := s.rawValue(ordinal, s.fieldOf(field, kindFloat))
	if !ok || uint32(v) == NullFloatBits {
		return 0, false
	}
	return math.Float32frombits(uint32(v)), true
}

// ReadFloatByIndex reads a FLOAT field. Null is the reserved NaN pattern
// NullFloatBits; every other bit pattern, other NaNs included, is a value.
func (s *ObjectState) ReadFloatByIndex(ordinal int32, fieldIdx int) (float32, bool) {
	v, ok := s.rawValue(ordinal, fieldIdx)
	if !ok || uint32(v) == NullFloatBits {
		return 0, false
	}
	return math.Float32frombits(uint32(v)), true
}

// ReadDouble reads a DOUBLE field by name. ok is false when the record is not
// populated, when the value is null, and when the type has no field of that
// name or the field is not a DOUBLE field: unlike Java's by-name getters, it
// never reinterprets the bits of a field of another type.
func (s *ObjectState) ReadDouble(ordinal int32, field string) (float64, bool) {
	v, ok := s.rawValue(ordinal, s.fieldOf(field, kindDouble))
	if !ok || v == NullDoubleBits {
		return 0, false
	}
	return math.Float64frombits(v), true
}

// ReadDoubleByIndex reads a DOUBLE field. Null is the reserved NaN pattern
// NullDoubleBits; every other bit pattern, other NaNs included, is a value.
func (s *ObjectState) ReadDoubleByIndex(ordinal int32, fieldIdx int) (float64, bool) {
	v, ok := s.rawValue(ordinal, fieldIdx)
	if !ok || v == NullDoubleBits {
		return 0, false
	}
	return math.Float64frombits(v), true
}

// ReadString reads a STRING field by name. ok is false when the record is not
// populated, when the value is null, and when the type has no field of that
// name or the field is not a STRING field: unlike Java's by-name getters, it
// never reinterprets the bits of a field of another type.
func (s *ObjectState) ReadString(ordinal int32, field string) (string, bool) {
	data, ok := s.varValue(ordinal, s.fieldOf(field, kindString))
	if !ok {
		return "", false
	}
	return decodeHollowString(data)
}

// ReadStringByIndex reads a STRING field. Hollow strings are UTF-16; an
// unpaired surrogate reads as U+FFFD.
func (s *ObjectState) ReadStringByIndex(ordinal int32, fieldIdx int) (string, bool) {
	data, ok := s.varValue(ordinal, fieldIdx)
	if !ok {
		return "", false
	}
	return decodeHollowString(data)
}

// AppendString appends a STRING field, UTF-8 encoded, to dst without
// allocating beyond dst's growth. ok is false for null.
func (s *ObjectState) AppendString(dst []byte, ordinal int32, fieldIdx int) ([]byte, bool) {
	data, ok := s.varValue(ordinal, fieldIdx)
	if !ok {
		return dst, false
	}
	return appendHollowString(dst, data)
}

// ReadBytes reads a BYTES field by name. ok is false when the record is not
// populated, when the value is null, and when the type has no field of that
// name or the field is not a BYTES field: unlike Java's by-name getters, it
// never reinterprets the bits of a field of another type.
func (s *ObjectState) ReadBytes(ordinal int32, field string) ([]byte, bool) {
	data, ok := s.varValue(ordinal, s.fieldOf(field, kindBytes))
	if !ok {
		return nil, false
	}
	return append(make([]byte, 0, len(data)), data...), true
}

// ReadBytesByIndex returns a copy of a BYTES field.
func (s *ObjectState) ReadBytesByIndex(ordinal int32, fieldIdx int) ([]byte, bool) {
	data, ok := s.varValue(ordinal, fieldIdx)
	if !ok {
		return nil, false
	}
	return append(make([]byte, 0, len(data)), data...), true
}

// AppendBytes appends a BYTES field to dst. ok is false for null.
func (s *ObjectState) AppendBytes(dst []byte, ordinal int32, fieldIdx int) ([]byte, bool) {
	data, ok := s.varValue(ordinal, fieldIdx)
	if !ok {
		return dst, false
	}
	return append(dst, data...), true
}

// VarBytes returns the stored bytes of a STRING or BYTES field without
// copying, for callers such as indexes that hash and compare values in
// place. ok is false for null, for an ordinal that is not populated, and for
// a field that is not variable-length.
//
// For a BYTES field these are the value's bytes. For a STRING field they are
// Hollow's encoding of the text: one variable-length int per UTF-16 code
// unit, which for ASCII text is the text itself.
//
// The slice aliases the state's memory, which is immutable: it must not be
// modified. Its capacity equals its length, so appending to it copies.
func (s *ObjectState) VarBytes(ordinal int32, fieldIdx int) ([]byte, bool) {
	if uint(fieldIdx) >= uint(len(s.Schema.Fields)) || !isVarType(s.Schema.Fields[fieldIdx].Type) {
		return nil, false
	}
	return s.varValue(ordinal, fieldIdx)
}

// IsNull reports whether a field of a populated record is null, with
// Hollow's rules: the null sentinel for FLOAT and DOUBLE, the null flag for
// STRING and BYTES, and the all-ones value for every other type. It returns
// true for an ordinal that is not populated.
func (s *ObjectState) IsNull(ordinal int32, fieldIdx int) bool {
	if uint(fieldIdx) >= uint(len(s.Schema.Fields)) {
		return true
	}
	switch s.Schema.Fields[fieldIdx].Type {
	case schema.String, schema.Bytes:
		_, ok := s.varValue(ordinal, fieldIdx)
		return !ok
	case schema.Float:
		_, ok := s.ReadFloatByIndex(ordinal, fieldIdx)
		return !ok
	case schema.Double:
		_, ok := s.ReadDoubleByIndex(ordinal, fieldIdx)
		return !ok
	default:
		_, ok := s.fixedValue(ordinal, fieldIdx)
		return !ok
	}
}
