package index

import (
	"fmt"
	"sync"

	"github.com/shadow-technologies/hollow-native/go/read"
)

type HashIndex struct {
	typeName       string
	typ            read.TypeState
	queryPaths     []string
	queryPathParts [][]string
	selectPath     string
	selectPathPart []string
	fastKind       scalarKeyKind
	fastField      string
	fastFieldIdx   int
	fastIntBucket  map[int64]int32
	fastIntMatches [][]int32
	fastString     map[string][]int32
	fastBool       map[bool][]int32
	fastFloat      map[uint32][]int32
	fastDouble     map[uint64][]int32
	matches        map[string][]any
	ordinalMatches map[string][]int32

	mu                sync.RWMutex
	lifecycleMu       sync.Mutex
	lifecycleConsumer refreshTransitionRegistrar
	lifecycleListener *hashIndexLifecycleListener
	lifecycleErr      error
}

func NewHashIndex(engine read.Engine, typeName, selectPath string, queryPaths ...string) (*HashIndex, error) {
	typ, ok := engine.Type(typeName)
	if !ok || typ.Object == nil {
		return nil, fmt.Errorf("object type %s not found", typeName)
	}
	if len(queryPaths) == 0 {
		return nil, fmt.Errorf("at least one query field path is required")
	}
	queryPathParts := make([][]string, len(queryPaths))
	for idx, path := range queryPaths {
		queryPathParts[idx] = splitPath(path)
	}
	idx := &HashIndex{
		typeName:       typeName,
		typ:            typ,
		queryPaths:     append([]string(nil), queryPaths...),
		queryPathParts: queryPathParts,
		selectPath:     selectPath,
	}
	recordCap := int(typ.Object.MaxOrdinal) + 1
	if recordCap < 0 {
		recordCap = 0
	}
	if selectPath == "" && len(queryPaths) == 1 {
		fastKind, fastField, fastFieldIdx, ok := scalarKeyKindForPath(typ, queryPaths[0])
		if ok {
			idx.fastKind = fastKind
			idx.fastField = fastField
			idx.fastFieldIdx = fastFieldIdx
			switch fastKind {
			case scalarKeyInt, scalarKeyLong, scalarKeyRef:
				mode, _ := intFieldModeForScalar(fastKind)
				idx.fastIntBucket, idx.fastIntMatches = typ.Object.IntFieldMatches(fastFieldIdx, mode)
			case scalarKeyString:
				idx.fastString = buildFastMatchesFromObject(typ.Object, func(ordinal int32) (string, bool) {
					return scalarStringObjectValue(typ.Object, ordinal, fastField)
				})
			case scalarKeyBool:
				idx.fastBool = buildFastMatchesFromObject(typ.Object, func(ordinal int32) (bool, bool) {
					return scalarBoolObjectValue(typ.Object, ordinal, fastField)
				})
			case scalarKeyFloat:
				idx.fastFloat = buildFastMatchesFromObject(typ.Object, func(ordinal int32) (uint32, bool) {
					return scalarFloatObjectValue(typ.Object, ordinal, fastField)
				})
			case scalarKeyDouble:
				idx.fastDouble = buildFastMatchesFromObject(typ.Object, func(ordinal int32) (uint64, bool) {
					return scalarDoubleObjectValue(typ.Object, ordinal, fastField)
				})
			}
			return idx, nil
		}
	}
	if selectPath == "" {
		idx.ordinalMatches = make(map[string][]int32, recordCap)
	} else {
		idx.selectPathPart = splitPath(selectPath)
		idx.matches = make(map[string][]any, recordCap)
	}
	forEachObjectOrdinal(typ.Object, func(ordinal int32) {
		keys, ok := fieldKeys(engine, typ, ordinal, idx.queryPathParts)
		if !ok || len(keys) == 0 {
			return
		}
		if selectPath == "" {
			for _, key := range keys {
				idx.ordinalMatches[key] = append(idx.ordinalMatches[key], ordinal)
			}
			return
		}
		values, ok := resolveFieldPathValues(engine, typ, ordinal, idx.selectPathPart)
		if !ok || len(values) == 0 {
			return
		}
		for _, key := range keys {
			idx.matches[key] = append(idx.matches[key], values...)
		}
	})
	return idx, nil
}

func (i *HashIndex) Find(values ...any) []any {
	i.mu.RLock()
	defer i.mu.RUnlock()
	if len(values) != len(i.queryPaths) {
		return nil
	}
	if i.fastKind != scalarKeyNone {
		matches := i.fastFindMatches(values[0])
		if len(matches) == 0 {
			return nil
		}
		out := make([]any, len(matches))
		for idx, match := range matches {
			out[idx] = match
		}
		return out
	}
	key := keyFromValues(values)
	if i.selectPath == "" {
		matches := i.ordinalMatches[key]
		out := make([]any, len(matches))
		for idx, match := range matches {
			out[idx] = match
		}
		return out
	}
	matches := i.matches[key]
	out := make([]any, len(matches))
	copy(out, matches)
	return out
}

func (i *HashIndex) FindOrdinals(values ...any) []int32 {
	i.mu.RLock()
	defer i.mu.RUnlock()
	if len(values) != len(i.queryPaths) {
		return nil
	}
	if i.fastKind != scalarKeyNone {
		matches := i.fastFindMatches(values[0])
		if len(matches) == 0 {
			return nil
		}
		out := make([]int32, len(matches))
		copy(out, matches)
		return out
	}
	key := keyFromValues(values)
	if i.selectPath == "" {
		matches := i.ordinalMatches[key]
		out := make([]int32, len(matches))
		copy(out, matches)
		return out
	}
	matches := i.matches[key]
	out := make([]int32, 0, len(matches))
	for _, match := range matches {
		ordinal, ok := match.(int32)
		if ok {
			out = append(out, ordinal)
		}
	}
	return out
}

// FindOrdinalsView returns a read-only view of matching ordinals without copying.
// Callers must treat the returned slice as immutable.
func (i *HashIndex) FindOrdinalsView(values ...any) []int32 {
	i.mu.RLock()
	defer i.mu.RUnlock()
	if len(values) != len(i.queryPaths) {
		return nil
	}
	if i.fastKind != scalarKeyNone {
		return i.fastFindMatches(values[0])
	}
	if i.selectPath != "" {
		return i.FindOrdinals(values...)
	}
	return i.ordinalMatches[keyFromValues(values)]
}

func (i *HashIndex) fastFindMatches(value any) []int32 {
	switch i.fastKind {
	case scalarKeyInt, scalarKeyLong, scalarKeyRef:
		key, ok := scalarIntLookupValue(value)
		if !ok {
			return nil
		}
		bucket, ok := i.fastIntBucket[key]
		if !ok {
			return nil
		}
		return i.fastIntMatches[int(bucket)]
	case scalarKeyString:
		key, ok := scalarStringLookupValue(value)
		if !ok {
			return nil
		}
		return i.fastString[key]
	case scalarKeyBool:
		key, ok := scalarBoolLookupValue(value)
		if !ok {
			return nil
		}
		return i.fastBool[key]
	case scalarKeyFloat:
		key, ok := scalarFloatLookupValue(value)
		if !ok {
			return nil
		}
		return i.fastFloat[key]
	case scalarKeyDouble:
		key, ok := scalarDoubleLookupValue(value)
		if !ok {
			return nil
		}
		return i.fastDouble[key]
	default:
		return nil
	}
}

// TypeName returns the indexed object type name.
func (i *HashIndex) TypeName() string {
	i.mu.RLock()
	defer i.mu.RUnlock()
	return i.typeName
}

// SelectPath returns the configured select path.
func (i *HashIndex) SelectPath() string {
	i.mu.RLock()
	defer i.mu.RUnlock()
	return i.selectPath
}

// QueryPaths returns configured match field paths.
func (i *HashIndex) QueryPaths() []string {
	i.mu.RLock()
	defer i.mu.RUnlock()
	return append([]string(nil), i.queryPaths...)
}

// ApproxHeapFootprintInBytes returns an approximate heap footprint.
func (i *HashIndex) ApproxHeapFootprintInBytes() int64 {
	i.mu.RLock()
	defer i.mu.RUnlock()
	var size int64
	size += int64(len(i.typeName) + len(i.selectPath))
	for _, path := range i.queryPaths {
		size += int64(len(path))
	}
	size += int64(len(i.fastIntBucket)) * 24
	for _, ordinals := range i.fastIntMatches {
		size += int64(len(ordinals)) * 4
	}
	size += int64(len(i.fastString)) * 16
	for key, ordinals := range i.fastString {
		size += int64(len(key))
		size += int64(len(ordinals)) * 4
	}
	size += int64(len(i.fastBool)) * 16
	for _, ordinals := range i.fastBool {
		size += int64(len(ordinals)) * 4
	}
	size += int64(len(i.fastFloat)) * 16
	for _, ordinals := range i.fastFloat {
		size += int64(len(ordinals)) * 4
	}
	size += int64(len(i.fastDouble)) * 16
	for _, ordinals := range i.fastDouble {
		size += int64(len(ordinals)) * 4
	}
	size += int64(len(i.ordinalMatches)) * 24
	for key, ordinals := range i.ordinalMatches {
		size += int64(len(key))
		size += int64(len(ordinals)) * 4
	}
	size += int64(len(i.matches)) * 24
	for key, values := range i.matches {
		size += int64(len(key))
		size += int64(len(values)) * 16
	}
	return size
}

// ListenForDeltaUpdates keeps the index in sync with consumer refreshes.
// Snapshot and delta refreshes both trigger an in-place rebuild.
func (i *HashIndex) ListenForDeltaUpdates(c refreshTransitionRegistrar) error {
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
	listener := &hashIndexLifecycleListener{index: i}
	c.AddRefreshTransitionListener(listener)
	i.lifecycleConsumer = c
	i.lifecycleListener = listener
	i.lifecycleErr = nil
	return nil
}

// DetachFromDeltaUpdates stops consumer-driven lifecycle refreshes.
func (i *HashIndex) DetachFromDeltaUpdates() {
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
func (i *HashIndex) LifecycleError() error {
	i.lifecycleMu.Lock()
	defer i.lifecycleMu.Unlock()
	return i.lifecycleErr
}

func (i *HashIndex) rebuild(engine read.Engine) {
	i.mu.RLock()
	typeName := i.typeName
	selectPath := i.selectPath
	queryPaths := append([]string(nil), i.queryPaths...)
	i.mu.RUnlock()
	next, err := NewHashIndex(engine, typeName, selectPath, queryPaths...)
	i.lifecycleMu.Lock()
	defer i.lifecycleMu.Unlock()
	if err != nil {
		i.lifecycleErr = err
		return
	}
	i.mu.Lock()
	i.typeName = next.typeName
	i.typ = next.typ
	i.queryPaths = next.queryPaths
	i.queryPathParts = next.queryPathParts
	i.selectPath = next.selectPath
	i.selectPathPart = next.selectPathPart
	i.fastKind = next.fastKind
	i.fastField = next.fastField
	i.fastFieldIdx = next.fastFieldIdx
	i.fastIntBucket = next.fastIntBucket
	i.fastIntMatches = next.fastIntMatches
	i.fastString = next.fastString
	i.fastBool = next.fastBool
	i.fastFloat = next.fastFloat
	i.fastDouble = next.fastDouble
	i.matches = next.matches
	i.ordinalMatches = next.ordinalMatches
	i.mu.Unlock()
	i.lifecycleErr = nil
}

type hashIndexLifecycleListener struct {
	index *HashIndex
}

func (l *hashIndexLifecycleListener) BlobLoaded(string, int64, int64) {}

func (l *hashIndexLifecycleListener) SnapshotApplied(_ int64, engine read.Engine) {
	l.index.rebuild(engine)
}

func (l *hashIndexLifecycleListener) DeltaApplied(_, _ int64, engine read.Engine) {
	l.index.rebuild(engine)
}

func buildFastMatchesFromObject[K comparable](state *read.ObjectState, readKey func(ordinal int32) (K, bool)) map[K][]int32 {
	counts := make(map[K]int)
	forEachObjectOrdinal(state, func(ordinal int32) {
		key, ok := readKey(ordinal)
		if !ok {
			return
		}
		counts[key]++
	})
	matches := make(map[K][]int32, len(counts))
	for key, count := range counts {
		matches[key] = make([]int32, 0, count)
	}
	forEachObjectOrdinal(state, func(ordinal int32) {
		key, ok := readKey(ordinal)
		if !ok {
			return
		}
		matches[key] = append(matches[key], ordinal)
	})
	return matches
}

func fieldKeys(engine read.Engine, typ read.TypeState, ordinal int32, fieldPaths [][]string) ([]string, bool) {
	if len(fieldPaths) == 0 {
		return nil, false
	}
	if len(fieldPaths) == 1 {
		values, ok := resolveFieldPathValues(engine, typ, ordinal, fieldPaths[0])
		if !ok || len(values) == 0 {
			return nil, false
		}
		keys := make([]string, len(values))
		for idx, value := range values {
			keys[idx] = keyPart(value)
		}
		return keys, true
	}
	valueSets := make([][]any, len(fieldPaths))
	for idx, fieldPath := range fieldPaths {
		values, ok := resolveFieldPathValues(engine, typ, ordinal, fieldPath)
		if !ok || len(values) == 0 {
			return nil, false
		}
		valueSets[idx] = values
	}
	combos := []string{""}
	for _, valueSet := range valueSets {
		next := make([]string, 0, len(combos)*len(valueSet))
		for _, prefix := range combos {
			for _, value := range valueSet {
				part := keyPart(value)
				if prefix == "" {
					next = append(next, part)
					continue
				}
				next = append(next, prefix+keySeparator+part)
			}
		}
		combos = next
	}
	if len(combos) == 0 {
		return nil, false
	}
	return combos, true
}
