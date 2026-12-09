package read

import (
	"bufio"
	"fmt"
	"io"
	"math"
	"unicode/utf16"

	"github.com/shadow-technologies/hollow-native/go/blob"
	hollowenc "github.com/shadow-technologies/hollow-native/go/internal/encoding"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

type Engine struct {
	Header blob.Header
	Types  []TypeState
}

type Filter struct {
	IncludeTypes  map[string]bool
	IncludeFields map[string]map[string]bool
	rules         []typeFilterRule
	resolved      *resolvedTypeFilter
}

func IncludeTypes(types ...string) Filter {
	include := make(map[string]bool, len(types))
	for _, typ := range types {
		include[typ] = true
	}
	return Filter{IncludeTypes: include}
}

func (f Filter) IncludesType(name string) bool {
	if f.resolved != nil {
		return f.resolved.includesType(name)
	}
	if len(f.rules) != 0 {
		action, ok := f.lastAction(name, "")
		return ok && action.included()
	}
	return len(f.IncludeTypes) == 0 || f.IncludeTypes[name]
}

func (f Filter) IncludesField(typeName, fieldName string) bool {
	if f.resolved != nil {
		return f.resolved.includesField(typeName, fieldName)
	}
	if len(f.rules) != 0 {
		typeAction, typeMatched := f.lastAction(typeName, "")
		fieldAction, fieldMatched := f.lastAction(typeName, fieldName)
		includedType := typeMatched && typeAction.included()
		includedField := fieldMatched && fieldAction.included()
		return includedType || includedField
	}
	fields := f.IncludeFields[typeName]
	return len(fields) == 0 || fields[fieldName]
}

func IncludeFields(typeName string, fields ...string) Filter {
	include := make(map[string]bool, len(fields))
	for _, field := range fields {
		include[field] = true
	}
	return Filter{IncludeTypes: map[string]bool{typeName: true}, IncludeFields: map[string]map[string]bool{typeName: include}}
}

func (f Filter) resolveWithSchemas(schemas []schema.Schema) Filter {
	if len(f.rules) == 0 || len(schemas) == 0 {
		return f
	}
	resolved := resolveTypeFilter(f.rules, schemas)
	f.resolved = &resolved
	return f
}

func (f Filter) lastAction(typeName, fieldName string) (typeFilterAction, bool) {
	var (
		last    typeFilterAction
		matched bool
	)
	for _, rule := range f.rules {
		action := rule.apply(typeName, fieldName)
		if action == typeFilterActionNext {
			continue
		}
		last = action
		matched = true
	}
	return last, matched
}

type TypeState struct {
	Schema    schema.Schema
	NumShards int32
	Object    *ObjectState
	List      *ListState
	Set       *SetState
	Map       *MapState
}

type ObjectState struct {
	Schema     schema.Schema
	Shards     []ObjectShard
	ShardMask  int
	ShardShift uint
	MaxOrdinal int32
	Populated  []uint64

	compactMaxOrdinal int32
	physicalFieldIdx  []int
	deltaRecords      map[int32]map[string]any

	intFieldMatchesCache map[intFieldCacheKey]intFieldMatchesCacheEntry
	intFieldUniqueCache  map[intFieldCacheKey]map[int64]int32
	intFieldDenseCache   map[intFieldCacheKey]intFieldDenseCacheEntry
}

type ObjectShard struct {
	MaxOrdinal       int32
	BitsPerField     []int
	BitOffsetByField []uint64
	NullValueByField []uint64
	BitsPerRecord    uint64
	Fixed            hollowenc.FixedLengthArray
	VarData          [][]byte
}

// IntFieldMode identifies the scalar kind for integer-like object fields.
type IntFieldMode uint8

const (
	// IntFieldModeInt selects schema.Int fields.
	IntFieldModeInt IntFieldMode = iota + 1
	// IntFieldModeLong selects schema.Long fields.
	IntFieldModeLong
	// IntFieldModeRef selects schema.Reference fields.
	IntFieldModeRef
)

type intFieldCacheKey struct {
	fieldIdx int
	mode     IntFieldMode
}

type intFieldMatchesCacheEntry struct {
	keyToBucket map[int64]int32
	matches     [][]int32
}

type intFieldDenseCacheEntry struct {
	base  int64
	dense []int32
	ok    bool
}

type ListState struct {
	Schema     schema.Schema
	Shards     []ListShard
	ShardMask  int
	ShardShift uint
	MaxOrdinal int32
	Populated  []uint64

	compactMaxOrdinal int32
	deltaRecords      map[int32][]int32
}

type ListShard struct {
	MaxOrdinal            int32
	BitsPerListPointer    int
	BitsPerElement        int
	TotalNumberOfElements int64
	ListPointerData       hollowenc.FixedLengthArray
	ElementData           hollowenc.FixedLengthArray
}

type SetState struct {
	Schema     schema.Schema
	Shards     []SetShard
	ShardMask  int
	ShardShift uint
	MaxOrdinal int32
	Populated  []uint64

	compactMaxOrdinal int32
	deltaRecords      map[int32][]int32
}

type SetShard struct {
	MaxOrdinal                   int32
	BitsPerSetPointer            int
	BitsPerSetSizeValue          int
	BitsPerFixedLengthSetPortion int
	BitsPerElement               int
	EmptyBucketValue             uint64
	TotalNumberOfBuckets         int64
	SetPointerAndSizeData        hollowenc.FixedLengthArray
	ElementData                  hollowenc.FixedLengthArray
}

type MapState struct {
	Schema     schema.Schema
	Shards     []MapShard
	ShardMask  int
	ShardShift uint
	MaxOrdinal int32
	Populated  []uint64

	compactMaxOrdinal int32
	deltaRecords      map[int32][]MapEntry
}

type MapShard struct {
	MaxOrdinal                   int32
	BitsPerMapPointer            int
	BitsPerMapSizeValue          int
	BitsPerFixedLengthMapPortion int
	BitsPerKeyElement            int
	BitsPerValueElement          int
	BitsPerMapEntry              int
	EmptyBucketKeyValue          uint64
	TotalNumberOfBuckets         int64
	MapPointerAndSizeData        hollowenc.FixedLengthArray
	EntryData                    hollowenc.FixedLengthArray
}

type MapEntry struct {
	KeyOrdinal   int32
	ValueOrdinal int32
}

func ReadSnapshot(r io.Reader) (Engine, error) {
	return readSnapshotWithFilter(r, Filter{})
}

// ReadSnapshotWithoutRecords is retained for API compatibility.
// Snapshot reads no longer materialize per-record maps.
func ReadSnapshotWithoutRecords(r io.Reader) (Engine, error) {
	return readSnapshotWithFilter(r, Filter{})
}

func ReadSnapshotWithFilter(r io.Reader, filter Filter) (Engine, error) {
	return readSnapshotWithFilter(r, filter)
}

func ReadSnapshotWithFilterWithoutRecords(r io.Reader, filter Filter) (Engine, error) {
	return readSnapshotWithFilter(r, filter)
}

func readSnapshotWithFilter(r io.Reader, filter Filter) (Engine, error) {
	br := ensureByteReader(r)
	blobReader := blob.NewReader(br)
	header, err := blobReader.ReadHeader()
	if err != nil {
		return Engine{}, err
	}
	filter = filter.resolveWithSchemas(header.Schemas)
	numStates, err := blobReader.ReadNumStates()
	if err != nil {
		return Engine{}, err
	}
	if numStates < 0 {
		return Engine{}, fmt.Errorf("negative type state count %d", numStates)
	}

	engine := Engine{Header: header, Types: make([]TypeState, 0, numStates)}
	for i := int32(0); i < numStates; i++ {
		s, err := schema.ReadBinary(br)
		if err != nil {
			return Engine{}, err
		}
		numShards, err := readNumShards(br)
		if err != nil {
			return Engine{}, err
		}
		if !filter.IncludesType(s.Name) {
			if err := discardSnapshotPayload(br, s, numShards); err != nil {
				return Engine{}, fmt.Errorf("discard %s snapshot payload: %w", s.Name, err)
			}
			continue
		}
		state := TypeState{Schema: s, NumShards: numShards}
		if s.Kind == schema.ObjectKind {
			object, err := readObjectSnapshot(br, s, numShards)
			if err != nil {
				return Engine{}, fmt.Errorf("read %s snapshot payload: %w", s.Name, err)
			}
			object = filterObjectState(object, filter)
			state.Object = &object
		} else if s.Kind == schema.ListKind {
			list, err := readListSnapshot(br, s, numShards)
			if err != nil {
				return Engine{}, fmt.Errorf("read %s snapshot payload: %w", s.Name, err)
			}
			state.List = &list
		} else if s.Kind == schema.SetKind {
			set, err := readSetSnapshot(br, s, numShards)
			if err != nil {
				return Engine{}, fmt.Errorf("read %s snapshot payload: %w", s.Name, err)
			}
			state.Set = &set
		} else if s.Kind == schema.MapKind {
			hollowMap, err := readMapSnapshot(br, s, numShards)
			if err != nil {
				return Engine{}, fmt.Errorf("read %s snapshot payload: %w", s.Name, err)
			}
			state.Map = &hollowMap
		} else if err := discardSnapshotPayload(br, s, numShards); err != nil {
			return Engine{}, fmt.Errorf("discard %s snapshot payload: %w", s.Name, err)
		}
		engine.Types = append(engine.Types, state)
	}
	return engine, nil
}

func (e Engine) Type(name string) (TypeState, bool) {
	for _, typ := range e.Types {
		if typ.Schema.Name == name {
			return typ, true
		}
	}
	return TypeState{}, false
}

func (s ObjectState) FieldIndex(name string) int {
	for i, f := range s.Schema.Fields {
		if f.Name == name {
			return i
		}
	}
	return -1
}

func (s ObjectState) IsPopulated(ordinal int32) bool {
	return isPopulated(s.Populated, ordinal)
}

func (s ListState) IsPopulated(ordinal int32) bool {
	return isPopulated(s.Populated, ordinal)
}

func (s SetState) IsPopulated(ordinal int32) bool {
	return isPopulated(s.Populated, ordinal)
}

func (s MapState) IsPopulated(ordinal int32) bool {
	return isPopulated(s.Populated, ordinal)
}

func (s ObjectState) physicalFieldIndex(fieldIdx int) int {
	if fieldIdx < 0 || fieldIdx >= len(s.Schema.Fields) {
		return -1
	}
	if len(s.physicalFieldIdx) == 0 {
		return fieldIdx
	}
	if fieldIdx >= len(s.physicalFieldIdx) {
		return -1
	}
	return s.physicalFieldIdx[fieldIdx]
}

func (s ObjectState) ReadOrdinal(ordinal int32, field string) (int32, bool) {
	if value, ok := s.overlayValue(ordinal, field); ok {
		return anyToInt32(value)
	}
	fieldIdx := s.FieldIndex(field)
	if fieldIdx < 0 {
		return -1, false
	}
	return s.ReadOrdinalByIndex(ordinal, fieldIdx)
}

func (s ObjectState) ReadOrdinalByIndex(ordinal int32, fieldIdx int) (int32, bool) {
	if value, ok := s.overlayValueByIndex(ordinal, fieldIdx); ok {
		return anyToInt32(value)
	}
	value, _, ok := s.readFixedByIndex(ordinal, fieldIdx)
	if !ok {
		return -1, false
	}
	return int32(value), true
}

func (s ObjectState) ReadInt(ordinal int32, field string) (int32, bool) {
	if value, ok := s.overlayValue(ordinal, field); ok {
		return anyToInt32(value)
	}
	fieldIdx := s.FieldIndex(field)
	if fieldIdx < 0 {
		return 0, false
	}
	return s.ReadIntByIndex(ordinal, fieldIdx)
}

func (s ObjectState) ReadIntByIndex(ordinal int32, fieldIdx int) (int32, bool) {
	if value, ok := s.overlayValueByIndex(ordinal, fieldIdx); ok {
		return anyToInt32(value)
	}
	value, _, ok := s.readFixedByIndex(ordinal, fieldIdx)
	if !ok {
		return 0, false
	}
	return decodeZigZagInt(uint32(value)), true
}

func (s ObjectState) ReadLong(ordinal int32, field string) (int64, bool) {
	if value, ok := s.overlayValue(ordinal, field); ok {
		return anyToInt64(value)
	}
	fieldIdx := s.FieldIndex(field)
	if fieldIdx < 0 {
		return 0, false
	}
	return s.ReadLongByIndex(ordinal, fieldIdx)
}

func (s ObjectState) ReadLongByIndex(ordinal int32, fieldIdx int) (int64, bool) {
	if value, ok := s.overlayValueByIndex(ordinal, fieldIdx); ok {
		return anyToInt64(value)
	}
	value, _, ok := s.readFixedByIndex(ordinal, fieldIdx)
	if !ok {
		return 0, false
	}
	return decodeZigZagLong(value), true
}

func (s ObjectState) ReadBool(ordinal int32, field string) (bool, bool) {
	if value, ok := s.overlayValue(ordinal, field); ok {
		return anyToBool(value)
	}
	fieldIdx := s.FieldIndex(field)
	if fieldIdx < 0 {
		return false, false
	}
	return s.ReadBoolByIndex(ordinal, fieldIdx)
}

func (s ObjectState) ReadBoolByIndex(ordinal int32, fieldIdx int) (bool, bool) {
	if value, ok := s.overlayValueByIndex(ordinal, fieldIdx); ok {
		return anyToBool(value)
	}
	value, _, ok := s.readFixedByIndex(ordinal, fieldIdx)
	if !ok {
		return false, false
	}
	return value == 1, true
}

func (s ObjectState) ReadFloat(ordinal int32, field string) (float32, bool) {
	if value, ok := s.overlayValue(ordinal, field); ok {
		return anyToFloat32(value)
	}
	fieldIdx := s.FieldIndex(field)
	if fieldIdx < 0 {
		return 0, false
	}
	return s.ReadFloatByIndex(ordinal, fieldIdx)
}

func (s ObjectState) ReadFloatByIndex(ordinal int32, fieldIdx int) (float32, bool) {
	if value, ok := s.overlayValueByIndex(ordinal, fieldIdx); ok {
		return anyToFloat32(value)
	}
	value, _, ok := s.readFixedByIndex(ordinal, fieldIdx)
	if !ok {
		return 0, false
	}
	return math.Float32frombits(uint32(value)), true
}

func (s ObjectState) ReadDouble(ordinal int32, field string) (float64, bool) {
	if value, ok := s.overlayValue(ordinal, field); ok {
		return anyToFloat64(value)
	}
	fieldIdx := s.FieldIndex(field)
	if fieldIdx < 0 {
		return 0, false
	}
	return s.ReadDoubleByIndex(ordinal, fieldIdx)
}

func (s ObjectState) ReadDoubleByIndex(ordinal int32, fieldIdx int) (float64, bool) {
	if value, ok := s.overlayValueByIndex(ordinal, fieldIdx); ok {
		return anyToFloat64(value)
	}
	value, _, ok := s.readFixedByIndex(ordinal, fieldIdx)
	if !ok {
		return 0, false
	}
	return math.Float64frombits(value), true
}

func (s ObjectState) ReadString(ordinal int32, field string) (string, bool) {
	if value, ok := s.overlayValue(ordinal, field); ok {
		return anyToString(value)
	}
	fieldIdx := s.FieldIndex(field)
	if fieldIdx < 0 {
		return "", false
	}
	return s.ReadStringByIndex(ordinal, fieldIdx)
}

func (s ObjectState) ReadStringByIndex(ordinal int32, fieldIdx int) (string, bool) {
	if value, ok := s.overlayValueByIndex(ordinal, fieldIdx); ok {
		return anyToString(value)
	}
	if fieldIdx < 0 || fieldIdx >= len(s.Schema.Fields) {
		return "", false
	}
	data, ok := s.readVar(ordinal, fieldIdx)
	if !ok {
		return "", false
	}
	return decodeHollowString(data)
}

func (s ObjectState) ReadBytes(ordinal int32, field string) ([]byte, bool) {
	if value, ok := s.overlayValue(ordinal, field); ok {
		bytes, ok := anyToBytes(value)
		if !ok {
			return nil, false
		}
		return append([]byte(nil), bytes...), true
	}
	fieldIdx := s.FieldIndex(field)
	if fieldIdx < 0 {
		return nil, false
	}
	return s.ReadBytesByIndex(ordinal, fieldIdx)
}

func (s ObjectState) ReadBytesByIndex(ordinal int32, fieldIdx int) ([]byte, bool) {
	if value, ok := s.overlayValueByIndex(ordinal, fieldIdx); ok {
		out, ok := anyToBytes(value)
		if !ok {
			return nil, false
		}
		cloned := append([]byte(nil), out...)
		return cloned, true
	}
	if fieldIdx < 0 || fieldIdx >= len(s.Schema.Fields) {
		return nil, false
	}
	data, ok := s.readVar(ordinal, fieldIdx)
	if !ok {
		return nil, false
	}
	out := make([]byte, len(data))
	copy(out, data)
	return out, true
}

func (s ObjectState) overlayValue(ordinal int32, field string) (any, bool) {
	if ordinal < 0 || s.deltaRecords == nil {
		return nil, false
	}
	record, ok := s.deltaRecords[ordinal]
	if !ok || record == nil {
		return nil, false
	}
	value, ok := record[field]
	return value, ok && value != nil
}

func (s ObjectState) overlayValueByIndex(ordinal int32, fieldIdx int) (any, bool) {
	if fieldIdx < 0 || fieldIdx >= len(s.Schema.Fields) {
		return nil, false
	}
	return s.overlayValue(ordinal, s.Schema.Fields[fieldIdx].Name)
}

func (s ObjectState) shard(ordinal int32) (*ObjectShard, int32) {
	if len(s.Shards) == 1 {
		return &s.Shards[0], ordinal
	}
	return &s.Shards[int(ordinal)&s.ShardMask], int32(uint32(ordinal) >> s.ShardShift)
}

func (s ObjectState) readFixedByIndex(ordinal int32, fieldIdx int) (uint64, *ObjectShard, bool) {
	if ordinal < 0 || len(s.Shards) == 0 || !isPopulated(s.Populated, ordinal) {
		return 0, nil, false
	}
	physicalIdx := s.physicalFieldIndex(fieldIdx)
	if physicalIdx < 0 {
		return 0, nil, false
	}
	if ordinal > s.compactMaxOrdinal {
		return 0, nil, false
	}
	shard, shardOrdinal := s.shard(ordinal)
	if shardOrdinal < 0 || shardOrdinal > shard.MaxOrdinal {
		return 0, nil, false
	}
	value := shard.readFixed(shardOrdinal, physicalIdx)
	if value == shard.NullValueByField[physicalIdx] {
		return 0, shard, false
	}
	return value, shard, true
}

// IntFieldMatches returns a cached key-to-ordinal-bucket index for one scalar
// int/long/reference field.
//
// The returned map stores key -> bucket index and the second return value stores
// bucket index -> matching ordinals. Callers should treat returned values as
// read-only.
func (s *ObjectState) IntFieldMatches(fieldIdx int, mode IntFieldMode) (map[int64]int32, [][]int32) {
	if s == nil || fieldIdx < 0 || fieldIdx >= len(s.Schema.Fields) {
		return nil, nil
	}
	key := intFieldCacheKey{fieldIdx: fieldIdx, mode: mode}
	if cached, ok := s.intFieldMatchesCache[key]; ok {
		return cached.keyToBucket, cached.matches
	}
	keyToBucket := make(map[int64]int32, 16)
	bucketCounts := make([]int, 0, 16)
	ordinals := make([]int32, 0, int(s.MaxOrdinal)+1)
	buckets := make([]int32, 0, int(s.MaxOrdinal)+1)
	for ordinal := int32(0); ordinal <= s.MaxOrdinal; ordinal++ {
		if !isPopulated(s.Populated, ordinal) {
			continue
		}
		keyValue, ok := s.intFieldKey(ordinal, fieldIdx, mode)
		if !ok {
			continue
		}
		bucket, exists := keyToBucket[keyValue]
		if !exists {
			bucket = int32(len(bucketCounts))
			keyToBucket[keyValue] = bucket
			bucketCounts = append(bucketCounts, 1)
		} else {
			bucketCounts[int(bucket)]++
		}
		ordinals = append(ordinals, ordinal)
		buckets = append(buckets, bucket)
	}
	matches := make([][]int32, len(bucketCounts))
	for idx, count := range bucketCounts {
		matches[idx] = make([]int32, 0, count)
	}
	for idx, bucket := range buckets {
		matches[int(bucket)] = append(matches[int(bucket)], ordinals[idx])
	}
	s.cacheIntFieldMatches(key, keyToBucket, matches)
	return keyToBucket, matches
}

// IntFieldUniqueMap returns a cached key -> ordinal map for one scalar
// int/long/reference field. If duplicate keys exist, the latest ordinal wins.
func (s *ObjectState) IntFieldUniqueMap(fieldIdx int, mode IntFieldMode) map[int64]int32 {
	if s == nil || fieldIdx < 0 || fieldIdx >= len(s.Schema.Fields) {
		return nil
	}
	key := intFieldCacheKey{fieldIdx: fieldIdx, mode: mode}
	if cached, ok := s.intFieldUniqueCache[key]; ok {
		return cached
	}
	keyToBucket, matches := s.IntFieldMatches(fieldIdx, mode)
	if len(keyToBucket) == 0 || len(matches) == 0 {
		return nil
	}
	unique := make(map[int64]int32, len(keyToBucket))
	for keyValue, bucket := range keyToBucket {
		ordinals := matches[int(bucket)]
		if len(ordinals) == 0 {
			continue
		}
		unique[keyValue] = ordinals[len(ordinals)-1]
	}
	if s.intFieldUniqueCache == nil {
		s.intFieldUniqueCache = make(map[intFieldCacheKey]map[int64]int32)
	}
	if len(s.intFieldUniqueCache) >= 8 {
		s.intFieldUniqueCache = make(map[intFieldCacheKey]map[int64]int32)
	}
	s.intFieldUniqueCache[key] = unique
	return unique
}

// IntFieldDenseUnique returns a cached dense key range index for one scalar
// int/long/reference field when the key range is compact enough.
//
// When the range is too sparse, ok is false and no dense index is returned.
func (s *ObjectState) IntFieldDenseUnique(fieldIdx int, mode IntFieldMode) (int64, []int32, bool) {
	const denseIntThresholdFactor = 16
	if s == nil || fieldIdx < 0 || fieldIdx >= len(s.Schema.Fields) {
		return 0, nil, false
	}
	key := intFieldCacheKey{fieldIdx: fieldIdx, mode: mode}
	if cached, ok := s.intFieldDenseCache[key]; ok {
		return cached.base, cached.dense, cached.ok
	}
	unique := s.IntFieldUniqueMap(fieldIdx, mode)
	if len(unique) == 0 {
		return 0, nil, false
	}
	hasValue := false
	var minValue, maxValue int64
	for keyValue := range unique {
		if !hasValue {
			minValue = keyValue
			maxValue = keyValue
			hasValue = true
			continue
		}
		if keyValue < minValue {
			minValue = keyValue
		}
		if keyValue > maxValue {
			maxValue = keyValue
		}
	}
	rangeSize := maxValue - minValue + 1
	maxDenseRange := int64(len(unique) * denseIntThresholdFactor)
	if rangeSize <= 0 || rangeSize > maxDenseRange {
		s.cacheDenseIntField(key, 0, nil, false)
		return 0, nil, false
	}
	dense := make([]int32, int(rangeSize))
	for idx := range dense {
		dense[idx] = -1
	}
	for keyValue, ordinal := range unique {
		dense[int(keyValue-minValue)] = ordinal
	}
	s.cacheDenseIntField(key, minValue, dense, true)
	return minValue, dense, true
}

func (s *ObjectState) cacheIntFieldMatches(key intFieldCacheKey, keyToBucket map[int64]int32, matches [][]int32) {
	if s.intFieldMatchesCache == nil {
		s.intFieldMatchesCache = make(map[intFieldCacheKey]intFieldMatchesCacheEntry)
	}
	if len(s.intFieldMatchesCache) >= 8 {
		s.intFieldMatchesCache = make(map[intFieldCacheKey]intFieldMatchesCacheEntry)
	}
	s.intFieldMatchesCache[key] = intFieldMatchesCacheEntry{keyToBucket: keyToBucket, matches: matches}
}

func (s *ObjectState) cacheDenseIntField(key intFieldCacheKey, base int64, dense []int32, ok bool) {
	if s.intFieldDenseCache == nil {
		s.intFieldDenseCache = make(map[intFieldCacheKey]intFieldDenseCacheEntry)
	}
	if len(s.intFieldDenseCache) >= 8 {
		s.intFieldDenseCache = make(map[intFieldCacheKey]intFieldDenseCacheEntry)
	}
	s.intFieldDenseCache[key] = intFieldDenseCacheEntry{base: base, dense: dense, ok: ok}
}

func (s *ObjectState) intFieldKey(ordinal int32, fieldIdx int, mode IntFieldMode) (int64, bool) {
	if fieldIdx < 0 || fieldIdx >= len(s.Schema.Fields) {
		return 0, false
	}
	fieldName := s.Schema.Fields[fieldIdx].Name
	if value, ok := s.overlayValue(ordinal, fieldName); ok {
		return intFieldKeyFromRecord(value, mode)
	}
	switch mode {
	case IntFieldModeInt:
		value, ok := s.ReadIntByIndex(ordinal, fieldIdx)
		if !ok {
			return 0, false
		}
		return int64(value), true
	case IntFieldModeLong:
		value, ok := s.ReadLongByIndex(ordinal, fieldIdx)
		if !ok {
			return 0, false
		}
		return value, true
	case IntFieldModeRef:
		value, ok := s.ReadOrdinalByIndex(ordinal, fieldIdx)
		if !ok {
			return 0, false
		}
		return int64(value), true
	default:
		return 0, false
	}
}

func intFieldKeyFromRecord(value any, mode IntFieldMode) (int64, bool) {
	switch mode {
	case IntFieldModeInt:
		switch v := value.(type) {
		case int32:
			return int64(v), true
		case int:
			return int64(v), true
		case int8:
			return int64(v), true
		case int16:
			return int64(v), true
		case int64:
			return v, true
		default:
			return 0, false
		}
	case IntFieldModeLong:
		switch v := value.(type) {
		case int64:
			return v, true
		case int32:
			return int64(v), true
		case int:
			return int64(v), true
		case int8:
			return int64(v), true
		case int16:
			return int64(v), true
		default:
			return 0, false
		}
	case IntFieldModeRef:
		switch v := value.(type) {
		case int32:
			return int64(v), true
		case int:
			return int64(v), true
		default:
			return 0, false
		}
	default:
		return 0, false
	}
}

func anyToInt32(value any) (int32, bool) {
	switch v := value.(type) {
	case int32:
		return v, true
	case int:
		return int32(v), true
	case int8:
		return int32(v), true
	case int16:
		return int32(v), true
	case int64:
		return int32(v), true
	default:
		return 0, false
	}
}

func anyToInt64(value any) (int64, bool) {
	switch v := value.(type) {
	case int64:
		return v, true
	case int32:
		return int64(v), true
	case int:
		return int64(v), true
	case int16:
		return int64(v), true
	case int8:
		return int64(v), true
	default:
		return 0, false
	}
}

func anyToBool(value any) (bool, bool) {
	v, ok := value.(bool)
	return v, ok
}

func anyToFloat32(value any) (float32, bool) {
	switch v := value.(type) {
	case float32:
		return v, true
	case float64:
		return float32(v), true
	default:
		return 0, false
	}
}

func anyToFloat64(value any) (float64, bool) {
	switch v := value.(type) {
	case float64:
		return v, true
	case float32:
		return float64(v), true
	default:
		return 0, false
	}
}

func anyToString(value any) (string, bool) {
	v, ok := value.(string)
	return v, ok
}

func anyToBytes(value any) ([]byte, bool) {
	v, ok := value.([]byte)
	return v, ok
}

func (s *ObjectState) resetIntFieldCaches() {
	s.intFieldMatchesCache = nil
	s.intFieldUniqueCache = nil
	s.intFieldDenseCache = nil
}

func (s ObjectState) readVar(ordinal int32, fieldIdx int) ([]byte, bool) {
	if !isPopulated(s.Populated, ordinal) || ordinal > s.compactMaxOrdinal {
		return nil, false
	}
	physicalIdx := s.physicalFieldIndex(fieldIdx)
	if physicalIdx < 0 {
		return nil, false
	}
	shard, shardOrdinal := s.shard(ordinal)
	if shardOrdinal < 0 || shardOrdinal > shard.MaxOrdinal {
		return nil, false
	}
	bits := shard.BitsPerField[physicalIdx]
	end := shard.readFixed(shardOrdinal, physicalIdx)
	nullBit := uint64(1) << (bits - 1)
	if end&nullBit != 0 {
		return nil, false
	}
	end &^= nullBit
	var start uint64
	if shardOrdinal != 0 {
		start = shard.readFixed(shardOrdinal-1, physicalIdx) &^ nullBit
	}
	if end < start || int(end) > len(shard.VarData[physicalIdx]) {
		return nil, false
	}
	return shard.VarData[physicalIdx][start:end], true
}

func (s *ObjectShard) readFixed(ordinal int32, fieldIdx int) uint64 {
	bitOffset := uint64(ordinal)*s.BitsPerRecord + s.BitOffsetByField[fieldIdx]
	return s.Fixed.Get(bitOffset, uint64(s.BitsPerField[fieldIdx]))
}

func (s ListState) Elements(ordinal int32) []int32 {
	if !isPopulated(s.Populated, ordinal) {
		return nil
	}
	if record, ok := s.deltaRecords[ordinal]; ok {
		return append([]int32(nil), record...)
	}
	if ordinal > s.compactMaxOrdinal {
		return nil
	}
	shard, shardOrdinal := s.shard(ordinal)
	if shardOrdinal < 0 || shardOrdinal > shard.MaxOrdinal {
		return nil
	}
	start := uint64(0)
	if shardOrdinal != 0 {
		start = shard.ListPointerData.Get(uint64(shardOrdinal-1)*uint64(shard.BitsPerListPointer), uint64(shard.BitsPerListPointer))
	}
	end := shard.ListPointerData.Get(uint64(shardOrdinal)*uint64(shard.BitsPerListPointer), uint64(shard.BitsPerListPointer))
	out := make([]int32, 0, end-start)
	for i := start; i < end; i++ {
		value := shard.ElementData.Get(i*uint64(shard.BitsPerElement), uint64(shard.BitsPerElement))
		out = append(out, int32(value))
	}
	return out
}

func (s ListState) shard(ordinal int32) (*ListShard, int32) {
	if len(s.Shards) == 1 {
		return &s.Shards[0], ordinal
	}
	return &s.Shards[int(ordinal)&s.ShardMask], int32(uint32(ordinal) >> s.ShardShift)
}

func (s SetState) Elements(ordinal int32) []int32 {
	if !isPopulated(s.Populated, ordinal) {
		return nil
	}
	if record, ok := s.deltaRecords[ordinal]; ok {
		return append([]int32(nil), record...)
	}
	if ordinal > s.compactMaxOrdinal {
		return nil
	}
	shard, shardOrdinal := s.shard(ordinal)
	if shardOrdinal < 0 || shardOrdinal > shard.MaxOrdinal {
		return nil
	}
	start := uint64(0)
	if shardOrdinal != 0 {
		start = shard.SetPointerAndSizeData.Get(uint64(shardOrdinal-1)*uint64(shard.BitsPerFixedLengthSetPortion), uint64(shard.BitsPerSetPointer))
	}
	end := shard.SetPointerAndSizeData.Get(uint64(shardOrdinal)*uint64(shard.BitsPerFixedLengthSetPortion), uint64(shard.BitsPerSetPointer))
	out := make([]int32, 0, end-start)
	for i := start; i < end; i++ {
		value := shard.ElementData.Get(i*uint64(shard.BitsPerElement), uint64(shard.BitsPerElement))
		if value != shard.EmptyBucketValue {
			out = append(out, int32(value))
		}
	}
	return out
}

func (s SetState) shard(ordinal int32) (*SetShard, int32) {
	if len(s.Shards) == 1 {
		return &s.Shards[0], ordinal
	}
	return &s.Shards[int(ordinal)&s.ShardMask], int32(uint32(ordinal) >> s.ShardShift)
}

func (s MapState) Entries(ordinal int32) []MapEntry {
	if !isPopulated(s.Populated, ordinal) {
		return nil
	}
	if record, ok := s.deltaRecords[ordinal]; ok {
		return append([]MapEntry(nil), record...)
	}
	if ordinal > s.compactMaxOrdinal {
		return nil
	}
	shard, shardOrdinal := s.shard(ordinal)
	if shardOrdinal < 0 || shardOrdinal > shard.MaxOrdinal {
		return nil
	}
	start := uint64(0)
	if shardOrdinal != 0 {
		start = shard.MapPointerAndSizeData.Get(uint64(shardOrdinal-1)*uint64(shard.BitsPerFixedLengthMapPortion), uint64(shard.BitsPerMapPointer))
	}
	end := shard.MapPointerAndSizeData.Get(uint64(shardOrdinal)*uint64(shard.BitsPerFixedLengthMapPortion), uint64(shard.BitsPerMapPointer))
	out := make([]MapEntry, 0, end-start)
	for i := start; i < end; i++ {
		offset := i * uint64(shard.BitsPerMapEntry)
		key := shard.EntryData.Get(offset, uint64(shard.BitsPerKeyElement))
		if key == shard.EmptyBucketKeyValue {
			continue
		}
		value := shard.EntryData.Get(offset+uint64(shard.BitsPerKeyElement), uint64(shard.BitsPerValueElement))
		out = append(out, MapEntry{KeyOrdinal: int32(key), ValueOrdinal: int32(value)})
	}
	return out
}

func (s MapState) shard(ordinal int32) (*MapShard, int32) {
	if len(s.Shards) == 1 {
		return &s.Shards[0], ordinal
	}
	return &s.Shards[int(ordinal)&s.ShardMask], int32(uint32(ordinal) >> s.ShardShift)
}

func (s ListState) elementsPhysical(ordinal int32) []int32 {
	shard, shardOrdinal := s.shard(ordinal)
	start := uint64(0)
	if shardOrdinal != 0 {
		start = shard.ListPointerData.Get(uint64(shardOrdinal-1)*uint64(shard.BitsPerListPointer), uint64(shard.BitsPerListPointer))
	}
	end := shard.ListPointerData.Get(uint64(shardOrdinal)*uint64(shard.BitsPerListPointer), uint64(shard.BitsPerListPointer))
	out := make([]int32, 0, end-start)
	for i := start; i < end; i++ {
		value := shard.ElementData.Get(i*uint64(shard.BitsPerElement), uint64(shard.BitsPerElement))
		out = append(out, int32(value))
	}
	return out
}

func (s SetState) elementsPhysical(ordinal int32) []int32 {
	shard, shardOrdinal := s.shard(ordinal)
	start := uint64(0)
	if shardOrdinal != 0 {
		start = shard.SetPointerAndSizeData.Get(uint64(shardOrdinal-1)*uint64(shard.BitsPerFixedLengthSetPortion), uint64(shard.BitsPerSetPointer))
	}
	end := shard.SetPointerAndSizeData.Get(uint64(shardOrdinal)*uint64(shard.BitsPerFixedLengthSetPortion), uint64(shard.BitsPerSetPointer))
	out := make([]int32, 0, end-start)
	for i := start; i < end; i++ {
		value := shard.ElementData.Get(i*uint64(shard.BitsPerElement), uint64(shard.BitsPerElement))
		if value != shard.EmptyBucketValue {
			out = append(out, int32(value))
		}
	}
	return out
}

func (s MapState) entriesPhysical(ordinal int32) []MapEntry {
	shard, shardOrdinal := s.shard(ordinal)
	start := uint64(0)
	if shardOrdinal != 0 {
		start = shard.MapPointerAndSizeData.Get(uint64(shardOrdinal-1)*uint64(shard.BitsPerFixedLengthMapPortion), uint64(shard.BitsPerMapPointer))
	}
	end := shard.MapPointerAndSizeData.Get(uint64(shardOrdinal)*uint64(shard.BitsPerFixedLengthMapPortion), uint64(shard.BitsPerMapPointer))
	out := make([]MapEntry, 0, end-start)
	for i := start; i < end; i++ {
		offset := i * uint64(shard.BitsPerMapEntry)
		key := shard.EntryData.Get(offset, uint64(shard.BitsPerKeyElement))
		if key == shard.EmptyBucketKeyValue {
			continue
		}
		value := shard.EntryData.Get(offset+uint64(shard.BitsPerKeyElement), uint64(shard.BitsPerValueElement))
		out = append(out, MapEntry{KeyOrdinal: int32(key), ValueOrdinal: int32(value)})
	}
	return out
}

func materializeObjectRecord(s schema.Schema, shard *ObjectShard, shardOrdinal int32) map[string]any {
	record := make(map[string]any, len(s.Fields))
	for fieldIdx, field := range s.Fields {
		switch field.Type {
		case schema.Reference:
			value := shard.readFixed(shardOrdinal, fieldIdx)
			if value != shard.NullValueByField[fieldIdx] {
				record[field.Name] = int32(value)
			}
		case schema.Int:
			value := shard.readFixed(shardOrdinal, fieldIdx)
			if value != shard.NullValueByField[fieldIdx] {
				record[field.Name] = decodeZigZagInt(uint32(value))
			}
		case schema.Long:
			value := shard.readFixed(shardOrdinal, fieldIdx)
			if value != shard.NullValueByField[fieldIdx] {
				record[field.Name] = decodeZigZagLong(value)
			}
		case schema.Boolean:
			value := shard.readFixed(shardOrdinal, fieldIdx)
			if value != shard.NullValueByField[fieldIdx] {
				record[field.Name] = value == 1
			}
		case schema.Float:
			value := shard.readFixed(shardOrdinal, fieldIdx)
			if value != shard.NullValueByField[fieldIdx] {
				record[field.Name] = math.Float32frombits(uint32(value))
			}
		case schema.Double:
			value := shard.readFixed(shardOrdinal, fieldIdx)
			if value != shard.NullValueByField[fieldIdx] {
				record[field.Name] = math.Float64frombits(value)
			}
		case schema.String:
			if data, ok := readShardVar(shard, shardOrdinal, fieldIdx); ok {
				if text, ok := decodeHollowString(data); ok {
					record[field.Name] = text
				}
			}
		case schema.Bytes:
			if data, ok := readShardVar(shard, shardOrdinal, fieldIdx); ok {
				record[field.Name] = append([]byte(nil), data...)
			}
		}
	}
	return record
}

func readShardVar(shard *ObjectShard, shardOrdinal int32, fieldIdx int) ([]byte, bool) {
	bits := shard.BitsPerField[fieldIdx]
	end := shard.readFixed(shardOrdinal, fieldIdx)
	nullBit := uint64(1) << (bits - 1)
	if end&nullBit != 0 {
		return nil, false
	}
	end &^= nullBit
	var start uint64
	if shardOrdinal != 0 {
		start = shard.readFixed(shardOrdinal-1, fieldIdx) &^ nullBit
	}
	if end < start || int(end) > len(shard.VarData[fieldIdx]) {
		return nil, false
	}
	return shard.VarData[fieldIdx][start:end], true
}

func isPopulated(bits []uint64, ordinal int32) bool {
	word := int(ordinal / 64)
	bit := uint(ordinal % 64)
	return word >= 0 && word < len(bits) && bits[word]&(uint64(1)<<bit) != 0
}

func ReadDelta(r io.Reader) (Engine, error) {
	br := ensureByteReader(r)
	blobReader := blob.NewReader(br)
	header, err := blobReader.ReadHeader()
	if err != nil {
		return Engine{}, err
	}
	numStates, err := blobReader.ReadNumStates()
	if err != nil {
		return Engine{}, err
	}
	if numStates < 0 {
		return Engine{}, fmt.Errorf("negative type state count %d", numStates)
	}

	engine := Engine{Header: header, Types: make([]TypeState, 0, numStates)}
	for i := int32(0); i < numStates; i++ {
		s, err := schema.ReadBinary(br)
		if err != nil {
			return Engine{}, err
		}
		numShards, err := readNumShards(br)
		if err != nil {
			return Engine{}, err
		}
		if err := discardDeltaPayload(br, s, numShards); err != nil {
			return Engine{}, fmt.Errorf("discard %s delta payload: %w", s.Name, err)
		}
		engine.Types = append(engine.Types, TypeState{Schema: s, NumShards: numShards})
	}
	return engine, nil
}

func (e *Engine) ApplyDelta(r io.Reader) error {
	br := ensureByteReader(r)
	blobReader := blob.NewReader(br)
	header, err := blobReader.ReadHeader()
	if err != nil {
		return err
	}
	numStates, err := blobReader.ReadNumStates()
	if err != nil {
		return err
	}
	for i := int32(0); i < numStates; i++ {
		s, err := schema.ReadBinary(br)
		if err != nil {
			return err
		}
		numShards, err := readNumShards(br)
		if err != nil {
			return err
		}
		if s.Kind != schema.ObjectKind {
			if s.Kind == schema.ListKind {
				delta, err := readListDelta(br, s, numShards)
				if err != nil {
					return err
				}
				if err := e.applyListDelta(s.Name, delta); err != nil {
					return err
				}
			} else if s.Kind == schema.SetKind {
				delta, err := readSetDelta(br, numShards)
				if err != nil {
					return err
				}
				if err := e.applySetDelta(s.Name, delta); err != nil {
					return err
				}
			} else if s.Kind == schema.MapKind {
				delta, err := readMapDelta(br, numShards)
				if err != nil {
					return err
				}
				if err := e.applyMapDelta(s.Name, delta); err != nil {
					return err
				}
			} else {
				if err := discardDeltaPayload(br, s, numShards); err != nil {
					return err
				}
			}
			continue
		}
		delta, err := readObjectDelta(br, s, numShards)
		if err != nil {
			return err
		}
		if err := e.applyObjectDelta(s.Name, delta); err != nil {
			return err
		}
	}
	e.Header = header
	return nil
}

func readNumShards(r byteReader) (int32, error) {
	backCompatBytes, err := hollowenc.ReadVInt(r)
	if err != nil {
		return 0, err
	}
	if backCompatBytes == 0 {
		return 1, nil
	}
	if err := skipForwardCompatibilityBytes(r); err != nil {
		return 0, err
	}
	numShards, err := hollowenc.ReadVInt(r)
	if err != nil {
		return 0, err
	}
	if numShards <= 0 || numShards&(numShards-1) != 0 {
		return 0, fmt.Errorf("number of shards must be a power of two: %d", numShards)
	}
	return numShards, nil
}

func readObjectSnapshot(r byteReader, s schema.Schema, numShards int32) (ObjectState, error) {
	state := ObjectState{Schema: s, Shards: make([]ObjectShard, 0, numShards)}
	if numShards > 1 {
		max, err := hollowenc.ReadVInt(r)
		if err != nil {
			return ObjectState{}, err
		}
		state.MaxOrdinal = max
	}
	for i := int32(0); i < numShards; i++ {
		shard, err := readObjectShard(r, s, false)
		if err != nil {
			return ObjectState{}, err
		}
		state.Shards = append(state.Shards, shard)
	}
	if numShards == 1 && len(state.Shards) == 1 {
		state.MaxOrdinal = state.Shards[0].MaxOrdinal
	}
	state.compactMaxOrdinal = state.MaxOrdinal
	state.ShardMask = int(numShards - 1)
	state.ShardShift = uint(31 - leadingZeros32(uint32(numShards)))
	state.physicalFieldIdx = make([]int, len(state.Schema.Fields))
	for idx := range state.physicalFieldIdx {
		state.physicalFieldIdx[idx] = idx
	}
	populated, err := readPopulatedOrdinals(r)
	if err != nil {
		return ObjectState{}, err
	}
	state.Populated = populated
	return state, nil
}

func filterObjectState(state ObjectState, filter Filter) ObjectState {
	allIncluded := true
	for _, field := range state.Schema.Fields {
		if !filter.IncludesField(state.Schema.Name, field.Name) {
			allIncluded = false
			break
		}
	}
	if allIncluded {
		return state
	}
	fields := make([]schema.Field, 0, len(state.Schema.Fields))
	physical := make([]int, 0, len(state.Schema.Fields))
	for idx, field := range state.Schema.Fields {
		if filter.IncludesField(state.Schema.Name, field.Name) {
			fields = append(fields, field)
			if len(state.physicalFieldIdx) == 0 {
				physical = append(physical, idx)
			} else {
				physical = append(physical, state.physicalFieldIdx[idx])
			}
		}
	}
	state.Schema.Fields = fields
	state.physicalFieldIdx = physical
	if len(state.deltaRecords) != 0 {
		for ordinal, record := range state.deltaRecords {
			next := map[string]any{}
			for _, field := range fields {
				if value, ok := record[field.Name]; ok {
					next[field.Name] = value
				}
			}
			state.deltaRecords[ordinal] = next
		}
	}
	return state
}

func readListSnapshot(r byteReader, s schema.Schema, numShards int32) (ListState, error) {
	state := ListState{Schema: s, Shards: make([]ListShard, 0, numShards)}
	if numShards > 1 {
		maxOrdinal, err := hollowenc.ReadVInt(r)
		if err != nil {
			return ListState{}, err
		}
		state.MaxOrdinal = maxOrdinal
	}
	for i := int32(0); i < numShards; i++ {
		shard, err := readListShard(r, false)
		if err != nil {
			return ListState{}, err
		}
		state.Shards = append(state.Shards, shard)
	}
	if numShards == 1 && len(state.Shards) == 1 {
		state.MaxOrdinal = state.Shards[0].MaxOrdinal
	}
	state.compactMaxOrdinal = state.MaxOrdinal
	state.ShardMask = int(numShards - 1)
	state.ShardShift = uint(31 - leadingZeros32(uint32(numShards)))
	populated, err := readPopulatedOrdinals(r)
	if err != nil {
		return ListState{}, err
	}
	state.Populated = populated
	return state, nil
}

func readSetSnapshot(r byteReader, s schema.Schema, numShards int32) (SetState, error) {
	state := SetState{Schema: s, Shards: make([]SetShard, 0, numShards)}
	if numShards > 1 {
		maxOrdinal, err := hollowenc.ReadVInt(r)
		if err != nil {
			return SetState{}, err
		}
		state.MaxOrdinal = maxOrdinal
	}
	for i := int32(0); i < numShards; i++ {
		shard, err := readSetShard(r, false)
		if err != nil {
			return SetState{}, err
		}
		state.Shards = append(state.Shards, shard)
	}
	if numShards == 1 && len(state.Shards) == 1 {
		state.MaxOrdinal = state.Shards[0].MaxOrdinal
	}
	state.compactMaxOrdinal = state.MaxOrdinal
	state.ShardMask = int(numShards - 1)
	state.ShardShift = uint(31 - leadingZeros32(uint32(numShards)))
	populated, err := readPopulatedOrdinals(r)
	if err != nil {
		return SetState{}, err
	}
	state.Populated = populated
	return state, nil
}

func readMapSnapshot(r byteReader, s schema.Schema, numShards int32) (MapState, error) {
	state := MapState{Schema: s, Shards: make([]MapShard, 0, numShards)}
	if numShards > 1 {
		maxOrdinal, err := hollowenc.ReadVInt(r)
		if err != nil {
			return MapState{}, err
		}
		state.MaxOrdinal = maxOrdinal
	}
	for i := int32(0); i < numShards; i++ {
		shard, err := readMapShard(r, false)
		if err != nil {
			return MapState{}, err
		}
		state.Shards = append(state.Shards, shard)
	}
	if numShards == 1 && len(state.Shards) == 1 {
		state.MaxOrdinal = state.Shards[0].MaxOrdinal
	}
	state.compactMaxOrdinal = state.MaxOrdinal
	state.ShardMask = int(numShards - 1)
	state.ShardShift = uint(31 - leadingZeros32(uint32(numShards)))
	populated, err := readPopulatedOrdinals(r)
	if err != nil {
		return MapState{}, err
	}
	state.Populated = populated
	return state, nil
}

func readObjectShard(r byteReader, s schema.Schema, isDelta bool) (ObjectShard, error) {
	maxOrdinal, err := hollowenc.ReadVInt(r)
	if err != nil {
		return ObjectShard{}, err
	}
	if isDelta {
		if err := discardGapEncoded(r); err != nil {
			return ObjectShard{}, err
		}
		if err := discardGapEncoded(r); err != nil {
			return ObjectShard{}, err
		}
	}
	shard := ObjectShard{
		MaxOrdinal:       maxOrdinal,
		BitsPerField:     make([]int, len(s.Fields)),
		BitOffsetByField: make([]uint64, len(s.Fields)),
		NullValueByField: make([]uint64, len(s.Fields)),
		VarData:          make([][]byte, len(s.Fields)),
	}
	for i := range s.Fields {
		bits, err := hollowenc.ReadVInt(r)
		if err != nil {
			return ObjectShard{}, err
		}
		shard.BitsPerField[i] = int(bits)
		shard.BitOffsetByField[i] = shard.BitsPerRecord
		if bits == 64 {
			shard.NullValueByField[i] = ^uint64(0)
		} else {
			shard.NullValueByField[i] = (uint64(1) << uint(bits)) - 1
		}
		shard.BitsPerRecord += uint64(bits)
	}
	fixed, err := hollowenc.ReadFixedLengthArray(r)
	if err != nil {
		return ObjectShard{}, err
	}
	shard.Fixed = fixed
	for i := range s.Fields {
		data, err := readVarLengthBytes(r)
		if err != nil {
			return ObjectShard{}, err
		}
		shard.VarData[i] = data
	}
	return shard, nil
}

type objectDelta struct {
	Schema     schema.Schema
	MaxOrdinal int32
	Removals   []int32
	Additions  []int32
	Records    []map[string]any
}

type listDelta struct {
	MaxOrdinal int32
	Removals   []int32
	Additions  []int32
	Records    [][]int32
}

type setDelta struct {
	MaxOrdinal int32
	Removals   []int32
	Additions  []int32
	Records    [][]int32
}

type mapDelta struct {
	MaxOrdinal int32
	Removals   []int32
	Additions  []int32
	Records    [][]MapEntry
}

func readObjectDelta(r byteReader, s schema.Schema, numShards int32) (objectDelta, error) {
	if numShards > 1 {
		globalMax, err := hollowenc.ReadVInt(r)
		if err != nil {
			return objectDelta{}, err
		}
		combined := objectDelta{Schema: s, MaxOrdinal: globalMax}
		for shard := int32(0); shard < numShards; shard++ {
			local, err := readObjectDelta(r, s, 1)
			if err != nil {
				return objectDelta{}, err
			}
			for _, ordinal := range local.Removals {
				combined.Removals = append(combined.Removals, ordinal*numShards+shard)
			}
			for idx, ordinal := range local.Additions {
				combined.Additions = append(combined.Additions, ordinal*numShards+shard)
				combined.Records = append(combined.Records, local.Records[idx])
			}
		}
		return combined, nil
	}
	maxOrdinal, err := hollowenc.ReadVInt(r)
	if err != nil {
		return objectDelta{}, err
	}
	removals, err := hollowenc.ReadGapEncoded(r)
	if err != nil {
		return objectDelta{}, err
	}
	additions, err := hollowenc.ReadGapEncoded(r)
	if err != nil {
		return objectDelta{}, err
	}
	shard, err := readObjectShardAfterDeltaOrdinals(r, s, maxOrdinal)
	if err != nil {
		return objectDelta{}, err
	}
	records := make([]map[string]any, len(additions))
	for i := range additions {
		records[i] = materializeObjectRecord(s, &shard, int32(i))
	}
	return objectDelta{Schema: s, MaxOrdinal: maxOrdinal, Removals: removals, Additions: additions, Records: records}, nil
}

func readListDelta(r byteReader, _ schema.Schema, numShards int32) (listDelta, error) {
	if numShards > 1 {
		globalMax, err := hollowenc.ReadVInt(r)
		if err != nil {
			return listDelta{}, err
		}
		combined := listDelta{MaxOrdinal: globalMax}
		for shard := int32(0); shard < numShards; shard++ {
			local, err := readListDelta(r, schema.Schema{}, 1)
			if err != nil {
				return listDelta{}, err
			}
			for _, ordinal := range local.Removals {
				combined.Removals = append(combined.Removals, ordinal*numShards+shard)
			}
			for idx, ordinal := range local.Additions {
				combined.Additions = append(combined.Additions, ordinal*numShards+shard)
				combined.Records = append(combined.Records, local.Records[idx])
			}
		}
		return combined, nil
	}
	maxOrdinal, err := hollowenc.ReadVInt(r)
	if err != nil {
		return listDelta{}, err
	}
	removals, err := hollowenc.ReadGapEncoded(r)
	if err != nil {
		return listDelta{}, err
	}
	additions, err := hollowenc.ReadGapEncoded(r)
	if err != nil {
		return listDelta{}, err
	}
	shard, err := readListShardAfterDeltaOrdinals(r, int32(len(additions)-1))
	if err != nil {
		return listDelta{}, err
	}
	records := make([][]int32, len(additions))
	temp := ListState{Shards: []ListShard{shard}, Populated: populatedAll(len(additions))}
	for i := range additions {
		records[i] = temp.elementsPhysical(int32(i))
	}
	return listDelta{MaxOrdinal: maxOrdinal, Removals: removals, Additions: additions, Records: records}, nil
}

func readListShardAfterDeltaOrdinals(r byteReader, maxOrdinal int32) (ListShard, error) {
	bitsPerPointer, err := hollowenc.ReadVInt(r)
	if err != nil {
		return ListShard{}, err
	}
	bitsPerElement, err := hollowenc.ReadVInt(r)
	if err != nil {
		return ListShard{}, err
	}
	totalElements, err := hollowenc.ReadVLong(r)
	if err != nil {
		return ListShard{}, err
	}
	pointers, err := hollowenc.ReadFixedLengthArray(r)
	if err != nil {
		return ListShard{}, err
	}
	elements, err := hollowenc.ReadFixedLengthArray(r)
	if err != nil {
		return ListShard{}, err
	}
	return ListShard{
		MaxOrdinal:            maxOrdinal,
		BitsPerListPointer:    int(bitsPerPointer),
		BitsPerElement:        int(bitsPerElement),
		TotalNumberOfElements: totalElements,
		ListPointerData:       pointers,
		ElementData:           elements,
	}, nil
}

func readSetDelta(r byteReader, numShards int32) (setDelta, error) {
	if numShards > 1 {
		globalMax, err := hollowenc.ReadVInt(r)
		if err != nil {
			return setDelta{}, err
		}
		combined := setDelta{MaxOrdinal: globalMax}
		for shard := int32(0); shard < numShards; shard++ {
			local, err := readSetDelta(r, 1)
			if err != nil {
				return setDelta{}, err
			}
			for _, ordinal := range local.Removals {
				combined.Removals = append(combined.Removals, ordinal*numShards+shard)
			}
			for idx, ordinal := range local.Additions {
				combined.Additions = append(combined.Additions, ordinal*numShards+shard)
				combined.Records = append(combined.Records, local.Records[idx])
			}
		}
		return combined, nil
	}
	maxOrdinal, err := hollowenc.ReadVInt(r)
	if err != nil {
		return setDelta{}, err
	}
	removals, err := hollowenc.ReadGapEncoded(r)
	if err != nil {
		return setDelta{}, err
	}
	additions, err := hollowenc.ReadGapEncoded(r)
	if err != nil {
		return setDelta{}, err
	}
	shard, err := readSetShardAfterDeltaOrdinals(r, int32(len(additions)-1))
	if err != nil {
		return setDelta{}, err
	}
	temp := SetState{Shards: []SetShard{shard}, Populated: populatedAll(len(additions))}
	records := make([][]int32, len(additions))
	for i := range additions {
		records[i] = temp.elementsPhysical(int32(i))
	}
	return setDelta{MaxOrdinal: maxOrdinal, Removals: removals, Additions: additions, Records: records}, nil
}

func readSetShardAfterDeltaOrdinals(r byteReader, maxOrdinal int32) (SetShard, error) {
	bitsPerPointer, err := hollowenc.ReadVInt(r)
	if err != nil {
		return SetShard{}, err
	}
	bitsPerSize, err := hollowenc.ReadVInt(r)
	if err != nil {
		return SetShard{}, err
	}
	bitsPerElement, err := hollowenc.ReadVInt(r)
	if err != nil {
		return SetShard{}, err
	}
	totalBuckets, err := hollowenc.ReadVLong(r)
	if err != nil {
		return SetShard{}, err
	}
	pointers, err := hollowenc.ReadFixedLengthArray(r)
	if err != nil {
		return SetShard{}, err
	}
	elements, err := hollowenc.ReadFixedLengthArray(r)
	if err != nil {
		return SetShard{}, err
	}
	return SetShard{MaxOrdinal: maxOrdinal, BitsPerSetPointer: int(bitsPerPointer), BitsPerSetSizeValue: int(bitsPerSize), BitsPerFixedLengthSetPortion: int(bitsPerPointer + bitsPerSize), BitsPerElement: int(bitsPerElement), EmptyBucketValue: (uint64(1) << uint(bitsPerElement)) - 1, TotalNumberOfBuckets: totalBuckets, SetPointerAndSizeData: pointers, ElementData: elements}, nil
}

func readMapDelta(r byteReader, numShards int32) (mapDelta, error) {
	if numShards > 1 {
		globalMax, err := hollowenc.ReadVInt(r)
		if err != nil {
			return mapDelta{}, err
		}
		combined := mapDelta{MaxOrdinal: globalMax}
		for shard := int32(0); shard < numShards; shard++ {
			local, err := readMapDelta(r, 1)
			if err != nil {
				return mapDelta{}, err
			}
			for _, ordinal := range local.Removals {
				combined.Removals = append(combined.Removals, ordinal*numShards+shard)
			}
			for idx, ordinal := range local.Additions {
				combined.Additions = append(combined.Additions, ordinal*numShards+shard)
				combined.Records = append(combined.Records, local.Records[idx])
			}
		}
		return combined, nil
	}
	maxOrdinal, err := hollowenc.ReadVInt(r)
	if err != nil {
		return mapDelta{}, err
	}
	removals, err := hollowenc.ReadGapEncoded(r)
	if err != nil {
		return mapDelta{}, err
	}
	additions, err := hollowenc.ReadGapEncoded(r)
	if err != nil {
		return mapDelta{}, err
	}
	shard, err := readMapShardAfterDeltaOrdinals(r, int32(len(additions)-1))
	if err != nil {
		return mapDelta{}, err
	}
	temp := MapState{Shards: []MapShard{shard}, Populated: populatedAll(len(additions))}
	records := make([][]MapEntry, len(additions))
	for i := range additions {
		records[i] = temp.entriesPhysical(int32(i))
	}
	return mapDelta{MaxOrdinal: maxOrdinal, Removals: removals, Additions: additions, Records: records}, nil
}

func readMapShardAfterDeltaOrdinals(r byteReader, maxOrdinal int32) (MapShard, error) {
	bitsPerPointer, err := hollowenc.ReadVInt(r)
	if err != nil {
		return MapShard{}, err
	}
	bitsPerSize, err := hollowenc.ReadVInt(r)
	if err != nil {
		return MapShard{}, err
	}
	bitsPerKey, err := hollowenc.ReadVInt(r)
	if err != nil {
		return MapShard{}, err
	}
	bitsPerValue, err := hollowenc.ReadVInt(r)
	if err != nil {
		return MapShard{}, err
	}
	totalBuckets, err := hollowenc.ReadVLong(r)
	if err != nil {
		return MapShard{}, err
	}
	pointers, err := hollowenc.ReadFixedLengthArray(r)
	if err != nil {
		return MapShard{}, err
	}
	entries, err := hollowenc.ReadFixedLengthArray(r)
	if err != nil {
		return MapShard{}, err
	}
	return MapShard{MaxOrdinal: maxOrdinal, BitsPerMapPointer: int(bitsPerPointer), BitsPerMapSizeValue: int(bitsPerSize), BitsPerFixedLengthMapPortion: int(bitsPerPointer + bitsPerSize), BitsPerKeyElement: int(bitsPerKey), BitsPerValueElement: int(bitsPerValue), BitsPerMapEntry: int(bitsPerKey + bitsPerValue), EmptyBucketKeyValue: (uint64(1) << uint(bitsPerKey)) - 1, TotalNumberOfBuckets: totalBuckets, MapPointerAndSizeData: pointers, EntryData: entries}, nil
}

func readObjectShardAfterDeltaOrdinals(r byteReader, s schema.Schema, maxOrdinal int32) (ObjectShard, error) {
	shard := ObjectShard{
		MaxOrdinal:       maxOrdinal,
		BitsPerField:     make([]int, len(s.Fields)),
		BitOffsetByField: make([]uint64, len(s.Fields)),
		NullValueByField: make([]uint64, len(s.Fields)),
		VarData:          make([][]byte, len(s.Fields)),
	}
	for i := range s.Fields {
		fieldBits, err := hollowenc.ReadVInt(r)
		if err != nil {
			return ObjectShard{}, err
		}
		shard.BitsPerField[i] = int(fieldBits)
		shard.BitOffsetByField[i] = shard.BitsPerRecord
		if fieldBits == 64 {
			shard.NullValueByField[i] = ^uint64(0)
		} else {
			shard.NullValueByField[i] = (uint64(1) << uint(fieldBits)) - 1
		}
		shard.BitsPerRecord += uint64(fieldBits)
	}
	fixed, err := hollowenc.ReadFixedLengthArray(r)
	if err != nil {
		return ObjectShard{}, err
	}
	shard.Fixed = fixed
	for i := range s.Fields {
		data, err := readVarLengthBytes(r)
		if err != nil {
			return ObjectShard{}, err
		}
		shard.VarData[i] = data
	}
	return shard, nil
}

func (e *Engine) applyObjectDelta(typeName string, delta objectDelta) error {
	for i := range e.Types {
		if e.Types[i].Schema.Name != typeName {
			continue
		}
		object := e.Types[i].Object
		if object == nil {
			return fmt.Errorf("type %s is not an object", typeName)
		}
		for _, ordinal := range delta.Removals {
			if ordinal < 0 {
				continue
			}
			object.Populated = clearPopulatedOrdinal(object.Populated, ordinal)
			if object.deltaRecords != nil {
				delete(object.deltaRecords, ordinal)
			}
		}
		for idx, ordinal := range delta.Additions {
			if ordinal < 0 {
				continue
			}
			object.Populated = setPopulatedOrdinal(object.Populated, ordinal)
			if object.deltaRecords == nil {
				object.deltaRecords = make(map[int32]map[string]any, len(delta.Additions))
			}
			object.deltaRecords[ordinal] = delta.Records[idx]
		}
		object.MaxOrdinal = delta.MaxOrdinal
		object.Populated = trimPopulatedOrdinals(object.Populated, object.MaxOrdinal)
		if object.deltaRecords != nil {
			for ordinal := range object.deltaRecords {
				if ordinal > object.MaxOrdinal || !isPopulated(object.Populated, ordinal) {
					delete(object.deltaRecords, ordinal)
				}
			}
		}
		object.resetIntFieldCaches()
		return nil
	}
	return fmt.Errorf("delta type %s not found", typeName)
}

func (e *Engine) applyListDelta(typeName string, delta listDelta) error {
	for i := range e.Types {
		if e.Types[i].Schema.Name != typeName {
			continue
		}
		list := e.Types[i].List
		if list == nil {
			return fmt.Errorf("type %s is not a list", typeName)
		}
		for _, ordinal := range delta.Removals {
			if ordinal < 0 {
				continue
			}
			list.Populated = clearPopulatedOrdinal(list.Populated, ordinal)
			if list.deltaRecords != nil {
				delete(list.deltaRecords, ordinal)
			}
		}
		for idx, ordinal := range delta.Additions {
			if ordinal < 0 {
				continue
			}
			list.Populated = setPopulatedOrdinal(list.Populated, ordinal)
			if list.deltaRecords == nil {
				list.deltaRecords = make(map[int32][]int32, len(delta.Additions))
			}
			list.deltaRecords[ordinal] = append([]int32(nil), delta.Records[idx]...)
		}
		list.MaxOrdinal = delta.MaxOrdinal
		list.Populated = trimPopulatedOrdinals(list.Populated, list.MaxOrdinal)
		if list.deltaRecords != nil {
			for ordinal := range list.deltaRecords {
				if ordinal > list.MaxOrdinal || !isPopulated(list.Populated, ordinal) {
					delete(list.deltaRecords, ordinal)
				}
			}
		}
		return nil
	}
	return fmt.Errorf("delta list type %s not found", typeName)
}

func (e *Engine) applySetDelta(typeName string, delta setDelta) error {
	for i := range e.Types {
		if e.Types[i].Schema.Name != typeName {
			continue
		}
		set := e.Types[i].Set
		if set == nil {
			return fmt.Errorf("type %s is not a set", typeName)
		}
		for _, ordinal := range delta.Removals {
			if ordinal < 0 {
				continue
			}
			set.Populated = clearPopulatedOrdinal(set.Populated, ordinal)
			if set.deltaRecords != nil {
				delete(set.deltaRecords, ordinal)
			}
		}
		for idx, ordinal := range delta.Additions {
			if ordinal < 0 {
				continue
			}
			set.Populated = setPopulatedOrdinal(set.Populated, ordinal)
			if set.deltaRecords == nil {
				set.deltaRecords = make(map[int32][]int32, len(delta.Additions))
			}
			set.deltaRecords[ordinal] = append([]int32(nil), delta.Records[idx]...)
		}
		set.MaxOrdinal = delta.MaxOrdinal
		set.Populated = trimPopulatedOrdinals(set.Populated, set.MaxOrdinal)
		if set.deltaRecords != nil {
			for ordinal := range set.deltaRecords {
				if ordinal > set.MaxOrdinal || !isPopulated(set.Populated, ordinal) {
					delete(set.deltaRecords, ordinal)
				}
			}
		}
		return nil
	}
	return fmt.Errorf("delta set type %s not found", typeName)
}

func (e *Engine) applyMapDelta(typeName string, delta mapDelta) error {
	for i := range e.Types {
		if e.Types[i].Schema.Name != typeName {
			continue
		}
		hollowMap := e.Types[i].Map
		if hollowMap == nil {
			return fmt.Errorf("type %s is not a map", typeName)
		}
		for _, ordinal := range delta.Removals {
			if ordinal < 0 {
				continue
			}
			hollowMap.Populated = clearPopulatedOrdinal(hollowMap.Populated, ordinal)
			if hollowMap.deltaRecords != nil {
				delete(hollowMap.deltaRecords, ordinal)
			}
		}
		for idx, ordinal := range delta.Additions {
			if ordinal < 0 {
				continue
			}
			hollowMap.Populated = setPopulatedOrdinal(hollowMap.Populated, ordinal)
			if hollowMap.deltaRecords == nil {
				hollowMap.deltaRecords = make(map[int32][]MapEntry, len(delta.Additions))
			}
			hollowMap.deltaRecords[ordinal] = append([]MapEntry(nil), delta.Records[idx]...)
		}
		hollowMap.MaxOrdinal = delta.MaxOrdinal
		hollowMap.Populated = trimPopulatedOrdinals(hollowMap.Populated, hollowMap.MaxOrdinal)
		if hollowMap.deltaRecords != nil {
			for ordinal := range hollowMap.deltaRecords {
				if ordinal > hollowMap.MaxOrdinal || !isPopulated(hollowMap.Populated, ordinal) {
					delete(hollowMap.deltaRecords, ordinal)
				}
			}
		}
		return nil
	}
	return fmt.Errorf("delta map type %s not found", typeName)
}

func setPopulatedOrdinal(words []uint64, ordinal int32) []uint64 {
	if ordinal < 0 {
		return words
	}
	word := int(ordinal / 64)
	if word >= len(words) {
		next := make([]uint64, word+1)
		copy(next, words)
		words = next
	}
	words[word] |= uint64(1) << uint(ordinal%64)
	return words
}

func clearPopulatedOrdinal(words []uint64, ordinal int32) []uint64 {
	if ordinal < 0 {
		return words
	}
	word := int(ordinal / 64)
	if word >= len(words) {
		return words
	}
	words[word] &^= uint64(1) << uint(ordinal%64)
	return words
}

func trimPopulatedOrdinals(words []uint64, maxOrdinal int32) []uint64 {
	if maxOrdinal < 0 {
		return nil
	}
	neededWords := int(maxOrdinal/64) + 1
	if neededWords <= 0 {
		return nil
	}
	if len(words) < neededWords {
		next := make([]uint64, neededWords)
		copy(next, words)
		words = next
	} else if len(words) > neededWords {
		words = words[:neededWords]
	}
	lastBits := uint((maxOrdinal % 64) + 1)
	if lastBits < 64 {
		mask := (uint64(1) << lastBits) - 1
		words[len(words)-1] &= mask
	}
	return words
}

func populatedFromRecords(records []map[string]any) []uint64 {
	out := make([]uint64, (len(records)+63)/64)
	for ordinal, record := range records {
		if record != nil {
			out[ordinal/64] |= uint64(1) << uint(ordinal%64)
		}
	}
	return out
}

func populatedFromLists(records [][]int32) []uint64 {
	out := make([]uint64, (len(records)+63)/64)
	for ordinal, record := range records {
		if record != nil {
			out[ordinal/64] |= uint64(1) << uint(ordinal%64)
		}
	}
	return out
}

func populatedFromMaps(records [][]MapEntry) []uint64 {
	out := make([]uint64, (len(records)+63)/64)
	for ordinal, record := range records {
		if record != nil {
			out[ordinal/64] |= uint64(1) << uint(ordinal%64)
		}
	}
	return out
}

func populatedAll(count int) []uint64 {
	out := make([]uint64, (count+63)/64)
	for i := 0; i < count; i++ {
		out[i/64] |= uint64(1) << uint(i%64)
	}
	return out
}

func readListShard(r byteReader, isDelta bool) (ListShard, error) {
	maxOrdinal, err := hollowenc.ReadVInt(r)
	if err != nil {
		return ListShard{}, err
	}
	if isDelta {
		if err := discardGapEncoded(r); err != nil {
			return ListShard{}, err
		}
		if err := discardGapEncoded(r); err != nil {
			return ListShard{}, err
		}
	}
	bitsPerPointer, err := hollowenc.ReadVInt(r)
	if err != nil {
		return ListShard{}, err
	}
	bitsPerElement, err := hollowenc.ReadVInt(r)
	if err != nil {
		return ListShard{}, err
	}
	totalElements, err := hollowenc.ReadVLong(r)
	if err != nil {
		return ListShard{}, err
	}
	pointers, err := hollowenc.ReadFixedLengthArray(r)
	if err != nil {
		return ListShard{}, err
	}
	elements, err := hollowenc.ReadFixedLengthArray(r)
	if err != nil {
		return ListShard{}, err
	}
	return ListShard{
		MaxOrdinal:            maxOrdinal,
		BitsPerListPointer:    int(bitsPerPointer),
		BitsPerElement:        int(bitsPerElement),
		TotalNumberOfElements: totalElements,
		ListPointerData:       pointers,
		ElementData:           elements,
	}, nil
}

func readSetShard(r byteReader, isDelta bool) (SetShard, error) {
	maxOrdinal, err := hollowenc.ReadVInt(r)
	if err != nil {
		return SetShard{}, err
	}
	if isDelta {
		if err := discardGapEncoded(r); err != nil {
			return SetShard{}, err
		}
		if err := discardGapEncoded(r); err != nil {
			return SetShard{}, err
		}
	}
	bitsPerPointer, err := hollowenc.ReadVInt(r)
	if err != nil {
		return SetShard{}, err
	}
	bitsPerSize, err := hollowenc.ReadVInt(r)
	if err != nil {
		return SetShard{}, err
	}
	bitsPerElement, err := hollowenc.ReadVInt(r)
	if err != nil {
		return SetShard{}, err
	}
	totalBuckets, err := hollowenc.ReadVLong(r)
	if err != nil {
		return SetShard{}, err
	}
	pointers, err := hollowenc.ReadFixedLengthArray(r)
	if err != nil {
		return SetShard{}, err
	}
	elements, err := hollowenc.ReadFixedLengthArray(r)
	if err != nil {
		return SetShard{}, err
	}
	return SetShard{
		MaxOrdinal:                   maxOrdinal,
		BitsPerSetPointer:            int(bitsPerPointer),
		BitsPerSetSizeValue:          int(bitsPerSize),
		BitsPerFixedLengthSetPortion: int(bitsPerPointer + bitsPerSize),
		BitsPerElement:               int(bitsPerElement),
		EmptyBucketValue:             (uint64(1) << uint(bitsPerElement)) - 1,
		TotalNumberOfBuckets:         totalBuckets,
		SetPointerAndSizeData:        pointers,
		ElementData:                  elements,
	}, nil
}

func readMapShard(r byteReader, isDelta bool) (MapShard, error) {
	maxOrdinal, err := hollowenc.ReadVInt(r)
	if err != nil {
		return MapShard{}, err
	}
	if isDelta {
		if err := discardGapEncoded(r); err != nil {
			return MapShard{}, err
		}
		if err := discardGapEncoded(r); err != nil {
			return MapShard{}, err
		}
	}
	bitsPerPointer, err := hollowenc.ReadVInt(r)
	if err != nil {
		return MapShard{}, err
	}
	bitsPerSize, err := hollowenc.ReadVInt(r)
	if err != nil {
		return MapShard{}, err
	}
	bitsPerKey, err := hollowenc.ReadVInt(r)
	if err != nil {
		return MapShard{}, err
	}
	bitsPerValue, err := hollowenc.ReadVInt(r)
	if err != nil {
		return MapShard{}, err
	}
	totalBuckets, err := hollowenc.ReadVLong(r)
	if err != nil {
		return MapShard{}, err
	}
	pointers, err := hollowenc.ReadFixedLengthArray(r)
	if err != nil {
		return MapShard{}, err
	}
	entries, err := hollowenc.ReadFixedLengthArray(r)
	if err != nil {
		return MapShard{}, err
	}
	return MapShard{
		MaxOrdinal:                   maxOrdinal,
		BitsPerMapPointer:            int(bitsPerPointer),
		BitsPerMapSizeValue:          int(bitsPerSize),
		BitsPerFixedLengthMapPortion: int(bitsPerPointer + bitsPerSize),
		BitsPerKeyElement:            int(bitsPerKey),
		BitsPerValueElement:          int(bitsPerValue),
		BitsPerMapEntry:              int(bitsPerKey + bitsPerValue),
		EmptyBucketKeyValue:          (uint64(1) << uint(bitsPerKey)) - 1,
		TotalNumberOfBuckets:         totalBuckets,
		MapPointerAndSizeData:        pointers,
		EntryData:                    entries,
	}, nil
}

func discardSnapshotPayload(r byteReader, s schema.Schema, numShards int32) error {
	var err error
	switch s.Kind {
	case schema.ObjectKind:
		err = discardObject(r, s, numShards, false)
	case schema.ListKind:
		err = discardList(r, numShards, false)
	case schema.SetKind:
		err = discardSet(r, numShards, false)
	case schema.MapKind:
		err = discardMap(r, numShards, false)
	default:
		return fmt.Errorf("unsupported schema kind %s", s.Kind)
	}
	if err != nil {
		return err
	}
	return discardPopulatedOrdinals(r)
}

func discardDeltaPayload(r byteReader, s schema.Schema, numShards int32) error {
	switch s.Kind {
	case schema.ObjectKind:
		return discardObject(r, s, numShards, true)
	case schema.ListKind:
		return discardList(r, numShards, true)
	case schema.SetKind:
		return discardSet(r, numShards, true)
	case schema.MapKind:
		return discardMap(r, numShards, true)
	default:
		return fmt.Errorf("unsupported schema kind %s", s.Kind)
	}
}

func discardObject(r byteReader, s schema.Schema, numShards int32, isDelta bool) error {
	if numShards > 1 {
		if _, err := hollowenc.ReadVInt(r); err != nil {
			return err
		}
	}
	for i := int32(0); i < numShards; i++ {
		if _, err := hollowenc.ReadVInt(r); err != nil {
			return err
		}
		if isDelta {
			if err := discardGapEncoded(r); err != nil {
				return err
			}
			if err := discardGapEncoded(r); err != nil {
				return err
			}
		}
		for range s.Fields {
			if _, err := hollowenc.ReadVInt(r); err != nil {
				return err
			}
		}
		if err := discardFixedLengthData(r); err != nil {
			return err
		}
		for range s.Fields {
			if err := discardVarLengthData(r); err != nil {
				return err
			}
		}
	}
	return nil
}

func discardList(r byteReader, numShards int32, isDelta bool) error {
	if numShards > 1 {
		if _, err := hollowenc.ReadVInt(r); err != nil {
			return err
		}
	}
	for i := int32(0); i < numShards; i++ {
		if _, err := hollowenc.ReadVInt(r); err != nil {
			return err
		}
		if isDelta {
			if err := discardGapEncoded(r); err != nil {
				return err
			}
			if err := discardGapEncoded(r); err != nil {
				return err
			}
		}
		if _, err := hollowenc.ReadVInt(r); err != nil {
			return err
		}
		if _, err := hollowenc.ReadVInt(r); err != nil {
			return err
		}
		if _, err := hollowenc.ReadVLong(r); err != nil {
			return err
		}
		if err := discardFixedLengthData(r); err != nil {
			return err
		}
		if err := discardFixedLengthData(r); err != nil {
			return err
		}
	}
	return nil
}

func discardSet(r byteReader, numShards int32, isDelta bool) error {
	if numShards > 1 {
		if _, err := hollowenc.ReadVInt(r); err != nil {
			return err
		}
	}
	for i := int32(0); i < numShards; i++ {
		if _, err := hollowenc.ReadVInt(r); err != nil {
			return err
		}
		if isDelta {
			if err := discardGapEncoded(r); err != nil {
				return err
			}
			if err := discardGapEncoded(r); err != nil {
				return err
			}
		}
		for j := 0; j < 3; j++ {
			if _, err := hollowenc.ReadVInt(r); err != nil {
				return err
			}
		}
		if _, err := hollowenc.ReadVLong(r); err != nil {
			return err
		}
		if err := discardFixedLengthData(r); err != nil {
			return err
		}
		if err := discardFixedLengthData(r); err != nil {
			return err
		}
	}
	return nil
}

func discardMap(r byteReader, numShards int32, isDelta bool) error {
	if numShards > 1 {
		if _, err := hollowenc.ReadVInt(r); err != nil {
			return err
		}
	}
	for i := int32(0); i < numShards; i++ {
		if _, err := hollowenc.ReadVInt(r); err != nil {
			return err
		}
		if isDelta {
			if err := discardGapEncoded(r); err != nil {
				return err
			}
			if err := discardGapEncoded(r); err != nil {
				return err
			}
		}
		for j := 0; j < 4; j++ {
			if _, err := hollowenc.ReadVInt(r); err != nil {
				return err
			}
		}
		if _, err := hollowenc.ReadVLong(r); err != nil {
			return err
		}
		if err := discardFixedLengthData(r); err != nil {
			return err
		}
		if err := discardFixedLengthData(r); err != nil {
			return err
		}
	}
	return nil
}

func discardFixedLengthData(r byteReader) error {
	numLongs, err := hollowenc.ReadVLong(r)
	if err != nil {
		return err
	}
	if numLongs < 0 {
		return fmt.Errorf("negative fixed-length long count %d", numLongs)
	}
	return skip(r, numLongs*8)
}

func discardVarLengthData(r byteReader) error {
	numBytes, err := hollowenc.ReadVLong(r)
	if err != nil {
		return err
	}
	if numBytes < 0 {
		return fmt.Errorf("negative variable-length byte count %d", numBytes)
	}
	return skip(r, numBytes)
}

func readVarLengthBytes(r byteReader) ([]byte, error) {
	numBytes, err := hollowenc.ReadVLong(r)
	if err != nil {
		return nil, err
	}
	if numBytes < 0 {
		return nil, fmt.Errorf("negative variable-length byte count %d", numBytes)
	}
	data := make([]byte, numBytes)
	_, err = io.ReadFull(r, data)
	return data, err
}

func discardGapEncoded(r byteReader) error {
	numBytes, err := hollowenc.ReadVLong(r)
	if err != nil {
		return err
	}
	if numBytes < 0 {
		return fmt.Errorf("negative gap-encoded byte count %d", numBytes)
	}
	return skip(r, numBytes)
}

func discardPopulatedOrdinals(r byteReader) error {
	_, err := readPopulatedOrdinals(r)
	return err
}

func readPopulatedOrdinals(r byteReader) ([]uint64, error) {
	var buf [4]byte
	if _, err := io.ReadFull(r, buf[:]); err != nil {
		return nil, err
	}
	numLongs := int64(uint32(buf[0])<<24 | uint32(buf[1])<<16 | uint32(buf[2])<<8 | uint32(buf[3]))
	out := make([]uint64, numLongs)
	for i := range out {
		var word [8]byte
		if _, err := io.ReadFull(r, word[:]); err != nil {
			return nil, err
		}
		out[i] = uint64(word[0])<<56 | uint64(word[1])<<48 | uint64(word[2])<<40 | uint64(word[3])<<32 |
			uint64(word[4])<<24 | uint64(word[5])<<16 | uint64(word[6])<<8 | uint64(word[7])
	}
	return out, nil
}

func skip(r io.Reader, n int64) error {
	if n == 0 {
		return nil
	}
	_, err := io.CopyN(io.Discard, r, n)
	return err
}

func skipForwardCompatibilityBytes(r byteReader) error {
	n, err := hollowenc.ReadVInt(r)
	if err != nil {
		return err
	}
	if n < 0 {
		return fmt.Errorf("negative forward-compatible byte count %d", n)
	}
	return skip(r, int64(n))
}

type byteReader interface {
	io.Reader
	io.ByteReader
}

func ensureByteReader(r io.Reader) byteReader {
	if br, ok := r.(io.ByteReader); ok {
		return struct {
			io.Reader
			io.ByteReader
		}{Reader: r, ByteReader: br}
	}
	return bufio.NewReader(r)
}

func decodeZigZagInt(v uint32) int32 {
	return int32((v >> 1) ^ uint32(-int32(v&1)))
}

func decodeZigZagLong(v uint64) int64 {
	return int64((v >> 1) ^ uint64(-int64(v&1)))
}

func decodeHollowString(data []byte) (string, bool) {
	ascii := true
	for _, b := range data {
		if b&0x80 != 0 {
			ascii = false
			break
		}
	}
	if ascii {
		return string(data), true
	}

	units := make([]uint16, 0, len(data))
	for idx := 0; idx < len(data); {
		value := uint32(0)
		segments := 0
		for {
			if idx >= len(data) {
				return "", false
			}
			b := data[idx]
			idx++
			segments++
			if segments > 5 {
				return "", false
			}
			value = (value << 7) | uint32(b&0x7f)
			if b&0x80 == 0 {
				break
			}
		}
		if value > math.MaxUint16 {
			return "", false
		}
		units = append(units, uint16(value))
	}
	return string(utf16.Decode(units)), true
}

func leadingZeros32(v uint32) int {
	if v == 0 {
		return 32
	}
	n := 0
	for v&(1<<31) == 0 {
		n++
		v <<= 1
	}
	return n
}
