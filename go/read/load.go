// SPDX-License-Identifier: Apache-2.0

package read

import (
	"fmt"
	"io"

	"github.com/shadow-technologies/hollow-native/go/blob"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// Width limits enforced on load. Ordinals are 31-bit, so element, key and
// value widths beyond 32 bits are corrupt; fixed-length fields and
// pointers are at most 64 bits.
const (
	maxFieldBits   = 64
	maxPointerBits = 64
	maxElementBits = 32
)

// Reserve space for at most this many shards until their data arrives.
// A shard count in a snapshot or delta can be as high as 1<<30.
const eagerShardLimit = 1024

func readSnapshot(r io.Reader, filter Filter) (Engine, error) {
	in := newInput(r)
	header, err := blob.NewReader(in.r).ReadHeader()
	if err != nil {
		return Engine{}, fmt.Errorf("read snapshot header: %w", unexpectedEOF(err))
	}
	filter = filter.resolveWithSchemas(header.Schemas)
	numStates, err := in.count("type count")
	if err != nil {
		return Engine{}, err
	}
	engine := Engine{Header: header, Types: make([]TypeState, 0, min(numStates, 1024))}
	seen := make(map[string]bool, min(numStates, 1024))
	for i := int32(0); i < numStates; i++ {
		s, err := schema.ReadBinary(in.r)
		if err != nil {
			return Engine{}, fmt.Errorf("read schema of type %d: %w", i, unexpectedEOF(err))
		}
		if seen[s.Name] {
			return Engine{}, corruptf("type %s appears twice", s.Name)
		}
		seen[s.Name] = true
		numShards, err := in.numShards()
		if err != nil {
			return Engine{}, fmt.Errorf("type %s: %w", s.Name, err)
		}
		if !filter.IncludesType(s.Name) {
			if err := discardType(in, s, numShards, false); err != nil {
				return Engine{}, fmt.Errorf("skip type %s: %w", s.Name, err)
			}
			engine.filtered = true
			continue
		}
		ts, err := readTypeSnapshot(in, s, numShards, filter)
		if err != nil {
			return Engine{}, fmt.Errorf("read type %s: %w", s.Name, err)
		}
		if len(ts.Schema.Fields) != len(s.Fields) {
			engine.filtered = true
		}
		engine.Types = append(engine.Types, ts)
	}
	engine.bindHashKeys(func(int) bool { return true })
	return engine, nil
}

func readTypeSnapshot(in *input, s schema.Schema, numShards int32, filter Filter) (TypeState, error) {
	maxOrdinal := int32(-1)
	if numShards > 1 {
		var err error
		if maxOrdinal, err = in.maxOrdinal(); err != nil {
			return TypeState{}, err
		}
	}
	capacity := min(numShards, eagerShardLimit)
	shardMax := make([]int32, 0, capacity)
	var ts TypeState
	if s.Kind == schema.ObjectKind {
		filtered, fieldMap := filterObjectSchema(s, filter)
		st := &ObjectState{Schema: filtered, Shards: make([]ObjectShard, 0, capacity), lookup: newFieldLookup(filtered.Fields)}
		for i := range numShards {
			sh, err := readObjectShard(in, s, filtered, fieldMap, nil)
			if err != nil {
				return TypeState{}, fmt.Errorf("shard %d: %w", i, err)
			}
			st.Shards = append(st.Shards, sh)
			shardMax = append(shardMax, sh.MaxOrdinal)
		}
		ts = TypeState{Schema: filtered, Object: st}
	} else {
		cs := collState{kind: s.Kind, shards: make([]collShard, 0, capacity)}
		for i := range numShards {
			c, err := readCollShard(in, s.Kind, nil)
			if err != nil {
				return TypeState{}, fmt.Errorf("shard %d: %w", i, err)
			}
			cs.shards = append(cs.shards, c)
			shardMax = append(shardMax, c.maxOrdinal)
		}
		ts = cs.typeState(s)
	}
	if numShards == 1 {
		maxOrdinal = shardMax[0]
	}
	populated, err := in.populated()
	if err != nil {
		return TypeState{}, err
	}
	populated = trimPopulated(populated, maxOrdinal)
	if err := checkShardBounds(populated, shardMax); err != nil {
		return TypeState{}, err
	}
	ts.NumShards = numShards
	mask, shift := int(numShards-1), shardShift(int(numShards))
	switch {
	case ts.Object != nil:
		ts.Object.ShardMask, ts.Object.ShardShift, ts.Object.MaxOrdinal, ts.Object.Populated = mask, shift, maxOrdinal, populated
	case ts.List != nil:
		ts.List.MaxOrdinal, ts.List.Populated = maxOrdinal, populated
	case ts.Set != nil:
		ts.Set.MaxOrdinal, ts.Set.Populated = maxOrdinal, populated
	case ts.Map != nil:
		ts.Map.MaxOrdinal, ts.Map.Populated = maxOrdinal, populated
	}
	return ts, nil
}

// filterObjectSchema returns the schema with the fields filter excludes
// removed, and the position in it of every field of s (-1 if excluded).
func filterObjectSchema(s schema.Schema, filter Filter) (schema.Schema, []int) {
	fieldMap := make([]int, len(s.Fields))
	fields := make([]schema.Field, 0, len(s.Fields))
	for i, f := range s.Fields {
		fieldMap[i] = -1
		if filter.IncludesField(s.Name, f.Name) {
			fieldMap[i] = len(fields)
			fields = append(fields, f)
		}
	}
	if len(fields) == len(s.Fields) {
		return s, fieldMap
	}
	filtered := s
	filtered.Fields = fields
	return filtered, fieldMap
}

// deltaOrdinals receives the removal and addition lists of a delta shard.
type deltaOrdinals struct {
	removals, additions []int32
}

// readObjectShard reads one object shard. blobSchema describes the data in
// the stream; target is the schema of the shard to build, and fieldMap gives
// for each blob field its target position or -1 to drop it.
//
// A snapshot shard (delta == nil) holds MaxOrdinal+1 records and is stored
// with only the target fields. A delta shard holds one record per addition
// and keeps the blob's record layout; target fields it does not carry are
// marked absent.
func readObjectShard(in *input, blobSchema, target schema.Schema, fieldMap []int, delta *deltaOrdinals) (ObjectShard, error) {
	maxOrdinal, err := in.maxOrdinal()
	if err != nil {
		return ObjectShard{}, err
	}
	records := int64(maxOrdinal) + 1
	if delta != nil {
		if delta.removals, err = in.ordinals(); err != nil {
			return ObjectShard{}, fmt.Errorf("removals: %w", err)
		}
		if delta.additions, err = in.ordinals(); err != nil {
			return ObjectShard{}, fmt.Errorf("additions: %w", err)
		}
		if n := len(delta.additions); n > 0 && delta.additions[n-1] > maxOrdinal {
			return ObjectShard{}, corruptf("added ordinal %d beyond max ordinal %d", delta.additions[n-1], maxOrdinal)
		}
		records = int64(len(delta.additions))
	}
	blobBits := make([]uint64, len(blobSchema.Fields))
	var blobRecordBits uint64
	for i := range blobBits {
		if blobBits[i], err = in.bitWidth("field width", maxFieldBits); err != nil {
			return ObjectShard{}, err
		}
		blobRecordBits += blobBits[i]
	}
	fixed, err := in.packed()
	if err != nil {
		return ObjectShard{}, err
	}
	if uint64(records)*blobRecordBits > fixed.bitLen() {
		return ObjectShard{}, corruptf("fixed-length data holds %d bits, %d records need %d", fixed.bitLen(), records, uint64(records)*blobRecordBits)
	}
	varData := make([][]byte, len(target.Fields))
	for i := range blobSchema.Fields {
		if fieldMap[i] < 0 {
			if err := in.skipVarData(); err != nil {
				return ObjectShard{}, err
			}
			continue
		}
		data, err := in.varData()
		if err != nil {
			return ObjectShard{}, err
		}
		if len(data) > 0 {
			varData[fieldMap[i]] = data
		}
	}

	var sh ObjectShard
	if delta == nil {
		bits := make([]uint64, len(target.Fields))
		for i, b := range blobBits {
			if fieldMap[i] >= 0 {
				bits[fieldMap[i]] = b
			}
		}
		if len(target.Fields) < len(blobSchema.Fields) {
			fixed = dropFields(fixed, blobBits, fieldMap, records)
		}
		sh = newObjectShard(target, maxOrdinal, bits, fixed, varData)
	} else {
		layout := make([]fieldLayout, len(target.Fields))
		var offset uint64
		for i, b := range blobBits {
			if t := fieldMap[i]; t >= 0 {
				layout[t] = makeFieldLayout(isVarType(target.Fields[t].Type), offset, b)
			}
			offset += b
		}
		sh = shardFromLayout(maxOrdinal, layout, blobRecordBits, fixed, varData)
	}
	if err := validateVarFields(&sh, int32(records)); err != nil {
		return ObjectShard{}, err
	}
	return sh, nil
}

// dropFields rewrites fixed-length records keeping only the fields fieldMap
// retains, as Java does when a filter excludes fields.
func dropFields(fixed PackedArray, bits []uint64, fieldMap []int, records int64) PackedArray {
	var keptBits uint64
	for i, b := range bits {
		if fieldMap[i] >= 0 {
			keptBits += b
		}
	}
	out := newPackedArray(keptBits * uint64(records))
	if keptBits == 0 {
		return out
	}
	var src, dst uint64
	for r := int64(0); r < records; r++ {
		for i, b := range bits {
			if fieldMap[i] >= 0 {
				out.copyBits(fixed, src, dst, b)
				dst += b
			}
			src += b
		}
	}
	return out
}

// validateVarFields checks that the end offsets of every variable-length
// field never decrease and stay within the field's bytes, which every read
// and delta application relies on.
func validateVarFields(sh *ObjectShard, records int32) error {
	for f := range sh.fields {
		l := &sh.fields[f]
		if !l.isVar || !l.present || l.bits == 0 {
			continue
		}
		limit := uint64(len(sh.VarData[f]))
		var prev uint64
		for r := int32(0); r < records; r++ {
			end := sh.varEnd(r, f)
			if end < prev || end > limit {
				return corruptf("field %d of record %d ends at byte %d (previous %d, data %d)", f, r, end, prev, limit)
			}
			prev = end
		}
	}
	return nil
}

// readCollShard reads one list, set or map shard. A delta shard holds one
// record per addition.
func readCollShard(in *input, kind schema.Kind, delta *deltaOrdinals) (collShard, error) {
	var c collShard
	var err error
	if c.maxOrdinal, err = in.maxOrdinal(); err != nil {
		return c, err
	}
	records := int64(c.maxOrdinal) + 1
	if delta != nil {
		if delta.removals, err = in.ordinals(); err != nil {
			return c, fmt.Errorf("removals: %w", err)
		}
		if delta.additions, err = in.ordinals(); err != nil {
			return c, fmt.Errorf("additions: %w", err)
		}
		if n := len(delta.additions); n > 0 && delta.additions[n-1] > c.maxOrdinal {
			return c, corruptf("added ordinal %d beyond max ordinal %d", delta.additions[n-1], c.maxOrdinal)
		}
		records = int64(len(delta.additions))
	}
	if c.ptrBits, err = in.bitWidth("pointer width", maxPointerBits); err != nil {
		return c, err
	}
	switch kind {
	case schema.ListKind:
		if c.unitBits, err = in.bitWidth("element width", maxElementBits); err != nil {
			return c, err
		}
	case schema.SetKind:
		if c.sizeBits, err = in.bitWidth("size width", maxPointerBits); err != nil {
			return c, err
		}
		if c.unitBits, err = in.bitWidth("element width", maxElementBits); err != nil {
			return c, err
		}
		c.keyBits = c.unitBits
	case schema.MapKind:
		if c.sizeBits, err = in.bitWidth("size width", maxPointerBits); err != nil {
			return c, err
		}
		if c.keyBits, err = in.bitWidth("key width", maxElementBits); err != nil {
			return c, err
		}
		valueBits, err := in.bitWidth("value width", maxElementBits)
		if err != nil {
			return c, err
		}
		c.unitBits = c.keyBits + valueBits
	default:
		return c, corruptf("unknown schema kind %d", kind)
	}
	if kind != schema.ListKind && c.keyBits == 0 {
		// The empty-bucket marker is all ones in the key's width: with a
		// width of 0 every bucket would read as empty, and turn into an
		// entry once a delta or reshard widens the field. Java's widths
		// are at least 1.
		return c, corruptf("a set element or map key width of 0")
	}
	if c.ptrBits+c.sizeBits > 64 {
		return c, corruptf("record header of %d bits", c.ptrBits+c.sizeBits)
	}
	if c.totalUnits, err = in.length("element count"); err != nil {
		return c, err
	}
	if c.headers, err = in.packed(); err != nil {
		return c, err
	}
	if c.units, err = in.packed(); err != nil {
		return c, err
	}
	if uint64(records)*c.headerBits() > c.headers.bitLen() {
		return c, corruptf("pointer data holds %d bits, %d records need %d", c.headers.bitLen(), records, uint64(records)*c.headerBits())
	}
	// The pointers must not decrease and must stay within the units.
	unitLimit := c.units.bitLen()
	if c.unitBits > 0 {
		unitLimit /= c.unitBits
	}
	if delta == nil {
		// In a snapshot the declared total describes this shard's data;
		// in a delta it describes the resulting state.
		unitLimit = min(unitLimit, uint64(c.totalUnits))
	}
	// Zero-width headers always have end and size zero. Their count
	// costs no data, so it must not cost a loop either.
	if c.headerBits() == 0 {
		records = 0
	}
	var prev uint64
	for r := int32(0); int64(r) < records; r++ {
		end := c.end(r)
		if end < prev || end > unitLimit {
			return c, corruptf("record %d ends at element %d (previous %d, limit %d)", r, end, prev, unitLimit)
		}
		if c.sizeBits > 0 && c.size(r) > end-prev {
			return c, corruptf("record %d holds more elements than buckets", r)
		}
		prev = end
	}
	if delta != nil {
		c.totalUnits = int64(prev)
	}
	return c, nil
}

// discardType skips the payload of a type the reader does not keep.
func discardType(in *input, s schema.Schema, numShards int32, isDelta bool) error {
	if numShards > 1 {
		if _, err := in.vint(); err != nil {
			return err
		}
	}
	for i := int32(0); i < numShards; i++ {
		if _, err := in.vint(); err != nil {
			return err
		}
		if isDelta {
			if err := in.skipOrdinals(); err != nil {
				return err
			}
			if err := in.skipOrdinals(); err != nil {
				return err
			}
		}
		widths := 0
		switch s.Kind {
		case schema.ObjectKind:
			widths = len(s.Fields)
		case schema.ListKind:
			widths = 2
		case schema.SetKind:
			widths = 3
		case schema.MapKind:
			widths = 4
		default:
			return corruptf("unknown schema kind %d", s.Kind)
		}
		for j := 0; j < widths; j++ {
			if _, err := in.vint(); err != nil {
				return err
			}
		}
		if s.Kind == schema.ObjectKind {
			if err := in.skipPacked(); err != nil {
				return err
			}
			for range s.Fields {
				if err := in.skipVarData(); err != nil {
					return err
				}
			}
			continue
		}
		if _, err := in.vlong(); err != nil {
			return err
		}
		if err := in.skipPacked(); err != nil {
			return err
		}
		if err := in.skipPacked(); err != nil {
			return err
		}
	}
	if !isDelta {
		_, err := in.populated()
		return err
	}
	return nil
}
