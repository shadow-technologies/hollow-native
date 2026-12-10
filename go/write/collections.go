// SPDX-License-Identifier: Apache-2.0

package write

import (
	"cmp"
	"fmt"
	"slices"
	"sync"

	hollowenc "github.com/shadow-technologies/hollow-native/go/internal/encoding"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// Ref is the ordinal of a record, as list and set elements and map keys and
// values.
type Ref int32

// MapEntry is one entry of a map record.
type MapEntry struct {
	Key   Ref // ordinal of the key record, of the map's key type
	Value Ref // ordinal of the value record, of the map's value type
}

// collectionScratch is reused across collection adds to avoid allocating.
type collectionScratch struct {
	buf     []byte
	refs    []Ref
	entries []MapEntry
}

var scratchPool = sync.Pool{New: func() any { return new(collectionScratch) }}

// AddList adds a list record of the given element ordinals, in order, and
// returns its ordinal.
func (e *Engine) AddList(typeName string, elements []Ref) (int32, error) {
	return e.addList(typeName, elements, e.phase.Load())
}

// addList is AddList for an add that started in the given phase of the
// engine's cycle (see typeState.addIn).
func (e *Engine) addList(typeName string, elements []Ref, phase uint64) (int32, error) {
	ts, err := e.collectionType(typeName, schema.ListKind)
	if err != nil {
		return -1, err
	}
	s := scratchPool.Get().(*collectionScratch)
	defer scratchPool.Put(s)
	b := appendVarInt(s.buf[:0], int32(len(elements)))
	for _, el := range elements {
		if el < 0 {
			return -1, fmt.Errorf("list %s: negative element ordinal %d", typeName, el)
		}
		b = appendVarInt(b, int32(el))
	}
	s.buf = b
	return ts.addIn(b, phase)
}

// AddSet adds a set record of the given element ordinals and returns its
// ordinal. The order of elements does not matter; an element given twice is
// stored twice, as in Java's HollowSetWriteRecord.
func (e *Engine) AddSet(typeName string, elements []Ref) (int32, error) {
	return e.addSet(typeName, elements, e.phase.Load())
}

// addSet is AddSet for an add that started in the given phase of the
// engine's cycle (see typeState.addIn).
func (e *Engine) addSet(typeName string, elements []Ref, phase uint64) (int32, error) {
	ts, err := e.collectionType(typeName, schema.SetKind)
	if err != nil {
		return -1, err
	}
	s := scratchPool.Get().(*collectionScratch)
	defer scratchPool.Put(s)
	for _, el := range elements {
		if el < 0 {
			return -1, fmt.Errorf("set %s: negative element ordinal %d", typeName, el)
		}
	}
	s.refs = append(s.refs[:0], elements...)
	s.buf = appendSetRecord(s.buf[:0], s.refs)
	return ts.addIn(s.buf, phase)
}

// AddMap adds a map record and returns its ordinal. The order of entries
// does not matter.
func (e *Engine) AddMap(typeName string, entries []MapEntry) (int32, error) {
	return e.addMap(typeName, entries, e.phase.Load())
}

// addMap is AddMap for an add that started in the given phase of the
// engine's cycle (see typeState.addIn).
func (e *Engine) addMap(typeName string, entries []MapEntry, phase uint64) (int32, error) {
	ts, err := e.collectionType(typeName, schema.MapKind)
	if err != nil {
		return -1, err
	}
	s := scratchPool.Get().(*collectionScratch)
	defer scratchPool.Put(s)
	for _, en := range entries {
		if en.Key < 0 || en.Value < 0 {
			return -1, fmt.Errorf("map %s: negative ordinal in entry %d->%d", typeName, en.Key, en.Value)
		}
	}
	s.entries = append(s.entries[:0], entries...)
	s.buf = appendMapRecord(s.buf[:0], s.entries)
	return ts.addIn(s.buf, phase)
}

// appendSetRecord sorts elements in place and appends them as a set record:
// the size, then the ascending ordinals as VarInt differences.
func appendSetRecord(b []byte, elements []Ref) []byte {
	slices.Sort(elements)
	b = appendVarInt(b, int32(len(elements)))
	previous := Ref(0)
	for _, el := range elements {
		b = appendVarInt(b, int32(el-previous))
		previous = el
	}
	return b
}

// appendMapRecord sorts entries in place by key and value and appends them
// as a map record: the size, then per entry the key as a VarInt difference
// from the previous key and the value ordinal.
func appendMapRecord(b []byte, entries []MapEntry) []byte {
	slices.SortFunc(entries, func(a, b MapEntry) int {
		if c := cmp.Compare(a.Key, b.Key); c != 0 {
			return c
		}
		return cmp.Compare(a.Value, b.Value)
	})
	b = appendVarInt(b, int32(len(entries)))
	previous := Ref(0)
	for _, en := range entries {
		b = appendVarInt(b, int32(en.Key-previous))
		b = appendVarInt(b, int32(en.Value))
		previous = en.Key
	}
	return b
}

func (e *Engine) collectionType(name string, kind schema.Kind) (*typeState, error) {
	ts, err := e.acceptingType(name)
	if err != nil {
		return nil, err
	}
	if ts.schema.Kind != kind {
		return nil, fmt.Errorf("type %s is a %v, not a %v", name, ts.schema.Kind, kind)
	}
	return ts, nil
}

// listElements decodes a list record.
func listElements(rec []byte, fn func(element int32)) {
	size, pos := readVarInt(rec, 0)
	for range size {
		var el int32
		el, pos = readVarInt(rec, pos)
		fn(el)
	}
}

// setElements decodes a set record, ascending.
func setElements(rec []byte, fn func(element int32)) {
	size, pos := readVarInt(rec, 0)
	var el int32
	for range size {
		var d int32
		d, pos = readVarInt(rec, pos)
		el += d
		fn(el)
	}
}

// mapEntries decodes a map record, ordered by key and value.
func mapEntries(rec []byte, fn func(key, value int32)) {
	size, pos := readVarInt(rec, 0)
	var key int32
	for range size {
		var d, v int32
		d, pos = readVarInt(rec, pos)
		v, pos = readVarInt(rec, pos)
		key += d
		fn(key, v)
	}
}

func recordSize(rec []byte) int32 {
	n, _ := readVarInt(rec, 0)
	return n
}

func listSize(rec []byte) int64 { return int64(recordSize(rec)) }

func setBuckets(rec []byte) int64 { return int64(hashTableSize(recordSize(rec))) }

func hashTableSize(n int32) int {
	size, err := hollowenc.HashTableSize(int(n))
	if err != nil {
		panic(err) // a record this large cannot have been added
	}
	return size
}

// listPlan holds a list type's bit widths (HollowListTypeWriteState).
type listPlan struct {
	bitsPerElement int
	bitsPerPointer int
	shardTotals    []int64 // elements per shard over both cycles
}

func computeListPlan(src recordSource, maxOrdinal int32) (*listPlan, int64) {
	var maxElement int32
	var total int64
	forEachRecord(src, func(_ int32, rec []byte) {
		total += int64(recordSize(rec))
		listElements(rec, func(el int32) { maxElement = max(maxElement, el) })
	})
	p := &listPlan{bitsPerElement: 1}
	if maxElement > 0 {
		p.bitsPerElement = bitsFor(uint64(maxElement))
	}
	pointerBits := int64(1)
	if total > 0 {
		pointerBits = int64(bitsFor(uint64(total)))
	}
	projected := int64(p.bitsPerElement)*total/8 + (pointerBits*int64(maxOrdinal)+1)/8
	return p, projected
}

// setPlan holds a set type's bit widths (HollowSetTypeWriteState).
type setPlan struct {
	bitsPerElement int
	bitsPerSize    int
	bitsPerPointer int
	shardTotals    []int64 // buckets per shard over both cycles
}

func computeSetPlan(src recordSource, maxOrdinal int32) (*setPlan, int64) {
	var maxElement, maxSize int32
	var totalBuckets int64
	forEachRecord(src, func(_ int32, rec []byte) {
		size := recordSize(rec)
		maxSize = max(maxSize, size)
		totalBuckets += int64(hashTableSize(size))
		setElements(rec, func(el int32) { maxElement = max(maxElement, el) })
	})
	p := &setPlan{bitsPerElement: bitsFor(uint64(maxElement) + 1), bitsPerSize: bitsFor(uint64(maxSize))}
	pointerBits := int64(bitsFor(uint64(totalBuckets)))
	projected := (int64(p.bitsPerSize)+pointerBits)*int64(maxOrdinal+1)/8 + int64(p.bitsPerElement)*totalBuckets/8
	return p, projected
}

// mapPlan holds a map type's bit widths (HollowMapTypeWriteState).
type mapPlan struct {
	bitsPerKey     int
	bitsPerValue   int
	bitsPerSize    int
	bitsPerPointer int
	shardTotals    []int64 // buckets per shard over both cycles
}

func computeMapPlan(src recordSource, maxOrdinal int32) (*mapPlan, int64) {
	var maxKey, maxValue, maxSize int32
	var totalBuckets int64
	forEachRecord(src, func(_ int32, rec []byte) {
		size := recordSize(rec)
		maxSize = max(maxSize, size)
		totalBuckets += int64(hashTableSize(size))
		mapEntries(rec, func(k, v int32) {
			maxKey = max(maxKey, k)
			maxValue = max(maxValue, v)
		})
	})
	p := &mapPlan{bitsPerKey: bitsFor(uint64(maxKey) + 1), bitsPerValue: 1, bitsPerSize: bitsFor(uint64(maxSize))}
	if maxValue > 0 {
		p.bitsPerValue = bitsFor(uint64(maxValue))
	}
	pointerBits := int64(bitsFor(uint64(totalBuckets)))
	projected := (int64(p.bitsPerSize)+pointerBits)*int64(maxOrdinal+1)/8 +
		int64(p.bitsPerKey+p.bitsPerValue)*totalBuckets/8
	return p, projected
}

// collectionShardWriter encodes one shard of a list, set or map type: a
// fixed-length portion per record (pointer, and size for sets and maps) and
// the element (bucket) array.
type collectionShardWriter struct {
	ts       *typeState
	plan     *writePlan
	hasher   *keyHasher
	pointers fixedBits
	elements fixedBits
	records  int    // records encoded
	position uint64 // elements (buckets) written
}

func (w *collectionShardWriter) fixedBitsPerRecord() int {
	switch {
	case w.plan.list != nil:
		return w.plan.list.bitsPerPointer
	case w.plan.set != nil:
		return w.plan.set.bitsPerPointer + w.plan.set.bitsPerSize
	default:
		return w.plan.mapPlan.bitsPerPointer + w.plan.mapPlan.bitsPerSize
	}
}

func (w *collectionShardWriter) elementBits() int {
	switch {
	case w.plan.list != nil:
		return w.plan.list.bitsPerElement
	case w.plan.set != nil:
		return w.plan.set.bitsPerElement
	default:
		return w.plan.mapPlan.bitsPerKey + w.plan.mapPlan.bitsPerValue
	}
}

// elementCount is the number of elements (lists) or buckets (sets, maps) a
// record takes.
func (w *collectionShardWriter) elementCount(rec []byte) int64 {
	if w.plan.list != nil {
		return listSize(rec)
	}
	return setBuckets(rec)
}

func (w *collectionShardWriter) reset(numRecords int, numElements int64) {
	w.pointers.reset(uint64(numRecords) * uint64(w.fixedBitsPerRecord()))
	w.elements.reset(uint64(numElements) * uint64(w.elementBits()))
	w.records, w.position = 0, 0
}

// addRecord encodes a record (nil for an unpopulated snapshot ordinal, which
// only repeats the end pointer).
func (w *collectionShardWriter) addRecord(rec []byte) {
	var size int32
	if rec != nil {
		size = recordSize(rec)
		switch {
		case w.plan.list != nil:
			w.addListElements(rec)
		case w.plan.set != nil:
			w.addSetBuckets(rec)
		default:
			w.addMapBuckets(rec)
		}
	}
	off := uint64(w.records) * uint64(w.fixedBitsPerRecord())
	switch {
	case w.plan.list != nil:
		w.pointers.set(off, w.plan.list.bitsPerPointer, w.position)
	case w.plan.set != nil:
		w.pointers.set(off, w.plan.set.bitsPerPointer, w.position)
		w.pointers.set(off+uint64(w.plan.set.bitsPerPointer), w.plan.set.bitsPerSize, uint64(size))
	default:
		w.pointers.set(off, w.plan.mapPlan.bitsPerPointer, w.position)
		w.pointers.set(off+uint64(w.plan.mapPlan.bitsPerPointer), w.plan.mapPlan.bitsPerSize, uint64(size))
	}
	w.records++
}

func (w *collectionShardWriter) addListElements(rec []byte) {
	bitsPer := w.plan.list.bitsPerElement
	listElements(rec, func(el int32) {
		w.elements.set(w.position*uint64(bitsPer), bitsPer, uint64(el))
		w.position++
	})
}

// bucket returns the bucket an element (key) ordinal hashes to.
func (w *collectionShardWriter) bucket(ordinal int32, numBuckets int) int {
	var h int32
	if w.hasher != nil {
		h = w.hasher.hash(ordinal)
	} else {
		h = hollowenc.HashInt(ordinal)
	}
	return int(h) & (numBuckets - 1)
}

func (w *collectionShardWriter) addSetBuckets(rec []byte) {
	bitsPer := w.plan.set.bitsPerElement
	empty := uint64(1)<<uint(bitsPer) - 1
	numBuckets := hashTableSize(recordSize(rec))
	start := w.position
	for j := range numBuckets {
		w.elements.set((start+uint64(j))*uint64(bitsPer), bitsPer, empty)
	}
	setElements(rec, func(el int32) {
		b := w.bucket(el, numBuckets)
		for w.elements.get((start+uint64(b))*uint64(bitsPer), bitsPer) != empty {
			b = (b + 1) & (numBuckets - 1)
		}
		off := (start + uint64(b)) * uint64(bitsPer)
		w.elements.clearBits(off, bitsPer)
		w.elements.set(off, bitsPer, uint64(el))
	})
	w.position += uint64(numBuckets)
}

func (w *collectionShardWriter) addMapBuckets(rec []byte) {
	p := w.plan.mapPlan
	bitsPer := p.bitsPerKey + p.bitsPerValue
	empty := uint64(1)<<uint(p.bitsPerKey) - 1
	numBuckets := hashTableSize(recordSize(rec))
	start := w.position
	for j := range numBuckets {
		w.elements.set((start+uint64(j))*uint64(bitsPer), p.bitsPerKey, empty)
	}
	mapEntries(rec, func(k, v int32) {
		b := w.bucket(k, numBuckets)
		for w.elements.get((start+uint64(b))*uint64(bitsPer), p.bitsPerKey) != empty {
			b = (b + 1) & (numBuckets - 1)
		}
		off := (start + uint64(b)) * uint64(bitsPer)
		w.elements.clearBits(off, bitsPer)
		w.elements.set(off, p.bitsPerKey, uint64(k))
		w.elements.set(off+uint64(p.bitsPerKey), p.bitsPerValue, uint64(v))
	})
	w.position += uint64(numBuckets)
}

// writeStats writes the statistics block of a shard.
func (w *collectionShardWriter) writeStats(bw *blobWriter, total int64) {
	switch {
	case w.plan.list != nil:
		bw.varInt(int32(w.plan.list.bitsPerPointer))
		bw.varInt(int32(w.plan.list.bitsPerElement))
	case w.plan.set != nil:
		bw.varInt(int32(w.plan.set.bitsPerPointer))
		bw.varInt(int32(w.plan.set.bitsPerSize))
		bw.varInt(int32(w.plan.set.bitsPerElement))
	default:
		bw.varInt(int32(w.plan.mapPlan.bitsPerPointer))
		bw.varInt(int32(w.plan.mapPlan.bitsPerSize))
		bw.varInt(int32(w.plan.mapPlan.bitsPerKey))
		bw.varInt(int32(w.plan.mapPlan.bitsPerValue))
	}
	bw.varLong(total)
}

// writeArrays writes the fixed-length portion and the element array, each
// as a VarInt word count and the words.
func (w *collectionShardWriter) writeArrays(bw *blobWriter) {
	pointerLongs := numLongs(uint64(w.records) * uint64(w.fixedBitsPerRecord()))
	bw.varInt(int32(pointerLongs))
	bw.longs(w.pointers.words[:pointerLongs])
	elementLongs := numLongs(w.position * uint64(w.elementBits()))
	bw.varInt(int32(elementLongs))
	bw.longs(w.elements.words[:elementLongs])
}

func (w *collectionShardWriter) shardTotals() []int64 {
	switch {
	case w.plan.list != nil:
		return w.plan.list.shardTotals
	case w.plan.set != nil:
		return w.plan.set.shardTotals
	default:
		return w.plan.mapPlan.shardTotals
	}
}

func (ts *typeState) writeCollectionSnapshotShard(bw *blobWriter, w *collectionShardWriter, shard int32) {
	plan := ts.plan
	shardMax := plan.shardMaxOrdinal(shard)
	bw.varInt(shardMax)
	// A snapshot's element array holds the current records only.
	var total int64
	for k := int32(0); k <= shardMax; k++ {
		if ordinal := k*plan.numShards + shard; ts.current.get(ordinal) {
			total += w.elementCount(ts.ords.record(ordinal))
		}
	}
	w.writeStats(bw, total)
	w.reset(int(shardMax+1), total)
	for k := int32(0); k <= shardMax; k++ {
		ordinal := k*plan.numShards + shard
		if ts.current.get(ordinal) {
			w.addRecord(ts.ords.record(ordinal))
		} else {
			w.addRecord(nil)
		}
	}
	w.writeArrays(bw)
}

func (ts *typeState) writeCollectionDeltaShard(bw *blobWriter, w *collectionShardWriter, d *deltaSpec, shard int32) {
	bw.varInt(d.plan.shardMaxOrdinal(shard))
	removed, added, count := d.shardOrdinals(shard)
	bw.bytesWithLength(removed)
	bw.bytesWithLength(added)
	// The delta's total sizes the destination state, so it covers both
	// cycles (as Java's does).
	w.writeStats(bw, w.shardTotals()[shard])
	var elements int64
	d.forEachAdded(shard, func(ordinal int32) {
		elements += w.elementCount(d.records.record(ordinal))
	})
	w.reset(count, elements)
	d.forEachAdded(shard, func(ordinal int32) {
		w.addRecord(d.records.record(ordinal))
	})
	w.writeArrays(bw)
}
