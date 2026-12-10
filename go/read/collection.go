// SPDX-License-Identifier: Apache-2.0

package read

import (
	"iter"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

// ListState holds the records of a LIST type: ordered element ordinals.
// Like ObjectState it is immutable.
type ListState struct {
	// Schema is the type's schema.
	Schema schema.Schema
	// Shards hold the record data; ordinal o lives in shard o&ShardMask at
	// shard ordinal o>>ShardShift.
	Shards     []ListShard
	ShardMask  int  // len(Shards)-1; the number of shards is a power of two
	ShardShift uint // log2(len(Shards))
	// MaxOrdinal is the highest ordinal the state has room for (-1 if none).
	MaxOrdinal int32
	// Populated has bit o set when ordinal o holds a record.
	Populated []uint64
}

// ListShard is one shard of a list type. Each shard ordinal has a pointer
// (BitsPerListPointer wide) to the end of its elements in ElementData; it
// starts where the previous ordinal's elements end.
type ListShard struct {
	MaxOrdinal            int32       // highest shard ordinal (-1 if none)
	BitsPerListPointer    int         // width of an end pointer
	BitsPerElement        int         // width of an element ordinal
	TotalNumberOfElements int64       // elements in the shard
	ListPointerData       PackedArray // an end pointer per shard ordinal
	ElementData           PackedArray // the elements, list after list
}

// SetState holds the records of a SET type. Each set is an open-addressing
// hash table of element ordinals; iteration follows bucket order, as in Java.
type SetState struct {
	// Schema is the type's schema.
	Schema schema.Schema
	// Shards hold the record data; ordinal o lives in shard o&ShardMask at
	// shard ordinal o>>ShardShift.
	Shards     []SetShard
	ShardMask  int  // len(Shards)-1; the number of shards is a power of two
	ShardShift uint // log2(len(Shards))
	// MaxOrdinal is the highest ordinal the state has room for (-1 if none).
	MaxOrdinal int32
	// Populated has bit o set when ordinal o holds a record.
	Populated []uint64

	hashKey *HashKey // bound by the engine the state belongs to
}

// SetShard is one shard of a set type. Each shard ordinal has a bucket
// pointer and a size; an empty bucket holds EmptyBucketValue.
type SetShard struct {
	MaxOrdinal                   int32       // highest shard ordinal (-1 if none)
	BitsPerSetPointer            int         // width of an end bucket pointer
	BitsPerSetSizeValue          int         // width of a set size
	BitsPerFixedLengthSetPortion int         // pointer and size width together
	BitsPerElement               int         // width of a bucket
	EmptyBucketValue             uint64      // the value of an empty bucket
	TotalNumberOfBuckets         int64       // buckets in the shard
	SetPointerAndSizeData        PackedArray // an end pointer and size per shard ordinal
	ElementData                  PackedArray // the buckets, table after table
}

// MapState holds the records of a MAP type, hash tables of key and value
// ordinals iterated in bucket order.
type MapState struct {
	// Schema is the type's schema.
	Schema schema.Schema
	// Shards hold the record data; ordinal o lives in shard o&ShardMask at
	// shard ordinal o>>ShardShift.
	Shards     []MapShard
	ShardMask  int  // len(Shards)-1; the number of shards is a power of two
	ShardShift uint // log2(len(Shards))
	// MaxOrdinal is the highest ordinal the state has room for (-1 if none).
	MaxOrdinal int32
	// Populated has bit o set when ordinal o holds a record.
	Populated []uint64

	hashKey *HashKey // bound by the engine the state belongs to
}

// MapShard is one shard of a map type. A bucket holds a key ordinal then a
// value ordinal; an empty bucket's key is EmptyBucketKeyValue.
type MapShard struct {
	MaxOrdinal                   int32       // highest shard ordinal (-1 if none)
	BitsPerMapPointer            int         // width of an end bucket pointer
	BitsPerMapSizeValue          int         // width of a map size
	BitsPerFixedLengthMapPortion int         // pointer and size width together
	BitsPerKeyElement            int         // width of a key ordinal
	BitsPerValueElement          int         // width of a value ordinal
	BitsPerMapEntry              int         // width of a bucket (key, then value)
	EmptyBucketKeyValue          uint64      // the key of an empty bucket
	TotalNumberOfBuckets         int64       // buckets in the shard
	MapPointerAndSizeData        PackedArray // an end pointer and size per shard ordinal
	EntryData                    PackedArray // the buckets, table after table
}

// MapEntry is one key/value pair of a map record.
type MapEntry struct {
	KeyOrdinal   int32 // ordinal of the key record
	ValueOrdinal int32 // ordinal of the value record
}

// IsPopulated reports whether ordinal holds a record.
func (s *ListState) IsPopulated(ordinal int32) bool { return isPopulated(s.Populated, ordinal) }

// IsPopulated reports whether ordinal holds a record.
func (s *SetState) IsPopulated(ordinal int32) bool { return isPopulated(s.Populated, ordinal) }

// IsPopulated reports whether ordinal holds a record.
func (s *MapState) IsPopulated(ordinal int32) bool { return isPopulated(s.Populated, ordinal) }

// Ordinals iterates the populated ordinals in ascending order.
func (s *ListState) Ordinals() iter.Seq[int32] { return populatedOrdinals(s.Populated) }

// Ordinals iterates the populated ordinals in ascending order.
func (s *SetState) Ordinals() iter.Seq[int32] { return populatedOrdinals(s.Populated) }

// Ordinals iterates the populated ordinals in ascending order.
func (s *MapState) Ordinals() iter.Seq[int32] { return populatedOrdinals(s.Populated) }

// PopulatedCount returns the number of records.
func (s *ListState) PopulatedCount() int { return populatedCount(s.Populated) }

// PopulatedCount returns the number of records.
func (s *SetState) PopulatedCount() int { return populatedCount(s.Populated) }

// PopulatedCount returns the number of records.
func (s *MapState) PopulatedCount() int { return populatedCount(s.Populated) }

// span returns the shard and element range of a populated list ordinal.
func (s *ListState) span(ordinal int32) (sh *ListShard, start, end uint64, ok bool) {
	if !isPopulated(s.Populated, ordinal) {
		return nil, 0, 0, false
	}
	sh = &s.Shards[int(ordinal)&s.ShardMask]
	so := uint64(uint32(ordinal) >> s.ShardShift)
	pb := uint64(sh.BitsPerListPointer)
	m := widthMask(pb)
	end = sh.ListPointerData.get(so*pb, m)
	if so != 0 {
		start = sh.ListPointerData.get((so-1)*pb, m)
	}
	return sh, start, end, true
}

// Size returns the number of elements of a list (0 if not populated).
func (s *ListState) Size(ordinal int32) int {
	_, start, end, _ := s.span(ordinal)
	return int(end - start)
}

// ElementAt returns the element ordinal at index i of a list.
func (s *ListState) ElementAt(ordinal int32, i int) (int32, bool) {
	sh, start, end, ok := s.span(ordinal)
	if !ok || i < 0 || uint64(i) >= end-start {
		return -1, false
	}
	eb := uint64(sh.BitsPerElement)
	return int32(sh.ElementData.get((start+uint64(i))*eb, widthMask(eb))), true
}

// AppendElements appends the element ordinals of a list to dst.
func (s *ListState) AppendElements(dst []int32, ordinal int32) []int32 {
	sh, start, end, ok := s.span(ordinal)
	if !ok {
		return dst
	}
	eb := uint64(sh.BitsPerElement)
	m := widthMask(eb)
	for i := start; i < end; i++ {
		dst = append(dst, int32(sh.ElementData.get(i*eb, m)))
	}
	return dst
}

// Elements returns the element ordinals of a list in a new slice (nil if
// not populated). AppendElements and Values do not allocate.
func (s *ListState) Elements(ordinal int32) []int32 {
	if !isPopulated(s.Populated, ordinal) {
		return nil
	}
	return s.AppendElements(make([]int32, 0, s.Size(ordinal)), ordinal)
}

// Values iterates the element ordinals of a list in order.
func (s *ListState) Values(ordinal int32) iter.Seq[int32] {
	return func(yield func(int32) bool) {
		sh, start, end, ok := s.span(ordinal)
		if !ok {
			return
		}
		eb := uint64(sh.BitsPerElement)
		m := widthMask(eb)
		for i := start; i < end; i++ {
			if !yield(int32(sh.ElementData.get(i*eb, m))) {
				return
			}
		}
	}
}

// span returns the shard and bucket range of a populated set ordinal.
func (s *SetState) span(ordinal int32) (sh *SetShard, start, end uint64, ok bool) {
	if !isPopulated(s.Populated, ordinal) {
		return nil, 0, 0, false
	}
	sh = &s.Shards[int(ordinal)&s.ShardMask]
	so := uint64(uint32(ordinal) >> s.ShardShift)
	stride := uint64(sh.BitsPerFixedLengthSetPortion)
	m := widthMask(uint64(sh.BitsPerSetPointer))
	end = sh.SetPointerAndSizeData.get(so*stride, m)
	if so != 0 {
		start = sh.SetPointerAndSizeData.get((so-1)*stride, m)
	}
	return sh, start, end, true
}

// Size returns the number of elements of a set (0 if not populated).
func (s *SetState) Size(ordinal int32) int {
	if !isPopulated(s.Populated, ordinal) {
		return 0
	}
	sh := &s.Shards[int(ordinal)&s.ShardMask]
	so := uint64(uint32(ordinal) >> s.ShardShift)
	off := so*uint64(sh.BitsPerFixedLengthSetPortion) + uint64(sh.BitsPerSetPointer)
	return int(sh.SetPointerAndSizeData.get(off, widthMask(uint64(sh.BitsPerSetSizeValue))))
}

// AppendElements appends the element ordinals of a set, in bucket order.
func (s *SetState) AppendElements(dst []int32, ordinal int32) []int32 {
	sh, start, end, ok := s.span(ordinal)
	if !ok {
		return dst
	}
	eb := uint64(sh.BitsPerElement)
	m := widthMask(eb)
	for i := start; i < end; i++ {
		if v := sh.ElementData.get(i*eb, m); v != m {
			dst = append(dst, int32(v))
		}
	}
	return dst
}

// Elements returns the element ordinals of a set, in bucket order, in a new
// slice (nil if not populated). AppendElements and Values do not allocate.
func (s *SetState) Elements(ordinal int32) []int32 {
	if !isPopulated(s.Populated, ordinal) {
		return nil
	}
	return s.AppendElements(make([]int32, 0, s.Size(ordinal)), ordinal)
}

// Values iterates the element ordinals of a set in bucket order.
func (s *SetState) Values(ordinal int32) iter.Seq[int32] {
	return func(yield func(int32) bool) {
		sh, start, end, ok := s.span(ordinal)
		if !ok {
			return
		}
		eb := uint64(sh.BitsPerElement)
		m := widthMask(eb)
		for i := start; i < end; i++ {
			if v := sh.ElementData.get(i*eb, m); v != m && !yield(int32(v)) {
				return
			}
		}
	}
}

// span returns the shard and bucket range of a populated map ordinal.
func (s *MapState) span(ordinal int32) (sh *MapShard, start, end uint64, ok bool) {
	if !isPopulated(s.Populated, ordinal) {
		return nil, 0, 0, false
	}
	sh = &s.Shards[int(ordinal)&s.ShardMask]
	so := uint64(uint32(ordinal) >> s.ShardShift)
	stride := uint64(sh.BitsPerFixedLengthMapPortion)
	m := widthMask(uint64(sh.BitsPerMapPointer))
	end = sh.MapPointerAndSizeData.get(so*stride, m)
	if so != 0 {
		start = sh.MapPointerAndSizeData.get((so-1)*stride, m)
	}
	return sh, start, end, true
}

// Size returns the number of entries of a map (0 if not populated).
func (s *MapState) Size(ordinal int32) int {
	if !isPopulated(s.Populated, ordinal) {
		return 0
	}
	sh := &s.Shards[int(ordinal)&s.ShardMask]
	so := uint64(uint32(ordinal) >> s.ShardShift)
	off := so*uint64(sh.BitsPerFixedLengthMapPortion) + uint64(sh.BitsPerMapPointer)
	return int(sh.MapPointerAndSizeData.get(off, widthMask(uint64(sh.BitsPerMapSizeValue))))
}

// AppendEntries appends the entries of a map, in bucket order.
func (s *MapState) AppendEntries(dst []MapEntry, ordinal int32) []MapEntry {
	for k, v := range s.All(ordinal) {
		dst = append(dst, MapEntry{KeyOrdinal: k, ValueOrdinal: v})
	}
	return dst
}

// Entries returns the entries of a map, in bucket order, in a new slice (nil
// if not populated). AppendEntries and All do not allocate.
func (s *MapState) Entries(ordinal int32) []MapEntry {
	if !isPopulated(s.Populated, ordinal) {
		return nil
	}
	return s.AppendEntries(make([]MapEntry, 0, s.Size(ordinal)), ordinal)
}

// All iterates the key and value ordinals of a map in bucket order.
func (s *MapState) All(ordinal int32) iter.Seq2[int32, int32] {
	return func(yield func(int32, int32) bool) {
		sh, start, end, ok := s.span(ordinal)
		if !ok {
			return
		}
		kb, eb := uint64(sh.BitsPerKeyElement), uint64(sh.BitsPerMapEntry)
		km, vm := widthMask(kb), widthMask(uint64(sh.BitsPerValueElement))
		for i := start; i < end; i++ {
			off := i * eb
			k := sh.EntryData.get(off, km)
			if k == km {
				continue
			}
			if !yield(int32(k), int32(sh.EntryData.get(off+kb, vm))) {
				return
			}
		}
	}
}
