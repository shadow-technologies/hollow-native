package write

import (
	"bytes"
	"encoding/binary"
	"fmt"
	"io"
	"math"
	"math/bits"
	"sort"
	"unicode/utf16"

	"github.com/shadow-technologies/hollow-native/go/blob"
	hollowenc "github.com/shadow-technologies/hollow-native/go/internal/encoding"
	"github.com/shadow-technologies/hollow-native/go/internal/javadata"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

type Ref int32

type Engine struct {
	types map[string]*ObjectType
	lists map[string]*ListType
	sets  map[string]*SetType
	maps  map[string]*MapType
	order []string

	snapshotSizeHint int
}

type ObjectType struct {
	Schema    schema.Schema
	Records   []Record
	NumShards int32

	statsValid      bool
	statsRecordSize int
	statsCache      objectStats
}

type Record map[string]any

type ListType struct {
	Schema    schema.Schema
	Records   [][]Ref
	NumShards int32
	Restored  *read.ListState
}

type SetType struct {
	Schema    schema.Schema
	Records   [][]Ref
	NumShards int32
	Restored  *read.SetState
}

type MapType struct {
	Schema    schema.Schema
	Records   [][]MapEntry
	NumShards int32
	Restored  *read.MapState
}

type MapEntry struct {
	Key   Ref
	Value Ref
}

func New() *Engine {
	return &Engine{
		types: map[string]*ObjectType{},
		lists: map[string]*ListType{},
		sets:  map[string]*SetType{},
		maps:  map[string]*MapType{},
	}
}

func (e *Engine) AddType(s schema.Schema) error {
	return e.AddTypeWithShards(s, 1)
}

func (e *Engine) AddTypeWithShards(s schema.Schema, numShards int32) error {
	if e.hasType(s.Name) {
		return nil
	}
	if err := s.Validate(); err != nil {
		return err
	}
	if numShards <= 0 || numShards&(numShards-1) != 0 {
		return fmt.Errorf("number of shards must be a power of two: %d", numShards)
	}
	switch s.Kind {
	case schema.ObjectKind:
		e.types[s.Name] = &ObjectType{Schema: s, NumShards: numShards}
	case schema.ListKind:
		e.lists[s.Name] = &ListType{Schema: s, NumShards: numShards}
	case schema.SetKind:
		e.sets[s.Name] = &SetType{Schema: s, NumShards: numShards}
	case schema.MapKind:
		e.maps[s.Name] = &MapType{Schema: s, NumShards: numShards}
	default:
		return fmt.Errorf("unsupported schema kind %s", s.Kind)
	}
	e.order = append(e.order, s.Name)
	return nil
}

func (e *Engine) Add(typeName string, record Record) (int32, error) {
	typ := e.types[typeName]
	if typ == nil {
		return -1, fmt.Errorf("unknown type %s", typeName)
	}
	typ.Records = append(typ.Records, record)
	typ.statsValid = false
	return int32(len(typ.Records) - 1), nil
}

func (e *Engine) AddList(typeName string, elements []Ref) (int32, error) {
	typ := e.lists[typeName]
	if typ == nil {
		return -1, fmt.Errorf("unknown list type %s", typeName)
	}
	typ.Records = append(typ.Records, append([]Ref(nil), elements...))
	return int32(len(typ.Records) - 1), nil
}

func (e *Engine) AddSet(typeName string, elements []Ref) (int32, error) {
	typ := e.sets[typeName]
	if typ == nil {
		return -1, fmt.Errorf("unknown set type %s", typeName)
	}
	typ.Records = append(typ.Records, append([]Ref(nil), elements...))
	return int32(len(typ.Records) - 1), nil
}

func (e *Engine) AddMap(typeName string, entries []MapEntry) (int32, error) {
	typ := e.maps[typeName]
	if typ == nil {
		return -1, fmt.Errorf("unknown map type %s", typeName)
	}
	typ.Records = append(typ.Records, append([]MapEntry(nil), entries...))
	return int32(len(typ.Records) - 1), nil
}

func (e *Engine) AddString(value string) (int32, error) {
	if e.types["String"] == nil {
		s, err := schema.Object("String", []schema.Field{{Name: "value", Type: schema.String}})
		if err != nil {
			return -1, err
		}
		if err := e.AddType(s); err != nil {
			return -1, err
		}
	}
	return e.Add("String", Record{"value": value})
}

func (e *Engine) WriteSnapshot(w io.Writer) error {
	var (
		buf       *bytes.Buffer
		startSize int
	)
	if out, ok := w.(*bytes.Buffer); ok {
		if e.snapshotSizeHint > 0 {
			out.Grow(e.snapshotSizeHint)
		}
		buf = out
		startSize = out.Len()
	}
	schemas := e.schemas()
	if err := writeHeader(w, blob.Header{
		BlobFormatVersion:   blob.HeaderVersion,
		OriginRandomizedTag: 0,
		DestRandomizedTag:   1,
		Schemas:             schemas,
		HeaderTags:          map[string]string{},
	}); err != nil {
		return err
	}
	bw := byteWriter{w: w}
	if err := hollowenc.WriteVInt(bw, int32(len(schemas))); err != nil {
		return err
	}
	for _, name := range e.order {
		s := e.schemaByName(name)
		if err := schema.WriteBinary(w, s); err != nil {
			return err
		}
		numShards := e.numShardsByName(name)
		if err := writeNumShards(w, numShards); err != nil {
			return err
		}
		switch s.Kind {
		case schema.ObjectKind:
			if err := writeObjectSnapshot(w, e.types[name]); err != nil {
				return fmt.Errorf("write %s snapshot: %w", name, err)
			}
		case schema.ListKind:
			if err := writeListSnapshot(w, e.lists[name]); err != nil {
				return fmt.Errorf("write %s snapshot: %w", name, err)
			}
		case schema.SetKind:
			if err := writeSetSnapshot(w, e.sets[name]); err != nil {
				return fmt.Errorf("write %s snapshot: %w", name, err)
			}
		case schema.MapKind:
			if err := writeMapSnapshot(w, e.maps[name]); err != nil {
				return fmt.Errorf("write %s snapshot: %w", name, err)
			}
		}
	}
	if buf != nil {
		if size := buf.Len() - startSize; size > 0 {
			e.snapshotSizeHint = size
		}
	}
	return nil
}

func (e *Engine) WriteDeltaFrom(previous *Engine, w io.Writer) error {
	if previous == nil {
		return fmt.Errorf("previous engine is required")
	}
	changed := e.changedSchemas(previous)
	if err := writeHeader(w, blob.Header{
		BlobFormatVersion:   blob.HeaderVersion,
		OriginRandomizedTag: 1,
		DestRandomizedTag:   2,
		Schemas:             changed,
		HeaderTags:          map[string]string{},
	}); err != nil {
		return err
	}
	bw := byteWriter{w: w}
	if err := hollowenc.WriteVInt(bw, int32(len(changed))); err != nil {
		return err
	}
	for _, s := range changed {
		if err := schema.WriteBinary(w, s); err != nil {
			return err
		}
		numShards := e.numShardsByName(s.Name)
		if err := writeNumShards(w, numShards); err != nil {
			return err
		}
		switch s.Kind {
		case schema.ObjectKind:
			curr := e.types[s.Name]
			prev := previous.types[s.Name]
			if prev == nil {
				return fmt.Errorf("delta currently requires previous type %s", s.Name)
			}
			if err := writeObjectDelta(w, prev, curr); err != nil {
				return fmt.Errorf("write %s delta: %w", s.Name, err)
			}
		case schema.ListKind:
			curr := e.lists[s.Name]
			prev := previous.lists[s.Name]
			if prev == nil {
				return fmt.Errorf("delta currently requires previous list type %s", s.Name)
			}
			if err := writeListDelta(w, prev, curr); err != nil {
				return fmt.Errorf("write %s delta: %w", s.Name, err)
			}
		case schema.SetKind:
			curr := e.sets[s.Name]
			prev := previous.sets[s.Name]
			if prev == nil {
				return fmt.Errorf("delta currently requires previous set type %s", s.Name)
			}
			if err := writeSetDelta(w, prev, curr); err != nil {
				return fmt.Errorf("write %s delta: %w", s.Name, err)
			}
		case schema.MapKind:
			curr := e.maps[s.Name]
			prev := previous.maps[s.Name]
			if prev == nil {
				return fmt.Errorf("delta currently requires previous map type %s", s.Name)
			}
			if err := writeMapDelta(w, prev, curr); err != nil {
				return fmt.Errorf("write %s delta: %w", s.Name, err)
			}
		default:
			return fmt.Errorf("delta currently supports object/list/set/map types, got %s", s.Kind)
		}
	}
	return nil
}

func (e *Engine) WriteReverseDeltaTo(previous *Engine, w io.Writer) error {
	if previous == nil {
		return fmt.Errorf("previous engine is required")
	}
	changed := e.changedSchemas(previous)
	if err := writeHeader(w, blob.Header{
		BlobFormatVersion:   blob.HeaderVersion,
		OriginRandomizedTag: 2,
		DestRandomizedTag:   1,
		Schemas:             changed,
		HeaderTags:          map[string]string{},
	}); err != nil {
		return err
	}
	bw := byteWriter{w: w}
	if err := hollowenc.WriteVInt(bw, int32(len(changed))); err != nil {
		return err
	}
	for _, s := range changed {
		if err := schema.WriteBinary(w, s); err != nil {
			return err
		}
		numShards := e.numShardsByName(s.Name)
		if err := writeNumShards(w, numShards); err != nil {
			return err
		}
		switch s.Kind {
		case schema.ObjectKind:
			curr := e.types[s.Name]
			prev := previous.types[s.Name]
			if prev == nil {
				return fmt.Errorf("reverse delta currently requires previous type %s", s.Name)
			}
			if err := writeObjectReverseDelta(w, prev, curr); err != nil {
				return fmt.Errorf("write %s reverse delta: %w", s.Name, err)
			}
		case schema.ListKind:
			curr := e.lists[s.Name]
			prev := previous.lists[s.Name]
			if prev == nil {
				return fmt.Errorf("reverse delta currently requires previous list type %s", s.Name)
			}
			if err := writeListReverseDelta(w, prev, curr); err != nil {
				return fmt.Errorf("write %s reverse delta: %w", s.Name, err)
			}
		case schema.SetKind:
			curr := e.sets[s.Name]
			prev := previous.sets[s.Name]
			if prev == nil {
				return fmt.Errorf("reverse delta currently requires previous set type %s", s.Name)
			}
			if err := writeSetReverseDelta(w, prev, curr); err != nil {
				return fmt.Errorf("write %s reverse delta: %w", s.Name, err)
			}
		case schema.MapKind:
			curr := e.maps[s.Name]
			prev := previous.maps[s.Name]
			if prev == nil {
				return fmt.Errorf("reverse delta currently requires previous map type %s", s.Name)
			}
			if err := writeMapReverseDelta(w, prev, curr); err != nil {
				return fmt.Errorf("write %s reverse delta: %w", s.Name, err)
			}
		default:
			return fmt.Errorf("reverse delta currently supports object/list/set/map types, got %s", s.Kind)
		}
	}
	return nil
}

func (e *Engine) changedSchemas(previous *Engine) []schema.Schema {
	var out []schema.Schema
	for _, name := range e.order {
		curr := e.types[name]
		prev := previous.types[name]
		if curr != nil && (prev == nil || objectRecordsChanged(prev.Records, curr.Records)) {
			out = append(out, curr.Schema)
			continue
		}
		currList := e.lists[name]
		prevList := previous.lists[name]
		if currList != nil && (prevList == nil || !refListsEqual(prevList.Records, currList.Records)) {
			out = append(out, currList.Schema)
			continue
		}
		currSet := e.sets[name]
		prevSet := previous.sets[name]
		if currSet != nil && (prevSet == nil || !refListsEqual(prevSet.Records, currSet.Records)) {
			out = append(out, currSet.Schema)
			continue
		}
		currMap := e.maps[name]
		prevMap := previous.maps[name]
		if currMap != nil && (prevMap == nil || !mapRecordsEqual(prevMap.Records, currMap.Records)) {
			out = append(out, currMap.Schema)
		}
	}
	return out
}

func (e *Engine) schemas() []schema.Schema {
	out := make([]schema.Schema, 0, len(e.order))
	for _, name := range e.order {
		out = append(out, e.schemaByName(name))
	}
	return out
}

func (e *Engine) hasType(name string) bool {
	return e.types[name] != nil || e.lists[name] != nil || e.sets[name] != nil || e.maps[name] != nil
}

func (e *Engine) schemaByName(name string) schema.Schema {
	if typ := e.types[name]; typ != nil {
		return typ.Schema
	}
	if typ := e.lists[name]; typ != nil {
		return typ.Schema
	}
	if typ := e.sets[name]; typ != nil {
		return typ.Schema
	}
	return e.maps[name].Schema
}

func (e *Engine) numShardsByName(name string) int32 {
	if typ := e.types[name]; typ != nil {
		return typ.NumShards
	}
	if typ := e.lists[name]; typ != nil {
		return typ.NumShards
	}
	if typ := e.sets[name]; typ != nil {
		return typ.NumShards
	}
	return e.maps[name].NumShards
}

type objectStats struct {
	bitsPerField []int
	bitOffset    []uint64
	nullValue    []uint64
	bitsPerRec   uint64
	varSizes     []int
}

func writeObjectSnapshot(w io.Writer, typ *ObjectType) error {
	stats, err := calculateStats(typ)
	if err != nil {
		return err
	}
	bw := byteWriter{w: w}
	maxOrdinal := int32(len(typ.Records) - 1)
	if typ.NumShards > 1 {
		if err := hollowenc.WriteVInt(bw, maxOrdinal); err != nil {
			return err
		}
		for shard := int32(0); shard < typ.NumShards; shard++ {
			if err := writeObjectSnapshotShard(w, typ.Schema, shardRecords(typ.Records, shard, typ.NumShards), stats); err != nil {
				return err
			}
		}
		return writePopulatedOrdinals(w, len(typ.Records))
	}
	if err := writeObjectSnapshotShard(w, typ.Schema, typ.Records, stats); err != nil {
		return err
	}
	return writePopulatedOrdinals(w, len(typ.Records))
}

func writeObjectSnapshotShard(w io.Writer, objectSchema schema.Schema, records []Record, stats objectStats) error {
	bw := byteWriter{w: w}
	maxOrdinal := int32(len(records) - 1)
	if err := hollowenc.WriteVInt(bw, maxOrdinal); err != nil {
		return err
	}
	for _, fieldBits := range stats.bitsPerField {
		if err := hollowenc.WriteVInt(bw, int32(fieldBits)); err != nil {
			return err
		}
	}

	fixed := hollowenc.NewFixedLengthArray(stats.bitsPerRec * uint64(len(records)))
	varData := make([]bytes.Buffer, len(objectSchema.Fields))
	for fieldIdx := range objectSchema.Fields {
		if stats.varSizes[fieldIdx] > 0 {
			varData[fieldIdx].Grow(stats.varSizes[fieldIdx])
		}
	}
	for ordinal, record := range records {
		for fieldIdx, field := range objectSchema.Fields {
			offset := uint64(ordinal)*stats.bitsPerRec + stats.bitOffset[fieldIdx]
			value, ok := record[field.Name]
			if !ok || value == nil {
				writeNullField(&fixed, offset, stats, fieldIdx, field, &varData[fieldIdx])
				continue
			}
			if err := writeField(&fixed, offset, stats, fieldIdx, field, value, &varData[fieldIdx]); err != nil {
				return err
			}
		}
	}
	if err := fixed.Write(w); err != nil {
		return err
	}
	for i := range objectSchema.Fields {
		if err := hollowenc.WriteVLong(bw, int64(varData[i].Len())); err != nil {
			return err
		}
		if _, err := w.Write(varData[i].Bytes()); err != nil {
			return err
		}
	}
	return nil
}

func shardRecords(records []Record, shard, numShards int32) []Record {
	var out []Record
	for ordinal := shard; int(ordinal) < len(records); ordinal += numShards {
		out = append(out, records[ordinal])
	}
	return out
}

func shardLists(records [][]Ref, shard, numShards int32) [][]Ref {
	var out [][]Ref
	for ordinal := shard; int(ordinal) < len(records); ordinal += numShards {
		out = append(out, records[ordinal])
	}
	return out
}

func shardSets(records [][]Ref, shard, numShards int32) [][]Ref {
	return shardLists(records, shard, numShards)
}

func shardMaps(records [][]MapEntry, shard, numShards int32) [][]MapEntry {
	var out [][]MapEntry
	for ordinal := shard; int(ordinal) < len(records); ordinal += numShards {
		out = append(out, records[ordinal])
	}
	return out
}

func writeListSnapshot(w io.Writer, typ *ListType) error {
	if typ.Restored != nil {
		return writeRestoredListSnapshot(w, typ.Restored)
	}
	bw := byteWriter{w: w}
	maxOrdinal := int32(len(typ.Records) - 1)
	if typ.NumShards > 1 {
		if err := hollowenc.WriteVInt(bw, maxOrdinal); err != nil {
			return err
		}
		for shard := int32(0); shard < typ.NumShards; shard++ {
			if err := writeListSnapshotShard(w, shardLists(typ.Records, shard, typ.NumShards)); err != nil {
				return err
			}
		}
		return writePopulatedOrdinals(w, len(typ.Records))
	}
	if err := writeListSnapshotShard(w, typ.Records); err != nil {
		return err
	}
	return writePopulatedOrdinals(w, len(typ.Records))
}

func writeListSnapshotShard(w io.Writer, records [][]Ref) error {
	bw := byteWriter{w: w}
	maxOrdinal := int32(len(records) - 1)
	maxElement, total := maxListElement(records)
	bitsPerElement := bitsRequired(maxElement)
	bitsPerPointer := bitsRequired(uint64(total))
	if err := hollowenc.WriteVInt(bw, maxOrdinal); err != nil {
		return err
	}
	if err := hollowenc.WriteVInt(bw, int32(bitsPerPointer)); err != nil {
		return err
	}
	if err := hollowenc.WriteVInt(bw, int32(bitsPerElement)); err != nil {
		return err
	}
	if err := hollowenc.WriteVLong(bw, int64(total)); err != nil {
		return err
	}
	pointers := hollowenc.NewFixedLengthArray(uint64(len(records) * bitsPerPointer))
	elements := hollowenc.NewFixedLengthArray(uint64(total * bitsPerElement))
	counter := uint64(0)
	for ordinal, list := range records {
		for _, element := range list {
			elements.Set(counter*uint64(bitsPerElement), uint64(bitsPerElement), uint64(element))
			counter++
		}
		pointers.Set(uint64(ordinal*bitsPerPointer), uint64(bitsPerPointer), counter)
	}
	if err := pointers.Write(w); err != nil {
		return err
	}
	if err := elements.Write(w); err != nil {
		return err
	}
	return nil
}

func writeRestoredListSnapshot(w io.Writer, state *read.ListState) error {
	bw := byteWriter{w: w}
	if len(state.Shards) > 1 {
		if err := hollowenc.WriteVInt(bw, maxPopulatedOrdinal(state.Populated)); err != nil {
			return err
		}
	}
	for _, shard := range state.Shards {
		if err := hollowenc.WriteVInt(bw, shard.MaxOrdinal); err != nil {
			return err
		}
		if err := hollowenc.WriteVInt(bw, int32(shard.BitsPerListPointer)); err != nil {
			return err
		}
		if err := hollowenc.WriteVInt(bw, int32(shard.BitsPerElement)); err != nil {
			return err
		}
		if err := hollowenc.WriteVLong(bw, shard.TotalNumberOfElements); err != nil {
			return err
		}
		if err := shard.ListPointerData.Write(w); err != nil {
			return err
		}
		if err := shard.ElementData.Write(w); err != nil {
			return err
		}
	}
	return writePopulatedWords(w, state.Populated)
}

func writeListDelta(w io.Writer, previous, current *ListType) error {
	if current.NumShards > 1 {
		return writeListTransitionDeltaSharded(w, previous.Records, current.Records, current.NumShards)
	}
	return writeListTransitionDelta(w, previous.Records, current.Records)
}

func writeListReverseDelta(w io.Writer, previous, current *ListType) error {
	if current.NumShards > 1 {
		return writeListTransitionDeltaSharded(w, current.Records, previous.Records, current.NumShards)
	}
	return writeListTransitionDelta(w, current.Records, previous.Records)
}

func writeListTransitionDeltaSharded(w io.Writer, from, to [][]Ref, numShards int32) error {
	bw := byteWriter{w: w}
	if err := hollowenc.WriteVInt(bw, int32(len(to)-1)); err != nil {
		return err
	}
	for shard := int32(0); shard < numShards; shard++ {
		if err := writeListTransitionDelta(w, shardLists(from, shard, numShards), shardLists(to, shard, numShards)); err != nil {
			return err
		}
	}
	return nil
}

func writeListTransitionDelta(w io.Writer, from, to [][]Ref) error {
	bw := byteWriter{w: w}
	maxOrdinal := int32(len(to) - 1)
	if err := hollowenc.WriteVInt(bw, maxOrdinal); err != nil {
		return err
	}
	removals, additions := changedListOrdinals(from, to)
	if err := writeGapBytes(w, removals); err != nil {
		return err
	}
	if err := writeGapBytes(w, additions); err != nil {
		return err
	}
	addedRecords := make([][]Ref, len(additions))
	for i, ordinal := range additions {
		addedRecords[i] = to[ordinal]
	}
	return writeListDeltaPayload(w, addedRecords, to)
}

func writeListDeltaPayload(w io.Writer, records [][]Ref, target [][]Ref) error {
	bw := byteWriter{w: w}
	maxElement, total := maxListElement(target)
	_, addedTotal := maxListElement(records)
	bitsPerElement := bitsRequired(maxElement)
	bitsPerPointer := bitsRequired(uint64(total))
	if err := hollowenc.WriteVInt(bw, int32(bitsPerPointer)); err != nil {
		return err
	}
	if err := hollowenc.WriteVInt(bw, int32(bitsPerElement)); err != nil {
		return err
	}
	if err := hollowenc.WriteVLong(bw, int64(total)); err != nil {
		return err
	}
	pointers := hollowenc.NewFixedLengthArray(uint64(len(records) * bitsPerPointer))
	elements := hollowenc.NewFixedLengthArray(uint64(addedTotal * bitsPerElement))
	counter := uint64(0)
	for ordinal, list := range records {
		for _, element := range list {
			elements.Set(counter*uint64(bitsPerElement), uint64(bitsPerElement), uint64(element))
			counter++
		}
		pointers.Set(uint64(ordinal*bitsPerPointer), uint64(bitsPerPointer), counter)
	}
	if err := pointers.Write(w); err != nil {
		return err
	}
	return elements.Write(w)
}

func writeSetSnapshot(w io.Writer, typ *SetType) error {
	if typ.Restored != nil {
		return writeRestoredSetSnapshot(w, typ.Restored)
	}
	bw := byteWriter{w: w}
	maxOrdinal := int32(len(typ.Records) - 1)
	if typ.NumShards > 1 {
		if err := hollowenc.WriteVInt(bw, maxOrdinal); err != nil {
			return err
		}
		for shard := int32(0); shard < typ.NumShards; shard++ {
			if err := writeSetSnapshotShard(w, shardSets(typ.Records, shard, typ.NumShards)); err != nil {
				return err
			}
		}
		return writePopulatedOrdinals(w, len(typ.Records))
	}
	if err := writeSetSnapshotShard(w, typ.Records); err != nil {
		return err
	}
	return writePopulatedOrdinals(w, len(typ.Records))
}

func writeSetSnapshotShard(w io.Writer, records [][]Ref) error {
	bw := byteWriter{w: w}
	maxOrdinal := int32(len(records) - 1)
	maxElement, totalBuckets, maxSize := setStats(records)
	bitsPerElement := bitsRequired(maxElement + 1)
	bitsPerPointer := bitsRequired(uint64(totalBuckets))
	bitsPerSize := bitsRequired(uint64(maxSize))
	fixedBits := bitsPerPointer + bitsPerSize
	if err := hollowenc.WriteVInt(bw, maxOrdinal); err != nil {
		return err
	}
	for _, v := range []int{bitsPerPointer, bitsPerSize, bitsPerElement} {
		if err := hollowenc.WriteVInt(bw, int32(v)); err != nil {
			return err
		}
	}
	if err := hollowenc.WriteVLong(bw, int64(totalBuckets)); err != nil {
		return err
	}
	pointers := hollowenc.NewFixedLengthArray(uint64(len(records) * fixedBits))
	elements := hollowenc.NewFixedLengthArray(uint64(totalBuckets * bitsPerElement))
	empty := (uint64(1) << uint(bitsPerElement)) - 1
	bucketCounter := uint64(0)
	for ordinal, set := range records {
		hashTableSize, _ := hollowenc.HashTableSize(len(set))
		for i := 0; i < hashTableSize; i++ {
			elements.Set((bucketCounter+uint64(i))*uint64(bitsPerElement), uint64(bitsPerElement), empty)
		}
		sorted := append([]Ref(nil), set...)
		sort.Slice(sorted, func(i, j int) bool { return sorted[i] < sorted[j] })
		for _, element := range sorted {
			bucket := uint64(uint32(hollowenc.HashInt(int32(element)))) & uint64(hashTableSize-1)
			for elements.Get((bucketCounter+bucket)*uint64(bitsPerElement), uint64(bitsPerElement)) != empty {
				bucket = (bucket + 1) & uint64(hashTableSize-1)
			}
			elements.Set((bucketCounter+bucket)*uint64(bitsPerElement), uint64(bitsPerElement), uint64(element))
		}
		pointers.Set(uint64(ordinal*fixedBits), uint64(bitsPerPointer), bucketCounter+uint64(hashTableSize))
		pointers.Set(uint64(ordinal*fixedBits+bitsPerPointer), uint64(bitsPerSize), uint64(len(set)))
		bucketCounter += uint64(hashTableSize)
	}
	if err := pointers.Write(w); err != nil {
		return err
	}
	if err := elements.Write(w); err != nil {
		return err
	}
	return nil
}

func writeRestoredSetSnapshot(w io.Writer, state *read.SetState) error {
	bw := byteWriter{w: w}
	if len(state.Shards) > 1 {
		if err := hollowenc.WriteVInt(bw, maxPopulatedOrdinal(state.Populated)); err != nil {
			return err
		}
	}
	for _, shard := range state.Shards {
		if err := hollowenc.WriteVInt(bw, shard.MaxOrdinal); err != nil {
			return err
		}
		for _, v := range []int{shard.BitsPerSetPointer, shard.BitsPerSetSizeValue, shard.BitsPerElement} {
			if err := hollowenc.WriteVInt(bw, int32(v)); err != nil {
				return err
			}
		}
		if err := hollowenc.WriteVLong(bw, shard.TotalNumberOfBuckets); err != nil {
			return err
		}
		if err := shard.SetPointerAndSizeData.Write(w); err != nil {
			return err
		}
		if err := shard.ElementData.Write(w); err != nil {
			return err
		}
	}
	return writePopulatedWords(w, state.Populated)
}

func writeSetDelta(w io.Writer, previous, current *SetType) error {
	if current.NumShards > 1 {
		return writeSetTransitionDeltaSharded(w, previous.Records, current.Records, current.NumShards)
	}
	return writeSetTransitionDelta(w, previous.Records, current.Records)
}

func writeSetReverseDelta(w io.Writer, previous, current *SetType) error {
	if current.NumShards > 1 {
		return writeSetTransitionDeltaSharded(w, current.Records, previous.Records, current.NumShards)
	}
	return writeSetTransitionDelta(w, current.Records, previous.Records)
}

func writeSetTransitionDeltaSharded(w io.Writer, from, to [][]Ref, numShards int32) error {
	bw := byteWriter{w: w}
	if err := hollowenc.WriteVInt(bw, int32(len(to)-1)); err != nil {
		return err
	}
	for shard := int32(0); shard < numShards; shard++ {
		if err := writeSetTransitionDelta(w, shardSets(from, shard, numShards), shardSets(to, shard, numShards)); err != nil {
			return err
		}
	}
	return nil
}

func writeSetTransitionDelta(w io.Writer, from, to [][]Ref) error {
	bw := byteWriter{w: w}
	maxOrdinal := int32(len(to) - 1)
	if err := hollowenc.WriteVInt(bw, maxOrdinal); err != nil {
		return err
	}
	removals, additions := changedListOrdinals(from, to)
	if err := writeGapBytes(w, removals); err != nil {
		return err
	}
	if err := writeGapBytes(w, additions); err != nil {
		return err
	}
	addedRecords := make([][]Ref, len(additions))
	for i, ordinal := range additions {
		addedRecords[i] = to[ordinal]
	}
	return writeSetDeltaPayload(w, addedRecords, to)
}

func writeSetDeltaPayload(w io.Writer, records [][]Ref, target [][]Ref) error {
	bw := byteWriter{w: w}
	maxElement, totalBuckets, maxSize := setStats(target)
	bitsPerElement := bitsRequired(maxElement + 1)
	bitsPerPointer := bitsRequired(uint64(totalBuckets))
	bitsPerSize := bitsRequired(uint64(maxSize))
	fixedBits := bitsPerPointer + bitsPerSize
	if err := hollowenc.WriteVInt(bw, int32(bitsPerPointer)); err != nil {
		return err
	}
	if err := hollowenc.WriteVInt(bw, int32(bitsPerSize)); err != nil {
		return err
	}
	if err := hollowenc.WriteVInt(bw, int32(bitsPerElement)); err != nil {
		return err
	}
	if err := hollowenc.WriteVLong(bw, int64(totalBuckets)); err != nil {
		return err
	}
	_, addedBuckets, _ := setStats(records)
	pointers := hollowenc.NewFixedLengthArray(uint64(len(records) * fixedBits))
	elements := hollowenc.NewFixedLengthArray(uint64(addedBuckets * bitsPerElement))
	empty := (uint64(1) << uint(bitsPerElement)) - 1
	bucketCounter := uint64(0)
	for ordinal, set := range records {
		hashTableSize, _ := hollowenc.HashTableSize(len(set))
		for i := 0; i < hashTableSize; i++ {
			elements.Set((bucketCounter+uint64(i))*uint64(bitsPerElement), uint64(bitsPerElement), empty)
		}
		sorted := append([]Ref(nil), set...)
		sort.Slice(sorted, func(i, j int) bool { return sorted[i] < sorted[j] })
		for _, element := range sorted {
			bucket := uint64(uint32(hollowenc.HashInt(int32(element)))) & uint64(hashTableSize-1)
			for elements.Get((bucketCounter+bucket)*uint64(bitsPerElement), uint64(bitsPerElement)) != empty {
				bucket = (bucket + 1) & uint64(hashTableSize-1)
			}
			elements.Set((bucketCounter+bucket)*uint64(bitsPerElement), uint64(bitsPerElement), uint64(element))
		}
		pointers.Set(uint64(ordinal*fixedBits), uint64(bitsPerPointer), bucketCounter+uint64(hashTableSize))
		pointers.Set(uint64(ordinal*fixedBits+bitsPerPointer), uint64(bitsPerSize), uint64(len(set)))
		bucketCounter += uint64(hashTableSize)
	}
	if err := pointers.Write(w); err != nil {
		return err
	}
	return elements.Write(w)
}

func writeMapSnapshot(w io.Writer, typ *MapType) error {
	if typ.Restored != nil {
		return writeRestoredMapSnapshot(w, typ.Restored)
	}
	bw := byteWriter{w: w}
	maxOrdinal := int32(len(typ.Records) - 1)
	if typ.NumShards > 1 {
		if err := hollowenc.WriteVInt(bw, maxOrdinal); err != nil {
			return err
		}
		for shard := int32(0); shard < typ.NumShards; shard++ {
			if err := writeMapSnapshotShard(w, shardMaps(typ.Records, shard, typ.NumShards)); err != nil {
				return err
			}
		}
		return writePopulatedOrdinals(w, len(typ.Records))
	}
	if err := writeMapSnapshotShard(w, typ.Records); err != nil {
		return err
	}
	return writePopulatedOrdinals(w, len(typ.Records))
}

func writeMapSnapshotShard(w io.Writer, records [][]MapEntry) error {
	bw := byteWriter{w: w}
	maxOrdinal := int32(len(records) - 1)
	maxKey, maxValue, totalBuckets, maxSize := mapStats(records)
	bitsPerKey := bitsRequired(maxKey + 1)
	bitsPerValue := bitsRequired(maxValue)
	bitsPerPointer := bitsRequired(uint64(totalBuckets))
	bitsPerSize := bitsRequired(uint64(maxSize))
	fixedBits := bitsPerPointer + bitsPerSize
	entryBits := bitsPerKey + bitsPerValue
	if err := hollowenc.WriteVInt(bw, maxOrdinal); err != nil {
		return err
	}
	for _, v := range []int{bitsPerPointer, bitsPerSize, bitsPerKey, bitsPerValue} {
		if err := hollowenc.WriteVInt(bw, int32(v)); err != nil {
			return err
		}
	}
	if err := hollowenc.WriteVLong(bw, int64(totalBuckets)); err != nil {
		return err
	}
	pointers := hollowenc.NewFixedLengthArray(uint64(len(records) * fixedBits))
	entries := hollowenc.NewFixedLengthArray(uint64(totalBuckets * entryBits))
	empty := (uint64(1) << uint(bitsPerKey)) - 1
	bucketCounter := uint64(0)
	for ordinal, record := range records {
		hashTableSize, _ := hollowenc.HashTableSize(len(record))
		for i := 0; i < hashTableSize; i++ {
			entries.Set((bucketCounter+uint64(i))*uint64(entryBits), uint64(bitsPerKey), empty)
		}
		sorted := append([]MapEntry(nil), record...)
		sort.Slice(sorted, func(i, j int) bool {
			if sorted[i].Key == sorted[j].Key {
				return sorted[i].Value < sorted[j].Value
			}
			return sorted[i].Key < sorted[j].Key
		})
		for _, entry := range sorted {
			bucket := uint64(uint32(hollowenc.HashInt(int32(entry.Key)))) & uint64(hashTableSize-1)
			for entries.Get((bucketCounter+bucket)*uint64(entryBits), uint64(bitsPerKey)) != empty {
				bucket = (bucket + 1) & uint64(hashTableSize-1)
			}
			offset := (bucketCounter + bucket) * uint64(entryBits)
			entries.Set(offset, uint64(bitsPerKey), uint64(entry.Key))
			entries.Set(offset+uint64(bitsPerKey), uint64(bitsPerValue), uint64(entry.Value))
		}
		pointers.Set(uint64(ordinal*fixedBits), uint64(bitsPerPointer), bucketCounter+uint64(hashTableSize))
		pointers.Set(uint64(ordinal*fixedBits+bitsPerPointer), uint64(bitsPerSize), uint64(len(record)))
		bucketCounter += uint64(hashTableSize)
	}
	if err := pointers.Write(w); err != nil {
		return err
	}
	if err := entries.Write(w); err != nil {
		return err
	}
	return nil
}

func writeRestoredMapSnapshot(w io.Writer, state *read.MapState) error {
	bw := byteWriter{w: w}
	if len(state.Shards) > 1 {
		if err := hollowenc.WriteVInt(bw, maxPopulatedOrdinal(state.Populated)); err != nil {
			return err
		}
	}
	for _, shard := range state.Shards {
		if err := hollowenc.WriteVInt(bw, shard.MaxOrdinal); err != nil {
			return err
		}
		for _, v := range []int{shard.BitsPerMapPointer, shard.BitsPerMapSizeValue, shard.BitsPerKeyElement, shard.BitsPerValueElement} {
			if err := hollowenc.WriteVInt(bw, int32(v)); err != nil {
				return err
			}
		}
		if err := hollowenc.WriteVLong(bw, shard.TotalNumberOfBuckets); err != nil {
			return err
		}
		if err := shard.MapPointerAndSizeData.Write(w); err != nil {
			return err
		}
		if err := shard.EntryData.Write(w); err != nil {
			return err
		}
	}
	return writePopulatedWords(w, state.Populated)
}

func writeMapDelta(w io.Writer, previous, current *MapType) error {
	if current.NumShards > 1 {
		return writeMapTransitionDeltaSharded(w, previous.Records, current.Records, current.NumShards)
	}
	return writeMapTransitionDelta(w, previous.Records, current.Records)
}

func writeMapReverseDelta(w io.Writer, previous, current *MapType) error {
	if current.NumShards > 1 {
		return writeMapTransitionDeltaSharded(w, current.Records, previous.Records, current.NumShards)
	}
	return writeMapTransitionDelta(w, current.Records, previous.Records)
}

func writeMapTransitionDeltaSharded(w io.Writer, from, to [][]MapEntry, numShards int32) error {
	bw := byteWriter{w: w}
	if err := hollowenc.WriteVInt(bw, int32(len(to)-1)); err != nil {
		return err
	}
	for shard := int32(0); shard < numShards; shard++ {
		if err := writeMapTransitionDelta(w, shardMaps(from, shard, numShards), shardMaps(to, shard, numShards)); err != nil {
			return err
		}
	}
	return nil
}

func writeMapTransitionDelta(w io.Writer, from, to [][]MapEntry) error {
	bw := byteWriter{w: w}
	maxOrdinal := int32(len(to) - 1)
	if err := hollowenc.WriteVInt(bw, maxOrdinal); err != nil {
		return err
	}
	removals, additions := changedMapOrdinals(from, to)
	if err := writeGapBytes(w, removals); err != nil {
		return err
	}
	if err := writeGapBytes(w, additions); err != nil {
		return err
	}
	addedRecords := make([][]MapEntry, len(additions))
	for i, ordinal := range additions {
		addedRecords[i] = to[ordinal]
	}
	return writeMapDeltaPayload(w, addedRecords, to)
}

func writeMapDeltaPayload(w io.Writer, records [][]MapEntry, target [][]MapEntry) error {
	bw := byteWriter{w: w}
	maxKey, maxValue, totalBuckets, maxSize := mapStats(target)
	bitsPerKey := bitsRequired(maxKey + 1)
	bitsPerValue := bitsRequired(maxValue)
	bitsPerPointer := bitsRequired(uint64(totalBuckets))
	bitsPerSize := bitsRequired(uint64(maxSize))
	fixedBits := bitsPerPointer + bitsPerSize
	entryBits := bitsPerKey + bitsPerValue
	for _, v := range []int{bitsPerPointer, bitsPerSize, bitsPerKey, bitsPerValue} {
		if err := hollowenc.WriteVInt(bw, int32(v)); err != nil {
			return err
		}
	}
	if err := hollowenc.WriteVLong(bw, int64(totalBuckets)); err != nil {
		return err
	}
	_, _, addedBuckets, _ := mapStats(records)
	pointers := hollowenc.NewFixedLengthArray(uint64(len(records) * fixedBits))
	entries := hollowenc.NewFixedLengthArray(uint64(addedBuckets * entryBits))
	empty := (uint64(1) << uint(bitsPerKey)) - 1
	bucketCounter := uint64(0)
	for ordinal, record := range records {
		hashTableSize, _ := hollowenc.HashTableSize(len(record))
		for i := 0; i < hashTableSize; i++ {
			entries.Set((bucketCounter+uint64(i))*uint64(entryBits), uint64(bitsPerKey), empty)
		}
		sorted := append([]MapEntry(nil), record...)
		sort.Slice(sorted, func(i, j int) bool {
			if sorted[i].Key == sorted[j].Key {
				return sorted[i].Value < sorted[j].Value
			}
			return sorted[i].Key < sorted[j].Key
		})
		for _, entry := range sorted {
			bucket := uint64(uint32(hollowenc.HashInt(int32(entry.Key)))) & uint64(hashTableSize-1)
			for entries.Get((bucketCounter+bucket)*uint64(entryBits), uint64(bitsPerKey)) != empty {
				bucket = (bucket + 1) & uint64(hashTableSize-1)
			}
			offset := (bucketCounter + bucket) * uint64(entryBits)
			entries.Set(offset, uint64(bitsPerKey), uint64(entry.Key))
			entries.Set(offset+uint64(bitsPerKey), uint64(bitsPerValue), uint64(entry.Value))
		}
		pointers.Set(uint64(ordinal*fixedBits), uint64(bitsPerPointer), bucketCounter+uint64(hashTableSize))
		pointers.Set(uint64(ordinal*fixedBits+bitsPerPointer), uint64(bitsPerSize), uint64(len(record)))
		bucketCounter += uint64(hashTableSize)
	}
	if err := pointers.Write(w); err != nil {
		return err
	}
	return entries.Write(w)
}

func writeObjectDelta(w io.Writer, previous, current *ObjectType) error {
	if current.NumShards > 1 {
		return writeObjectTransitionDeltaSharded(w, previous, current, previous.Records, current.Records)
	}
	return writeObjectTransitionDelta(w, previous, current)
}

func writeObjectTransitionDeltaSharded(w io.Writer, previous, current *ObjectType, from, to []Record) error {
	stats, err := calculateTransitionStats(previous, current)
	if err != nil {
		return err
	}
	bw := byteWriter{w: w}
	maxOrdinal := int32(max(len(from), len(to)) - 1)
	if err := hollowenc.WriteVInt(bw, maxOrdinal); err != nil {
		return err
	}
	removals, additions := changedOrdinals(from, to)
	for shard := int32(0); shard < current.NumShards; shard++ {
		if err := writeObjectTransitionDeltaShard(w, current.Schema, stats, shard, current.NumShards, maxOrdinal, removals, additions, to); err != nil {
			return err
		}
	}
	return nil
}

func writeObjectTransitionDeltaShard(w io.Writer, objectSchema schema.Schema, stats objectStats, shard, numShards int32, maxOrdinal int32, removals, additions []int32, to []Record) error {
	bw := byteWriter{w: w}
	maxShardOrdinal := int32(-1)
	if maxOrdinal >= shard {
		maxShardOrdinal = (maxOrdinal - shard) / numShards
	}
	if err := hollowenc.WriteVInt(bw, maxShardOrdinal); err != nil {
		return err
	}
	localRemovals := localOrdinalsForShard(removals, shard, numShards)
	localAdditions := localOrdinalsForShard(additions, shard, numShards)
	if err := writeGapBytes(w, localRemovals); err != nil {
		return err
	}
	if err := writeGapBytes(w, localAdditions); err != nil {
		return err
	}
	for _, fieldBits := range stats.bitsPerField {
		if err := hollowenc.WriteVInt(bw, int32(fieldBits)); err != nil {
			return err
		}
	}
	records := make([]Record, 0, len(localAdditions))
	for _, ordinal := range additions {
		if ordinal%numShards == shard {
			records = append(records, to[ordinal])
		}
	}
	fixed := hollowenc.NewFixedLengthArray(stats.bitsPerRec * uint64(len(records)))
	varData := make([]bytes.Buffer, len(objectSchema.Fields))
	for ordinal, record := range records {
		for fieldIdx, field := range objectSchema.Fields {
			offset := uint64(ordinal)*stats.bitsPerRec + stats.bitOffset[fieldIdx]
			value, ok := record[field.Name]
			if !ok || value == nil {
				writeNullField(&fixed, offset, stats, fieldIdx, field, &varData[fieldIdx])
				continue
			}
			if err := writeField(&fixed, offset, stats, fieldIdx, field, value, &varData[fieldIdx]); err != nil {
				return err
			}
		}
	}
	if err := fixed.Write(w); err != nil {
		return err
	}
	for i := range objectSchema.Fields {
		if err := hollowenc.WriteVLong(bw, int64(varData[i].Len())); err != nil {
			return err
		}
		if _, err := w.Write(varData[i].Bytes()); err != nil {
			return err
		}
	}
	return nil
}

func writeObjectTransitionDelta(w io.Writer, from, to *ObjectType) error {
	stats, err := calculateTransitionStats(from, to)
	if err != nil {
		return err
	}
	bw := byteWriter{w: w}
	maxOrdinal := int32(max(len(from.Records), len(to.Records)) - 1)
	if err := hollowenc.WriteVInt(bw, maxOrdinal); err != nil {
		return err
	}
	removals, additions := changedOrdinals(from.Records, to.Records)
	if err := writeGapBytes(w, removals); err != nil {
		return err
	}
	if err := writeGapBytes(w, additions); err != nil {
		return err
	}
	for _, fieldBits := range stats.bitsPerField {
		if err := hollowenc.WriteVInt(bw, int32(fieldBits)); err != nil {
			return err
		}
	}
	fixed := hollowenc.NewFixedLengthArray(stats.bitsPerRec * uint64(len(additions)))
	varData := make([]bytes.Buffer, len(to.Schema.Fields))
	for i, ordinal := range additions {
		record := to.Records[ordinal]
		for fieldIdx, field := range to.Schema.Fields {
			offset := uint64(i)*stats.bitsPerRec + stats.bitOffset[fieldIdx]
			value, ok := record[field.Name]
			if !ok || value == nil {
				writeNullField(&fixed, offset, stats, fieldIdx, field, &varData[fieldIdx])
				continue
			}
			if err := writeField(&fixed, offset, stats, fieldIdx, field, value, &varData[fieldIdx]); err != nil {
				return err
			}
		}
	}
	if err := fixed.Write(w); err != nil {
		return err
	}
	for i := range to.Schema.Fields {
		if err := hollowenc.WriteVLong(bw, int64(varData[i].Len())); err != nil {
			return err
		}
		if _, err := w.Write(varData[i].Bytes()); err != nil {
			return err
		}
	}
	return nil
}

func writeObjectReverseDelta(w io.Writer, previous, current *ObjectType) error {
	if current.NumShards > 1 {
		return writeObjectTransitionDeltaSharded(w, previous, current, current.Records, previous.Records)
	}
	return writeObjectTransitionDelta(w, current, previous)
}

func calculateStats(typ *ObjectType) (objectStats, error) {
	if typ != nil && typ.statsValid && typ.statsRecordSize == len(typ.Records) {
		return typ.statsCache, nil
	}
	stats, err := calculateStatsForRecords(typ.Schema, typ.Records)
	if err != nil {
		return objectStats{}, err
	}
	if typ != nil {
		typ.statsCache = stats
		typ.statsRecordSize = len(typ.Records)
		typ.statsValid = true
	}
	return stats, nil
}

func calculateTransitionStats(from, to *ObjectType) (objectStats, error) {
	records := make([]Record, 0, len(from.Records)+len(to.Records))
	records = append(records, from.Records...)
	records = append(records, to.Records...)
	return calculateStatsForRecords(to.Schema, records)
}

func calculateStatsForRecords(s schema.Schema, records []Record) (objectStats, error) {
	stats := objectStats{
		bitsPerField: make([]int, len(s.Fields)),
		bitOffset:    make([]uint64, len(s.Fields)),
		nullValue:    make([]uint64, len(s.Fields)),
		varSizes:     make([]int, len(s.Fields)),
	}
	for _, record := range records {
		for fieldIdx, field := range s.Fields {
			value := record[field.Name]
			switch field.Type {
			case schema.Boolean:
				stats.bitsPerField[fieldIdx] = max(stats.bitsPerField[fieldIdx], 2)
			case schema.Float:
				stats.bitsPerField[fieldIdx] = max(stats.bitsPerField[fieldIdx], 32)
			case schema.Double:
				stats.bitsPerField[fieldIdx] = max(stats.bitsPerField[fieldIdx], 64)
			case schema.Int:
				stats.bitsPerField[fieldIdx] = max(stats.bitsPerField[fieldIdx], bitsForNullableFixed(value, encodeIntValue))
			case schema.Long:
				stats.bitsPerField[fieldIdx] = max(stats.bitsPerField[fieldIdx], bitsForNullableFixed(value, encodeLongValue))
			case schema.Reference:
				stats.bitsPerField[fieldIdx] = max(stats.bitsPerField[fieldIdx], bitsForNullableFixed(value, encodeRefValue))
			case schema.String:
				if value == nil {
					stats.bitsPerField[fieldIdx] = max(stats.bitsPerField[fieldIdx], 1)
				} else {
					data, ok := value.(string)
					if !ok {
						return objectStats{}, fmt.Errorf("field %s expects string", field.Name)
					}
					stats.varSizes[fieldIdx] += encodedHollowStringLen(data)
				}
			case schema.Bytes:
				if value == nil {
					stats.bitsPerField[fieldIdx] = max(stats.bitsPerField[fieldIdx], 1)
				} else {
					data, ok := value.([]byte)
					if !ok {
						return objectStats{}, fmt.Errorf("field %s expects []byte", field.Name)
					}
					stats.varSizes[fieldIdx] += len(data)
				}
			default:
				return objectStats{}, fmt.Errorf("unsupported field type %s", field.Type)
			}
		}
	}
	for i, field := range s.Fields {
		if field.Type == schema.String || field.Type == schema.Bytes {
			stats.bitsPerField[i] = bitsRequired(uint64(stats.varSizes[i])+1) + 1
		}
		if stats.bitsPerField[i] == 0 {
			stats.bitsPerField[i] = 1
		}
		if stats.bitsPerField[i] == 64 {
			stats.nullValue[i] = ^uint64(0)
		} else {
			stats.nullValue[i] = (uint64(1) << uint(stats.bitsPerField[i])) - 1
		}
		stats.bitOffset[i] = stats.bitsPerRec
		stats.bitsPerRec += uint64(stats.bitsPerField[i])
	}
	return stats, nil
}

func objectRecordsChanged(a, b []Record) bool {
	if len(a) != len(b) {
		return true
	}
	for i := range a {
		if !recordEqual(a[i], b[i]) {
			return true
		}
	}
	return false
}

func changedOrdinals(from, to []Record) (removals []int32, additions []int32) {
	maxLen := max(len(from), len(to))
	for ordinal := 0; ordinal < maxLen; ordinal++ {
		var fromRecord Record
		if ordinal < len(from) {
			fromRecord = from[ordinal]
		}
		var toRecord Record
		if ordinal < len(to) {
			toRecord = to[ordinal]
		}
		if !recordEqual(fromRecord, toRecord) {
			if fromRecord != nil {
				removals = append(removals, int32(ordinal))
			}
			if toRecord != nil {
				additions = append(additions, int32(ordinal))
			}
		}
	}
	return removals, additions
}

func localOrdinalsForShard(ordinals []int32, shard, numShards int32) []int32 {
	out := make([]int32, 0)
	for _, ordinal := range ordinals {
		if ordinal%numShards == shard {
			out = append(out, ordinal/numShards)
		}
	}
	return out
}

func recordEqual(a, b Record) bool {
	if len(a) != len(b) {
		return false
	}
	for key, av := range a {
		bv, ok := b[key]
		if !ok || fmt.Sprint(av) != fmt.Sprint(bv) {
			return false
		}
	}
	return true
}

func refListsEqual(a, b [][]Ref) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if !refsEqual(a[i], b[i]) {
			return false
		}
	}
	return true
}

func changedListOrdinals(from, to [][]Ref) (removals []int32, additions []int32) {
	maxLen := max(len(from), len(to))
	for ordinal := 0; ordinal < maxLen; ordinal++ {
		var fromRecord []Ref
		if ordinal < len(from) {
			fromRecord = from[ordinal]
		}
		var toRecord []Ref
		if ordinal < len(to) {
			toRecord = to[ordinal]
		}
		if !refsEqual(fromRecord, toRecord) {
			if fromRecord != nil {
				removals = append(removals, int32(ordinal))
			}
			if toRecord != nil {
				additions = append(additions, int32(ordinal))
			}
		}
	}
	return removals, additions
}

func refsEqual(a, b []Ref) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i] != b[i] {
			return false
		}
	}
	return true
}

func mapRecordsEqual(a, b [][]MapEntry) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if !mapEntriesEqual(a[i], b[i]) {
			return false
		}
	}
	return true
}

func changedMapOrdinals(from, to [][]MapEntry) (removals []int32, additions []int32) {
	maxLen := max(len(from), len(to))
	for ordinal := 0; ordinal < maxLen; ordinal++ {
		var fromRecord []MapEntry
		if ordinal < len(from) {
			fromRecord = from[ordinal]
		}
		var toRecord []MapEntry
		if ordinal < len(to) {
			toRecord = to[ordinal]
		}
		if !mapEntriesEqual(fromRecord, toRecord) {
			if fromRecord != nil {
				removals = append(removals, int32(ordinal))
			}
			if toRecord != nil {
				additions = append(additions, int32(ordinal))
			}
		}
	}
	return removals, additions
}

func mapEntriesEqual(a, b []MapEntry) bool {
	if len(a) != len(b) {
		return false
	}
	aa := append([]MapEntry(nil), a...)
	bb := append([]MapEntry(nil), b...)
	sort.Slice(aa, func(i, j int) bool {
		if aa[i].Key == aa[j].Key {
			return aa[i].Value < aa[j].Value
		}
		return aa[i].Key < aa[j].Key
	})
	sort.Slice(bb, func(i, j int) bool {
		if bb[i].Key == bb[j].Key {
			return bb[i].Value < bb[j].Value
		}
		return bb[i].Key < bb[j].Key
	})
	for i := range aa {
		if aa[i] != bb[i] {
			return false
		}
	}
	return true
}

func writeField(fixed *hollowenc.FixedLengthArray, offset uint64, stats objectStats, fieldIdx int, field schema.Field, value any, varData *bytes.Buffer) error {
	switch field.Type {
	case schema.Boolean:
		v, ok := value.(bool)
		if !ok {
			return fmt.Errorf("field %s expects bool", field.Name)
		}
		if v {
			fixed.Set(offset, 2, 1)
		} else {
			fixed.Set(offset, 2, 0)
		}
	case schema.Float:
		v, ok := value.(float32)
		if !ok {
			return fmt.Errorf("field %s expects float32", field.Name)
		}
		fixed.Set(offset, 32, uint64(math.Float32bits(v)))
	case schema.Double:
		v, ok := value.(float64)
		if !ok {
			return fmt.Errorf("field %s expects float64", field.Name)
		}
		fixed.Set(offset, 64, math.Float64bits(v))
	case schema.Int:
		v, err := encodeIntValue(value)
		if err != nil {
			return fmt.Errorf("field %s: %w", field.Name, err)
		}
		fixed.Set(offset, uint64(stats.bitsPerField[fieldIdx]), v)
	case schema.Long:
		v, err := encodeLongValue(value)
		if err != nil {
			return fmt.Errorf("field %s: %w", field.Name, err)
		}
		fixed.Set(offset, uint64(stats.bitsPerField[fieldIdx]), v)
	case schema.Reference:
		v, err := encodeRefValue(value)
		if err != nil {
			return fmt.Errorf("field %s: %w", field.Name, err)
		}
		fixed.Set(offset, uint64(stats.bitsPerField[fieldIdx]), v)
	case schema.String:
		data, ok := value.(string)
		if !ok {
			return fmt.Errorf("field %s expects string", field.Name)
		}
		writeHollowString(varData, data)
		fixed.Set(offset, uint64(stats.bitsPerField[fieldIdx]), uint64(varData.Len()))
	case schema.Bytes:
		data, ok := value.([]byte)
		if !ok {
			return fmt.Errorf("field %s expects []byte", field.Name)
		}
		_, _ = varData.Write(data)
		fixed.Set(offset, uint64(stats.bitsPerField[fieldIdx]), uint64(varData.Len()))
	default:
		return fmt.Errorf("unsupported field type %s", field.Type)
	}
	return nil
}

func writeNullField(fixed *hollowenc.FixedLengthArray, offset uint64, stats objectStats, fieldIdx int, field schema.Field, varData *bytes.Buffer) {
	if field.Type == schema.String || field.Type == schema.Bytes {
		nullBit := uint64(1) << uint(stats.bitsPerField[fieldIdx]-1)
		fixed.Set(offset, uint64(stats.bitsPerField[fieldIdx]), uint64(varData.Len())|nullBit)
		return
	}
	fixed.Set(offset, uint64(stats.bitsPerField[fieldIdx]), stats.nullValue[fieldIdx])
}

func writeHeader(w io.Writer, header blob.Header) error {
	if err := binary.Write(w, binary.BigEndian, blob.HeaderVersion); err != nil {
		return err
	}
	if err := binary.Write(w, binary.BigEndian, header.OriginRandomizedTag); err != nil {
		return err
	}
	if err := binary.Write(w, binary.BigEndian, header.DestRandomizedTag); err != nil {
		return err
	}
	var schemaBuf bytes.Buffer
	if err := hollowenc.WriteVInt(&schemaBuf, int32(len(header.Schemas))); err != nil {
		return err
	}
	for _, s := range header.Schemas {
		if err := schema.WriteBinary(&schemaBuf, s); err != nil {
			return err
		}
	}
	bw := byteWriter{w: w}
	if err := hollowenc.WriteVInt(bw, int32(schemaBuf.Len()+1)); err != nil {
		return err
	}
	if _, err := w.Write(schemaBuf.Bytes()); err != nil {
		return err
	}
	if err := hollowenc.WriteVInt(bw, 0); err != nil {
		return err
	}
	tags := make([]string, 0, len(header.HeaderTags))
	for k := range header.HeaderTags {
		tags = append(tags, k)
	}
	sort.Strings(tags)
	var short [2]byte
	binary.BigEndian.PutUint16(short[:], uint16(len(tags)))
	if _, err := w.Write(short[:]); err != nil {
		return err
	}
	for _, k := range tags {
		if err := javadata.WriteUTF(w, k); err != nil {
			return err
		}
		if err := javadata.WriteUTF(w, header.HeaderTags[k]); err != nil {
			return err
		}
	}
	return nil
}

func writeNumShards(w io.Writer, numShards int32) error {
	bw := byteWriter{w: w}
	if err := hollowenc.WriteVInt(bw, int32(1+hollowenc.SizeOfVInt(numShards))); err != nil {
		return err
	}
	if err := hollowenc.WriteVInt(bw, 0); err != nil {
		return err
	}
	return hollowenc.WriteVInt(bw, numShards)
}

func writePopulatedOrdinals(w io.Writer, count int) error {
	numLongs := (count + 63) / 64
	var buf [8]byte
	binary.BigEndian.PutUint32(buf[:4], uint32(numLongs))
	if _, err := w.Write(buf[:4]); err != nil {
		return err
	}
	for i := 0; i < numLongs; i++ {
		word := uint64(0)
		for bit := 0; bit < 64; bit++ {
			ordinal := i*64 + bit
			if ordinal >= count {
				break
			}
			word |= uint64(1) << uint(bit)
		}
		binary.BigEndian.PutUint64(buf[:], word)
		if _, err := w.Write(buf[:]); err != nil {
			return err
		}
	}
	return nil
}

func writePopulatedWords(w io.Writer, words []uint64) error {
	var buf [8]byte
	binary.BigEndian.PutUint32(buf[:4], uint32(len(words)))
	if _, err := w.Write(buf[:4]); err != nil {
		return err
	}
	for _, word := range words {
		binary.BigEndian.PutUint64(buf[:], word)
		if _, err := w.Write(buf[:]); err != nil {
			return err
		}
	}
	return nil
}

func maxPopulatedOrdinal(words []uint64) int32 {
	for wordIdx := len(words) - 1; wordIdx >= 0; wordIdx-- {
		word := words[wordIdx]
		if word == 0 {
			continue
		}
		return int32(wordIdx*64 + bits.Len64(word) - 1)
	}
	return -1
}

func maxListElement(records [][]Ref) (uint64, int) {
	var maxValue uint64
	total := 0
	for _, record := range records {
		total += len(record)
		for _, value := range record {
			maxValue = max(maxValue, uint64(value))
		}
	}
	return maxValue, total
}

func setStats(records [][]Ref) (maxElement uint64, totalBuckets int, maxSize int) {
	for _, record := range records {
		maxSize = max(maxSize, len(record))
		buckets, _ := hollowenc.HashTableSize(len(record))
		totalBuckets += buckets
		for _, value := range record {
			maxElement = max(maxElement, uint64(value))
		}
	}
	return maxElement, totalBuckets, maxSize
}

func mapStats(records [][]MapEntry) (maxKey uint64, maxValue uint64, totalBuckets int, maxSize int) {
	for _, record := range records {
		maxSize = max(maxSize, len(record))
		buckets, _ := hollowenc.HashTableSize(len(record))
		totalBuckets += buckets
		for _, entry := range record {
			maxKey = max(maxKey, uint64(entry.Key))
			maxValue = max(maxValue, uint64(entry.Value))
		}
	}
	return maxKey, maxValue, totalBuckets, maxSize
}

func writeGapBytes(w io.Writer, ordinals []int32) error {
	data, err := hollowenc.EncodeGaps(ordinals)
	if err != nil {
		return err
	}
	bw := byteWriter{w: w}
	if err := hollowenc.WriteVLong(bw, int64(len(data))); err != nil {
		return err
	}
	_, err = w.Write(data)
	return err
}

func bitsForNullableFixed(value any, encoder func(any) (uint64, error)) int {
	if value == nil {
		return 1
	}
	encoded, err := encoder(value)
	if err != nil {
		return 1
	}
	return bitsRequired(encoded + 1)
}

func bitsRequired(value uint64) int {
	if value == 0 {
		return 1
	}
	return 64 - bits.LeadingZeros64(value)
}

func encodeIntValue(value any) (uint64, error) {
	switch v := value.(type) {
	case int:
		return uint64(zigZagInt(int32(v))), nil
	case int32:
		return uint64(zigZagInt(v)), nil
	case int64:
		return uint64(zigZagInt(int32(v))), nil
	default:
		return 0, fmt.Errorf("expects int")
	}
}

func encodeLongValue(value any) (uint64, error) {
	switch v := value.(type) {
	case int:
		return zigZagLong(int64(v)), nil
	case int32:
		return zigZagLong(int64(v)), nil
	case int64:
		return zigZagLong(v), nil
	default:
		return 0, fmt.Errorf("expects int64")
	}
}

func encodeRefValue(value any) (uint64, error) {
	switch v := value.(type) {
	case Ref:
		return uint64(v), nil
	case int:
		return uint64(v), nil
	case int32:
		return uint64(v), nil
	default:
		return 0, fmt.Errorf("expects reference ordinal")
	}
}

func zigZagInt(v int32) uint32 {
	return uint32(v<<1) ^ uint32(v>>31)
}

func zigZagLong(v int64) uint64 {
	return uint64(v<<1) ^ uint64(v>>63)
}

func isASCIIString(s string) bool {
	for i := 0; i < len(s); i++ {
		if s[i]&0x80 != 0 {
			return false
		}
	}
	return true
}

func encodeHollowString(s string) []byte {
	if isASCIIString(s) {
		out := make([]byte, len(s))
		copy(out, s)
		return out
	}
	buf := make([]byte, 0, encodedHollowStringLen(s))
	for _, r := range s {
		if r <= 0x7f {
			buf = append(buf, byte(r))
			continue
		}
		if r <= 0xffff {
			buf = appendVInt(buf, int32(r))
			continue
		}
		hi, lo := utf16.EncodeRune(r)
		buf = appendVInt(buf, int32(hi))
		buf = appendVInt(buf, int32(lo))
	}
	return buf
}

func encodedHollowStringLen(s string) int {
	if isASCIIString(s) {
		return len(s)
	}
	n := 0
	for _, r := range s {
		if r <= 0x7f {
			n++
			continue
		}
		if r <= 0xffff {
			n += hollowenc.SizeOfVInt(int32(r))
			continue
		}
		hi, lo := utf16.EncodeRune(r)
		n += hollowenc.SizeOfVInt(int32(hi))
		n += hollowenc.SizeOfVInt(int32(lo))
	}
	return n
}

func writeHollowString(buf *bytes.Buffer, s string) {
	if isASCIIString(s) {
		_, _ = buf.WriteString(s)
		return
	}
	buf.Grow(encodedHollowStringLen(s))
	for _, r := range s {
		if r <= 0x7f {
			_ = buf.WriteByte(byte(r))
			continue
		}
		if r <= 0xffff {
			writeVIntToBuffer(buf, int32(r))
			continue
		}
		hi, lo := utf16.EncodeRune(r)
		writeVIntToBuffer(buf, int32(hi))
		writeVIntToBuffer(buf, int32(lo))
	}
}

func appendVInt(dst []byte, value int32) []byte {
	u := uint32(value)
	if value > 0x0fffffff || value < 0 {
		dst = append(dst, 0x80|byte(u>>28))
	}
	if value > 0x1fffff || value < 0 {
		dst = append(dst, 0x80|byte((u>>21)&0x7f))
	}
	if value > 0x3fff || value < 0 {
		dst = append(dst, 0x80|byte((u>>14)&0x7f))
	}
	if value > 0x7f || value < 0 {
		dst = append(dst, 0x80|byte((u>>7)&0x7f))
	}
	dst = append(dst, byte(u&0x7f))
	return dst
}

func writeVIntToBuffer(buf *bytes.Buffer, value int32) {
	u := uint32(value)
	if value > 0x0fffffff || value < 0 {
		_ = buf.WriteByte(0x80 | byte(u>>28))
	}
	if value > 0x1fffff || value < 0 {
		_ = buf.WriteByte(0x80 | byte((u>>21)&0x7f))
	}
	if value > 0x3fff || value < 0 {
		_ = buf.WriteByte(0x80 | byte((u>>14)&0x7f))
	}
	if value > 0x7f || value < 0 {
		_ = buf.WriteByte(0x80 | byte((u>>7)&0x7f))
	}
	_ = buf.WriteByte(byte(u & 0x7f))
}

type byteWriter struct {
	w io.Writer
}

func (w byteWriter) WriteByte(b byte) error {
	_, err := w.w.Write([]byte{b})
	return err
}
