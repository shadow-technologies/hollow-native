package index

import (
	"fmt"
	"sort"
	"sync"

	"github.com/shadow-technologies/hollow-native/go/read"
)

type UniqueKey struct {
	typeName       string
	engine         read.Engine
	typ            read.TypeState
	fields         []string
	fieldPathParts [][]string
	fastKind       scalarKeyKind
	fastField      string
	fastFieldIdx   int
	denseIntBase   int64
	denseIntValues []int32
	fastInt        map[int64]int32
	fastString     map[string]int32
	fastBool       map[bool]int32
	fastFloat      map[uint32]int32
	fastDouble     map[uint64]int32
	ordinal        map[string]int32

	mu                sync.RWMutex
	lifecycleMu       sync.Mutex
	lifecycleConsumer refreshTransitionRegistrar
	lifecycleListener *uniqueKeyLifecycleListener
	lifecycleErr      error
}

// DuplicateKeyInfo describes one duplicate key and how many records share it.
type DuplicateKeyInfo struct {
	Key   []any
	Count int64
}

func NewUniqueKey(engine read.Engine, typeName string, fields ...string) (*UniqueKey, error) {
	typ, ok := engine.Type(typeName)
	if !ok || typ.Object == nil {
		return nil, fmt.Errorf("object type %s not found", typeName)
	}
	fieldPathParts := make([][]string, len(fields))
	for idx, field := range fields {
		fieldPathParts[idx] = splitPath(field)
	}
	var (
		fastKind     scalarKeyKind
		fastField    string
		fastFieldIdx int
		canFastPath  bool
	)
	if len(fields) == 1 {
		fastKind, fastField, fastFieldIdx, canFastPath = scalarKeyKindForPath(typ, fields[0])
	}
	idx := &UniqueKey{
		typeName:       typeName,
		engine:         engine,
		typ:            typ,
		fields:         append([]string(nil), fields...),
		fieldPathParts: fieldPathParts,
	}
	recordCap := int(typ.Object.MaxOrdinal) + 1
	if recordCap < 0 {
		recordCap = 0
	}
	if canFastPath {
		idx.fastKind = fastKind
		idx.fastField = fastField
		idx.fastFieldIdx = fastFieldIdx
		switch fastKind {
		case scalarKeyInt, scalarKeyLong, scalarKeyRef:
			mode, _ := intFieldModeForScalar(fastKind)
			base, denseValues, dense := typ.Object.IntFieldDenseUnique(fastFieldIdx, mode)
			if dense {
				idx.denseIntBase = base
				idx.denseIntValues = denseValues
				return idx, nil
			}
			idx.fastInt = typ.Object.IntFieldUniqueMap(fastFieldIdx, mode)
			return idx, nil
		case scalarKeyString:
			idx.fastString = make(map[string]int32, recordCap)
		case scalarKeyBool:
			idx.fastBool = make(map[bool]int32, recordCap)
		case scalarKeyFloat:
			idx.fastFloat = make(map[uint32]int32, recordCap)
		case scalarKeyDouble:
			idx.fastDouble = make(map[uint64]int32, recordCap)
		}
		forEachObjectOrdinal(typ.Object, func(ordinal int32) {
			switch idx.fastKind {
			case scalarKeyString:
				key, ok := scalarStringObjectValueByIndex(typ.Object, ordinal, idx.fastFieldIdx)
				if ok {
					idx.fastString[key] = ordinal
				}
			case scalarKeyBool:
				key, ok := scalarBoolObjectValueByIndex(typ.Object, ordinal, idx.fastFieldIdx)
				if ok {
					idx.fastBool[key] = ordinal
				}
			case scalarKeyFloat:
				key, ok := scalarFloatObjectValueByIndex(typ.Object, ordinal, idx.fastFieldIdx)
				if ok {
					idx.fastFloat[key] = ordinal
				}
			case scalarKeyDouble:
				key, ok := scalarDoubleObjectValueByIndex(typ.Object, ordinal, idx.fastFieldIdx)
				if ok {
					idx.fastDouble[key] = ordinal
				}
			}
		})
		return idx, nil
	}
	idx.ordinal = make(map[string]int32, recordCap)
	forEachObjectOrdinal(typ.Object, func(ordinal int32) {
		key, ok := idx.keyForOrdinal(ordinal)
		if ok {
			idx.ordinal[key] = ordinal
		}
	})
	return idx, nil
}

func (i *UniqueKey) Find(values ...any) (int32, bool) {
	i.mu.RLock()
	defer i.mu.RUnlock()
	if len(values) != len(i.fields) {
		return -1, false
	}
	if i.fastKind != scalarKeyNone {
		switch i.fastKind {
		case scalarKeyInt, scalarKeyLong, scalarKeyRef:
			key, ok := scalarIntLookupValue(values[0])
			if !ok {
				return -1, false
			}
			if i.denseIntValues != nil {
				offset := key - i.denseIntBase
				if offset < 0 || offset >= int64(len(i.denseIntValues)) {
					return -1, false
				}
				ordinal := i.denseIntValues[int(offset)]
				if ordinal < 0 {
					return -1, false
				}
				return ordinal, true
			}
			ordinal, ok := i.fastInt[key]
			return ordinal, ok
		case scalarKeyString:
			key, ok := scalarStringLookupValue(values[0])
			if !ok {
				return -1, false
			}
			ordinal, ok := i.fastString[key]
			return ordinal, ok
		case scalarKeyBool:
			key, ok := scalarBoolLookupValue(values[0])
			if !ok {
				return -1, false
			}
			ordinal, ok := i.fastBool[key]
			return ordinal, ok
		case scalarKeyFloat:
			key, ok := scalarFloatLookupValue(values[0])
			if !ok {
				return -1, false
			}
			ordinal, ok := i.fastFloat[key]
			return ordinal, ok
		case scalarKeyDouble:
			key, ok := scalarDoubleLookupValue(values[0])
			if !ok {
				return -1, false
			}
			ordinal, ok := i.fastDouble[key]
			return ordinal, ok
		default:
			return -1, false
		}
	}
	ordinal, ok := i.ordinal[keyFromValues(values)]
	return ordinal, ok
}

// TypeName returns the indexed object type name.
func (i *UniqueKey) TypeName() string {
	i.mu.RLock()
	defer i.mu.RUnlock()
	return i.typeName
}

// Fields returns indexed field paths.
func (i *UniqueKey) Fields() []string {
	i.mu.RLock()
	defer i.mu.RUnlock()
	return append([]string(nil), i.fields...)
}

// ContainsDuplicates reports whether any key maps to multiple ordinals.
func (i *UniqueKey) ContainsDuplicates() bool {
	return len(i.DuplicateKeys(1)) > 0
}

// DuplicateKeys returns keys mapped by multiple ordinals.
//
// If maxKeys is <= 0, all duplicate keys are returned.
func (i *UniqueKey) DuplicateKeys(maxKeys int) []DuplicateKeyInfo {
	i.mu.RLock()
	defer i.mu.RUnlock()
	type dupStat struct {
		count int64
		key   []any
	}
	stats := make(map[string]*dupStat)
	forEachObjectOrdinal(i.typ.Object, func(ordinal int32) {
		keyID, keyValues, ok := i.keyForOrdinalWithValues(ordinal)
		if !ok {
			return
		}
		stat, exists := stats[keyID]
		if !exists {
			stats[keyID] = &dupStat{
				count: 1,
				key:   append([]any(nil), keyValues...),
			}
			return
		}
		stat.count++
	})
	ids := make([]string, 0, len(stats))
	for keyID, stat := range stats {
		if stat.count > 1 {
			ids = append(ids, keyID)
		}
	}
	sort.Strings(ids)
	if maxKeys > 0 && len(ids) > maxKeys {
		ids = ids[:maxKeys]
	}
	out := make([]DuplicateKeyInfo, 0, len(ids))
	for _, keyID := range ids {
		stat := stats[keyID]
		out = append(out, DuplicateKeyInfo{
			Key:   append([]any(nil), stat.key...),
			Count: stat.count,
		})
	}
	return out
}

// RecordKey returns resolved key field values for one ordinal.
func (i *UniqueKey) RecordKey(ordinal int32) ([]any, bool) {
	i.mu.RLock()
	defer i.mu.RUnlock()
	_, key, ok := i.keyForOrdinalWithValues(ordinal)
	if !ok {
		return nil, false
	}
	return key, true
}

// ApproxHeapFootprintInBytes returns an approximate heap footprint.
func (i *UniqueKey) ApproxHeapFootprintInBytes() int64 {
	i.mu.RLock()
	defer i.mu.RUnlock()
	var size int64
	size += int64(len(i.typeName))
	for _, field := range i.fields {
		size += int64(len(field))
	}
	size += int64(len(i.fastInt)) * 24
	size += int64(len(i.fastString)) * 16
	for key := range i.fastString {
		size += int64(len(key))
	}
	size += int64(len(i.fastBool)) * 16
	size += int64(len(i.fastFloat)) * 16
	size += int64(len(i.fastDouble)) * 16
	size += int64(len(i.ordinal)) * 24
	for key := range i.ordinal {
		size += int64(len(key))
	}
	size += int64(len(i.denseIntValues)) * 4
	return size
}

// ListenForDeltaUpdates keeps the index current across consumer refreshes.
func (i *UniqueKey) ListenForDeltaUpdates(c refreshTransitionRegistrar) error {
	if c == nil {
		return fmt.Errorf("consumer is nil")
	}
	i.lifecycleMu.Lock()
	defer i.lifecycleMu.Unlock()
	if sameRegistrar(i.lifecycleConsumer, c) && i.lifecycleListener != nil {
		return nil
	}
	if i.lifecycleConsumer != nil && i.lifecycleListener != nil {
		i.lifecycleConsumer.RemoveRefreshTransitionListener(i.lifecycleListener)
	}
	listener := &uniqueKeyLifecycleListener{index: i}
	c.AddRefreshTransitionListener(listener)
	i.lifecycleConsumer = c
	i.lifecycleListener = listener
	i.lifecycleErr = nil
	return nil
}

// DetachFromDeltaUpdates stops automatic consumer refresh tracking.
func (i *UniqueKey) DetachFromDeltaUpdates() {
	i.lifecycleMu.Lock()
	defer i.lifecycleMu.Unlock()
	if i.lifecycleConsumer != nil && i.lifecycleListener != nil {
		i.lifecycleConsumer.RemoveRefreshTransitionListener(i.lifecycleListener)
	}
	i.lifecycleConsumer = nil
	i.lifecycleListener = nil
	i.lifecycleErr = nil
}

// LifecycleError returns the most recent lifecycle rebuild error.
func (i *UniqueKey) LifecycleError() error {
	i.lifecycleMu.Lock()
	defer i.lifecycleMu.Unlock()
	return i.lifecycleErr
}

func (i *UniqueKey) rebuild(engine read.Engine) {
	i.mu.RLock()
	typeName := i.typeName
	fields := append([]string(nil), i.fields...)
	i.mu.RUnlock()
	next, err := NewUniqueKey(engine, typeName, fields...)
	i.lifecycleMu.Lock()
	defer i.lifecycleMu.Unlock()
	if err != nil {
		i.lifecycleErr = err
		return
	}
	i.mu.Lock()
	i.typeName = next.typeName
	i.engine = next.engine
	i.typ = next.typ
	i.fields = next.fields
	i.fieldPathParts = next.fieldPathParts
	i.fastKind = next.fastKind
	i.fastField = next.fastField
	i.fastFieldIdx = next.fastFieldIdx
	i.denseIntBase = next.denseIntBase
	i.denseIntValues = next.denseIntValues
	i.fastInt = next.fastInt
	i.fastString = next.fastString
	i.fastBool = next.fastBool
	i.fastFloat = next.fastFloat
	i.fastDouble = next.fastDouble
	i.ordinal = next.ordinal
	i.mu.Unlock()
	i.lifecycleErr = nil
}

type uniqueKeyLifecycleListener struct {
	index *UniqueKey
}

func (l *uniqueKeyLifecycleListener) BlobLoaded(string, int64, int64) {}

func (l *uniqueKeyLifecycleListener) SnapshotApplied(_ int64, engine read.Engine) {
	l.index.rebuild(engine)
}

func (l *uniqueKeyLifecycleListener) DeltaApplied(_, _ int64, engine read.Engine) {
	l.index.rebuild(engine)
}

func (i *UniqueKey) keyForOrdinal(ordinal int32) (string, bool) {
	key, _, ok := i.keyForOrdinalWithValues(ordinal)
	return key, ok
}

func (i *UniqueKey) keyForOrdinalWithValues(ordinal int32) (string, []any, bool) {
	if ordinal < 0 || i.typ.Object == nil || ordinal > i.typ.Object.MaxOrdinal {
		return "", nil, false
	}
	if !isPopulatedOrdinal(i.typ.Object.Populated, ordinal) {
		return "", nil, false
	}
	parts := make([]string, len(i.fieldPathParts))
	values := make([]any, len(i.fieldPathParts))
	for idx, path := range i.fieldPathParts {
		fieldValues, ok := resolveFieldPathValues(i.engine, i.typ, ordinal, path)
		if !ok || len(fieldValues) != 1 {
			return "", nil, false
		}
		values[idx] = fieldValues[0]
		parts[idx] = keyPart(fieldValues[0])
	}
	return keyFromParts(parts), values, true
}
