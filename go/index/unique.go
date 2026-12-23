// SPDX-License-Identifier: Apache-2.0

package index

import (
	"errors"
	"fmt"
	"math"
	"math/bits"
	"slices"
	"sync"
	"sync/atomic"

	"github.com/shadow-technologies/hollow-native/go/read"
)

// UniqueKey indexes the records of an object type by a key made of one or
// more field paths, and finds the record holding a key. It is Java's
// HollowPrimaryKeyIndex (and HollowUniqueKeyIndex) for any key.
//
// The index is an open-addressed hash table of record ordinals, bit-packed
// as Hollow's fixed-length data is. It stores no key values: a lookup hashes
// the key it is given, and compares it with the fields of the records it
// probes, read from the type state.
//
// Field paths follow references with dots ("title.value"). A path that ends
// at a reference expands into the referenced type when that type has a
// single field, or a single-field primary key, as Hollow's PrimaryKey does;
// end a path with "!" to stop it at the reference, whose ordinal is then the
// key. A record whose key passes through a null reference cannot be indexed.
//
// Lookups are safe for concurrent use, including while
// ListenForDeltaUpdates moves the index to a new state: a lookup sees the
// index before or after an update, never a mix.
type UniqueKey struct {
	typeName string
	fields   []string

	state atomic.Pointer[uniqueState]

	updateMu    sync.Mutex // serialises updates
	allowDelta  atomic.Pointer[func() bool]
	follower    follower
	deltaCounts atomic.Pointer[deltaStats]
}

// DuplicateKeyInfo describes one duplicate key and how many records share it.
type DuplicateKeyInfo struct {
	Key   []any // the key's field values
	Count int64 // the number of records with the key
}

// uniqueState is one immutable version of a unique key index.
//
// Each bucket of the table holds the ordinal (plus one) of a record and a
// few bits of the hash of its key, a fingerprint that lets a lookup skip
// most records whose key differs without reading them. An empty bucket
// holds 0.
type uniqueState struct {
	at     State // the state indexed
	root   *read.ObjectState
	fields []fieldReader
	kinds  []fieldKind
	paths  []string // the field paths, for errors
	tag    int64    // the state's randomized tag, to recognise its next delta

	slots  fixedArray
	size   uint64 // number of buckets
	fpBits uint64 // fingerprint bits in each bucket
	fpMask uint64
	count  int // number of records indexed
}

// slotValue returns the bucket value of a record with key hash h.
func (s *uniqueState) slotValue(h uint64, ordinal int32) uint64 {
	return (uint64(ordinal)+1)<<s.fpBits | h&s.fpMask
}

// slotOrdinal returns the ordinal of a non-empty bucket value.
func (s *uniqueState) slotOrdinal(v uint64) int32 { return int32(v>>s.fpBits) - 1 }

// Load factor bounds: a table is built at most maxBuildLoad full, and a
// delta update keeps it while it stays between minDeltaLoad and
// maxDeltaLoad full.
const (
	maxBuildLoad = 0.8
	minDeltaLoad = 0.3
	maxDeltaLoad = 0.85
	maxFpBits    = 4
)

// uniqueGeometry chooses the number of buckets and fingerprint bits of a
// table for n records with ordinals up to maxOrdinal.
//
// It spends the memory Java's table takes (a power of two of buckets at a
// load factor of at most 0.7, each as wide as an ordinal), less a margin
// where it can, rounded down to what the Go allocator hands out for an
// array that large, and turns the part of it Java leaves empty into
// fingerprint bits: they let a lookup skip most of the records it probes
// without reading them. Small tables, where the allocator's rounding leaves
// no room, get Java's load factor.
func uniqueGeometry(n int, maxOrdinal int32) (size, fp uint64) {
	w := bitsFor(uint64(maxOrdinal) + 1)
	java := javaIndexTableSize(uint64(n)) * w
	// Leave a margin for the rest of the index when the budget allows it.
	for _, budget := range []uint64{java - java/16, java} {
		if bytes := budget / 8; bytes > 32<<10 {
			budget = bytes &^ (8<<10 - 1) * 8 // large objects take whole 8 KiB pages
		}
		budget -= min(budget, 64) // fixedArray's padding word
		for fp = maxFpBits; w+fp > 0; fp-- {
			if size = budget / (w + fp); size > uint64(n) && float64(n) <= maxBuildLoad*float64(size) {
				return size, fp
			}
			if fp == 0 {
				break
			}
		}
	}
	return uint64(n)*10/7 + 1, 0
}

// javaIndexTableSize is HashCodes.indexHashTableSize: the power-of-two
// number of buckets Java's indexes use for n elements.
func javaIndexTableSize(n uint64) uint64 {
	switch {
	case n == 0:
		return 1
	case n < 3:
		return n * 2
	}
	return 1 << bitsFor(n*10/7-1)
}

// NewUniqueKey indexes the records of typeName by the given field paths.
// It returns an error when no path is given, when the type is not an object
// type of engine, when a path does not resolve, and, as a
// [*NullKeyFieldError], when a record's key crosses a null reference.
func NewUniqueKey(engine read.Engine, typeName string, fields ...string) (*UniqueKey, error) {
	if len(fields) == 0 {
		return nil, fmt.Errorf("unique key index on %s: at least one field path is required", typeName)
	}
	idx := &UniqueKey{typeName: typeName, fields: append([]string(nil), fields...)}
	s, err := idx.build(stateOf(engine))
	if err != nil {
		return nil, err
	}
	idx.state.Store(s)
	return idx, nil
}

// bind resolves the key's field paths against engine.
func (i *UniqueKey) bind(engine read.Engine) (*read.ObjectState, []fieldReader, error) {
	root, err := objectState(engine, i.typeName)
	if err != nil {
		return nil, nil, err
	}
	readers := make([]fieldReader, len(i.fields))
	for n, path := range i.fields {
		autoExpand := true
		if len(path) > 0 && path[len(path)-1] == '!' {
			path, autoExpand = path[:len(path)-1], false
		}
		segs, err := parsePath(engine, i.typeName, path, autoExpand, false)
		if err != nil {
			return nil, nil, fmt.Errorf("unique key index on %s: %w", i.typeName, err)
		}
		if len(segs) == 0 {
			// Only a path ending with "!" that names no field gets here.
			return nil, nil, fmt.Errorf("unique key index on %s: field path %q names no field", i.typeName, i.fields[n])
		}
		if readers[n], err = bindReader(engine, segs); err != nil {
			return nil, nil, fmt.Errorf("unique key index on %s: %w", i.typeName, err)
		}
	}
	return root, readers, nil
}

// kindsOf returns the kinds of readers' fields.
func kindsOf(readers []fieldReader) []fieldKind {
	kinds := make([]fieldKind, len(readers))
	for f := range readers {
		kinds[f] = readers[f].kind
	}
	return kinds
}

// build indexes the records of state at from scratch.
func (i *UniqueKey) build(at State) (*uniqueState, error) {
	engine := at.Engine
	root, readers, err := i.bind(engine)
	if err != nil {
		return nil, err
	}
	n := root.PopulatedCount()
	size, fp := uniqueGeometry(n, root.MaxOrdinal)
	s := &uniqueState{
		at:     at,
		root:   root,
		fields: readers,
		kinds:  kindsOf(readers),
		paths:  i.fields,
		tag:    engine.Header.DestRandomizedTag,
		size:   size,
		fpBits: fp,
		fpMask: 1<<fp - 1,
		count:  n,
	}
	s.slots = newFixedArray(s.size, bitsFor(uint64(root.MaxOrdinal)+1)+fp)
	// The common single integer key needs neither traversal nor a
	// general keyValue. Keep the table identical to the general path.
	direct := len(readers) == 1 && len(readers[0].steps) == 0 && readers[0].state != nil &&
		(readers[0].kind == kindInt || readers[0].kind == kindLong)
	for w, word := range root.Populated {
		for ; word != 0; word &= word - 1 {
			ordinal := int32(w<<6 + bits.TrailingZeros64(word))
			if direct {
				n := readers[0].directInteger(ordinal)
				s.insert(mix(keySeed^uint64(n)), ordinal)
				continue
			}
			h, err := s.recordHash(ordinal)
			if err != nil {
				return nil, err
			}
			s.insert(h, ordinal)
		}
	}
	return s, nil
}

// NullKeyFieldError reports a record whose key field path crosses a null
// reference, which a unique key index cannot hash: building or updating the
// index fails, as Java's HollowPrimaryKeyIndex throws a
// NullPointerException with the same message. (A null final field, such
// as a null INT, is indexed under the value Hollow reads it as.)
type NullKeyFieldError struct {
	Type      string // the indexed type
	FieldPath string // the key field path, as given
	Ordinal   int32  // the record's ordinal
}

// Error returns Java's message.
func (e *NullKeyFieldError) Error() string {
	return fmt.Sprintf("Cannot hash null primary-key field \"%s\" in type %s at ordinal %d", e.FieldPath, e.Type, e.Ordinal)
}

// ErrNullKeyValue is returned by CheckKey for a nil value of a key field
// whose null cannot be looked up.
var ErrNullKeyValue = errors.New("null key value cannot be looked up")

// directInteger reads an INT or LONG on the indexed type. Nulls use the
// same sentinel values as fieldReader.read, including in delta updates.
func (r *fieldReader) directInteger(ordinal int32) int64 {
	if r.kind == kindLong {
		n, ok := r.state.ReadLongByIndex(ordinal, r.field)
		if !ok {
			return math.MinInt64
		}
		return n
	}
	n, ok := r.state.ReadIntByIndex(ordinal, r.field)
	if !ok {
		return math.MinInt32
	}
	return int64(n)
}

// recordHash hashes the key of a record.
func (s *uniqueState) recordHash(ordinal int32) (uint64, error) {
	h := keySeed
	for f := range s.fields {
		var v keyValue
		r := &s.fields[f]
		if !r.read(ordinal, &v) {
			return 0, &NullKeyFieldError{Type: s.root.Schema.Name, FieldPath: s.paths[f], Ordinal: ordinal}
		}
		h = mix(h ^ v.hash(r.kind))
	}
	return h, nil
}

// insert puts a record with key hash h into the first free bucket from its
// hash's.
func (s *uniqueState) insert(h uint64, ordinal int32) {
	b := bucketOf(h, s.size)
	for s.slots.get(b) != 0 {
		if b++; b == s.size {
			b = 0
		}
	}
	s.slots.set(b, s.slotValue(h, ordinal))
}

// matches reports whether the record at ordinal has the key q.
func (s *uniqueState) matches(ordinal int32, q *queryKey) bool {
	for f := range s.fields {
		var v keyValue
		r := &s.fields[f]
		if !r.read(ordinal, &v) {
			return false
		}
		if qv := q.value(f, r.kind); !qv.equal(r.kind, &v) {
			return false
		}
	}
	return true
}

// find returns the ordinal of a record with key q.
func (s *uniqueState) find(q *queryKey) (int32, bool) {
	b := bucketOf(q.hash, s.size)
	fp := q.hash & s.fpMask
	for {
		v := s.slots.get(b)
		if v == 0 {
			return -1, false
		}
		if v&s.fpMask == fp {
			if ordinal := s.slotOrdinal(v); s.matches(ordinal, q) {
				return ordinal, true
			}
		}
		if b++; b == s.size {
			b = 0
		}
	}
}

// find1 returns the ordinal of a record whose single-field key, with hash h,
// is q.
func (s *uniqueState) find1(h uint64, q *keyValue) (int32, bool) {
	r := &s.fields[0]
	b := bucketOf(h, s.size)
	fp := h & s.fpMask
	for {
		v := s.slots.get(b)
		if v == 0 {
			return -1, false
		}
		if v&s.fpMask == fp {
			ordinal := s.slotOrdinal(v)
			var got keyValue
			if r.read(ordinal, &got) && q.equal(r.kind, &got) {
				return ordinal, true
			}
		}
		if b++; b == s.size {
			b = 0
		}
	}
}

// Find returns the ordinal of the record whose key fields equal values, in
// field order. ok is false when there is none, and when values cannot be a
// key of the index (wrong count or types).
//
// Integer fields (INT, LONG, and REFERENCE ordinals) accept any Go integer
// type, FLOAT and DOUBLE fields float32 or float64, STRING fields string,
// BOOLEAN fields bool and BYTES fields []byte. As in Java, a null INT or LONG
// field matches math.MinInt32 or math.MinInt64, a null reference ordinal -1,
// a null BOOLEAN or STRING field nil, and NaN matches nothing. When several
// records share a key, Find returns one of them (the first of them, by
// ordinal, in a freshly built index).
//
// Find does not allocate, except to encode a non-ASCII string.
func (i *UniqueKey) Find(values ...any) (int32, bool) {
	return i.state.Load().findAny(values)
}

// findAny looks up a key given as values.
func (s *uniqueState) findAny(values []any) (int32, bool) {
	if len(values) == 1 && len(s.kinds) == 1 {
		k := s.kinds[0]
		v, ok := toQuery(k, values[0], primaryKeyLookup)
		if !ok {
			return -1, false
		}
		return s.find1(mix(keySeed^v.hash(k)), &v)
	}
	q, ok := newQueryKey(s.kinds, values, primaryKeyLookup)
	if !ok {
		return -1, false
	}
	return s.find(&q)
}

// Match is the result of UniqueKey.FindMatch: the ordinal found, if any,
// and the State it was found in.
type Match struct {
	// Ordinal is the record's ordinal, -1 when Found is false.
	Ordinal int32
	// Found reports whether a record has the key.
	Found bool
	s     *uniqueState
}

// State returns the state the lookup was answered from. Read the record
// through State().Engine (or an API of State().Version): for an index that
// follows a consumer, that is the only state guaranteed to hold it.
func (m Match) State() State {
	if m.s == nil {
		return State{Version: math.MinInt64}
	}
	return m.s.at
}

// FindMatch is Find, also returning the state the key was looked up in. An
// index that follows a consumer may move to a newer state between a Find
// and a separate read of the consumer's state; FindMatch makes the pair
// consistent.
func (i *UniqueKey) FindMatch(values ...any) Match {
	s := i.state.Load()
	o, ok := s.findAny(values)
	return Match{Ordinal: o, Found: ok, s: s}
}

// CheckKey returns nil when values can be looked up with Find (whether or
// not a record has them), and otherwise why not: the wrong number of
// values, a value of a type the field does not take, or a nil
// (ErrNullKeyValue) for a field other than BOOLEAN and STRING. Find finds
// nothing for such a key; Java's getMatchingOrdinal throws instead
// (NullPointerException for a null), which is what makes RecordKey and Find
// round-trip only for keys without those nulls, in both implementations.
// The values Hollow reads nulls as (math.MinInt32 for a null INT, say) are
// accepted, and match a null field.
func (i *UniqueKey) CheckKey(values ...any) error {
	s := i.state.Load()
	if len(values) != len(s.kinds) {
		return fmt.Errorf("unique key index on %s: %d key values for %d fields", i.typeName, len(values), len(s.kinds))
	}
	for f, k := range s.kinds {
		x := values[f]
		if _, ok := toQuery(k, x, primaryKeyLookup); ok {
			continue
		}
		switch t := x.(type) {
		case nil:
			return fmt.Errorf("unique key index on %s: field %q (%s): %w", i.typeName, s.paths[f], k, ErrNullKeyValue)
		case float32:
			if t != t && (k == kindFloat || k == kindDouble) {
				continue // NaN matches nothing, as in Java
			}
		case float64:
			if t != t && (k == kindFloat || k == kindDouble) {
				continue
			}
		}
		return fmt.Errorf("unique key index on %s: field %q (%s) cannot hold %v (%T)", i.typeName, s.paths[f], k, x, x)
	}
	return nil
}

// The typed lookups are Find for a key of one field, without boxing the
// value: they do not allocate (except FindString, to encode a non-ASCII
// string), and find nothing when the index's key is not one field of a type
// the value converts to as Find converts it.

// FindInt64 is Find for a key of one integer field (INT, LONG or a REFERENCE
// ordinal).
func (i *UniqueKey) FindInt64(value int64) (int32, bool) {
	s := i.state.Load()
	if len(s.kinds) != 1 {
		return -1, false
	}
	v, ok := int64Query(s.kinds[0], value)
	return s.findValue(v, ok)
}

// FindString is Find for a key of one STRING field.
func (i *UniqueKey) FindString(value string) (int32, bool) {
	s := i.state.Load()
	if len(s.kinds) != 1 {
		return -1, false
	}
	v, ok := stringQuery(s.kinds[0], value)
	return s.findValue(v, ok)
}

// FindBool is Find for a key of one BOOLEAN field.
func (i *UniqueKey) FindBool(value bool) (int32, bool) {
	s := i.state.Load()
	if len(s.kinds) != 1 {
		return -1, false
	}
	v, ok := boolQuery(s.kinds[0], value)
	return s.findValue(v, ok)
}

// FindFloat64 is Find for a key of one FLOAT or DOUBLE field. A FLOAT field
// matches value converted to float32; NaN matches nothing.
func (i *UniqueKey) FindFloat64(value float64) (int32, bool) {
	s := i.state.Load()
	if len(s.kinds) != 1 {
		return -1, false
	}
	v, ok := floatQuery(s.kinds[0], value, primaryKeyLookup)
	return s.findValue(v, ok)
}

// FindBytes is Find for a key of one BYTES field. A nil value matches
// nothing.
func (i *UniqueKey) FindBytes(value []byte) (int32, bool) {
	s := i.state.Load()
	if len(s.kinds) != 1 {
		return -1, false
	}
	v, ok := bytesQuery(s.kinds[0], value)
	return s.findValue(v, ok)
}

// findValue looks up a converted single-field key.
func (s *uniqueState) findValue(v keyValue, ok bool) (int32, bool) {
	if !ok {
		return -1, false
	}
	return s.find1(mix(keySeed^v.hash(s.kinds[0])), &v)
}

// Require is Find that returns an error when no record has the key.
func (i *UniqueKey) Require(values ...any) (int32, error) {
	ordinal, ok := i.Find(values...)
	if !ok {
		return -1, fmt.Errorf("no %s record with key %v", i.typeName, values)
	}
	return ordinal, nil
}

// TypeName returns the indexed object type name.
func (i *UniqueKey) TypeName() string { return i.typeName }

// Fields returns the key's field paths.
func (i *UniqueKey) Fields() []string { return append([]string(nil), i.fields...) }

// ContainsDuplicates reports whether two or more records share a key.
func (i *UniqueKey) ContainsDuplicates() bool {
	return len(i.DuplicateKeys(1)) > 0
}

// DuplicateKeys returns the keys that two or more records share, with the
// number of records sharing each, in order of their first record. If
// maxKeys is <= 0, all duplicate keys are returned. Keys compare as Java's
// HollowReadFieldUtils.fieldsAreEqual does: NaN equals NaN, and a null
// equals a null.
func (i *UniqueKey) DuplicateKeys(maxKeys int) []DuplicateKeyInfo {
	s := i.state.Load()
	type dup struct {
		first int32
		count int64
	}
	var dups []dup
	counted := make([]uint64, (int(s.root.MaxOrdinal)+64)/64)
	// Records with equal keys hash alike, so each sits in the run of
	// occupied buckets that follows the first of them. Scanning from an
	// empty bucket keeps every run in one piece.
	start := uint64(0)
	for s.slots.get(start) != 0 {
		start++
	}
	for n := uint64(1); n <= s.size; n++ {
		b := (start + n) % s.size
		v := s.slots.get(b)
		if v == 0 {
			continue
		}
		ordinal := s.slotOrdinal(v)
		if counted[ordinal>>6]&(1<<(ordinal&63)) != 0 {
			continue
		}
		counted[ordinal>>6] |= 1 << (ordinal & 63)
		d := dup{first: ordinal, count: 1}
		for c := (b + 1) % s.size; c != b; c = (c + 1) % s.size {
			w := s.slots.get(c)
			if w == 0 {
				break
			}
			if w&s.fpMask != v&s.fpMask {
				continue
			}
			other := s.slotOrdinal(w)
			if counted[other>>6]&(1<<(other&63)) == 0 && s.recordsEqual(ordinal, other) {
				counted[other>>6] |= 1 << (other & 63)
				d.count++
				d.first = min(d.first, other)
			}
		}
		if d.count > 1 {
			dups = append(dups, d)
		}
	}
	slices.SortFunc(dups, func(a, b dup) int { return int(a.first) - int(b.first) })
	if maxKeys > 0 && len(dups) > maxKeys {
		dups = dups[:maxKeys]
	}
	out := make([]DuplicateKeyInfo, len(dups))
	for n, d := range dups {
		out[n] = DuplicateKeyInfo{Key: s.recordKey(d.first), Count: d.count}
	}
	return out
}

// recordsEqual reports whether two records have equal keys.
func (s *uniqueState) recordsEqual(a, b int32) bool {
	for f := range s.fields {
		var va, vb keyValue
		r := &s.fields[f]
		if !r.read(a, &va) || !r.read(b, &vb) || !va.equal(r.kind, &vb) {
			return false
		}
	}
	return true
}

// recordKey returns the key values of a record.
func (s *uniqueState) recordKey(ordinal int32) []any {
	key := make([]any, len(s.fields))
	for f := range s.fields {
		key[f] = s.fields[f].object(ordinal)
	}
	return key
}

// RecordKey returns the key of the record at ordinal, one value per field:
// int32, int64, bool, float32, float64, string, []byte, or an int32 ordinal
// for a reference, and nil for a null (and, as in Java, for the values
// Hollow reads nulls as: math.MinInt32, math.MinInt64, NaN and ordinal -1).
// ok is false when the ordinal holds no record.
//
// Find finds the record again by its key unless the key holds a nil for a
// field other than BOOLEAN or STRING: as Java's getMatchingOrdinal, an
// index does not look those nulls up (see CheckKey).
func (i *UniqueKey) RecordKey(ordinal int32) ([]any, bool) {
	s := i.state.Load()
	if !s.root.IsPopulated(ordinal) {
		return nil, false
	}
	return s.recordKey(ordinal), true
}

// ApproxHeapFootprintInBytes returns the approximate memory the index holds,
// excluding the type states it reads.
func (i *UniqueKey) ApproxHeapFootprintInBytes() int64 {
	s := i.state.Load()
	return s.slots.heapBytes()
}

// SetAllowDeltaUpdate sets the policy that decides, at each delta a
// listening index follows, whether it may update itself incrementally
// (Java's allowDeltaUpdate supplier). A nil policy, the default, always
// allows it. When the policy declines, the index is rebuilt instead.
func (i *UniqueKey) SetAllowDeltaUpdate(allow func() bool) {
	if allow == nil {
		i.allowDelta.Store(nil)
		return
	}
	i.allowDelta.Store(&allow)
}

// ListenForDeltaUpdates keeps the index current as consumer c refreshes.
//
// After a delta, the index removes the records the delta removed and adds
// those it added, as Java's HollowPrimaryKeyIndex does with delta updates
// enabled, unless that is not worthwhile: when more than a tenth of the
// records were removed, when the table would be too full or too empty, or
// when the ordinals need more bits. Then, after a snapshot, and when the
// delta does not follow the state the index holds, it rebuilds itself. An
// update that fails leaves the index as it was and is reported by
// LifecycleError.
//
// The consumer must be the one whose state the index was built from (or a
// state on its delta chain). Call DetachFromDeltaUpdates when the index is
// no longer needed.
func (i *UniqueKey) ListenForDeltaUpdates(c Registrar) error {
	return i.follower.listen(c, i.update)
}

// DetachFromDeltaUpdates stops following consumer refreshes.
func (i *UniqueKey) DetachFromDeltaUpdates() { i.follower.detach() }

// LifecycleError returns the error of the most recent failed update, or nil
// if the most recent update succeeded.
func (i *UniqueKey) LifecycleError() error { return i.follower.lastError() }

// deltaStats counts how a listening index followed deltas, for tests.
type deltaStats struct {
	incremental, rebuilt int
}

// update moves the index to state at.
func (i *UniqueKey) update(at State, delta bool) error {
	engine := at.Engine
	i.updateMu.Lock()
	defer i.updateMu.Unlock()
	old := i.state.Load()
	stats := deltaStats{}
	if p := i.deltaCounts.Load(); p != nil {
		stats = *p
	}
	var next *uniqueState
	if delta && i.deltaAllowed() && old.tag != 0 && engine.Header.OriginRandomizedTag == old.tag {
		next = i.deltaUpdate(old, at)
	}
	if next != nil {
		stats.incremental++
	} else {
		var err error
		if next, err = i.build(at); err != nil {
			return err
		}
		stats.rebuilt++
	}
	i.state.Store(next)
	i.deltaCounts.Store(&stats)
	return nil
}

func (i *UniqueKey) deltaAllowed() bool {
	p := i.allowDelta.Load()
	return p == nil || (*p)()
}

// deltaUpdate applies the difference between old's records and engine's to
// a copy of old's table. It returns nil when a rebuild is the better (or
// the only correct) course.
func (i *UniqueKey) deltaUpdate(old *uniqueState, at State) *uniqueState {
	engine := at.Engine
	root, readers, err := i.bind(engine)
	if err != nil {
		return nil
	}
	for f := range readers {
		if !readers[f].sameShape(&old.fields[f]) {
			return nil
		}
	}
	next := &uniqueState{at: at, root: root, fields: readers, kinds: old.kinds, paths: i.fields, tag: engine.Header.DestRandomizedTag,
		size: old.size, fpBits: old.fpBits, fpMask: old.fpMask, count: old.count, slots: old.slots}
	if bitsFor(uint64(root.MaxOrdinal)+1)+old.fpBits != old.slots.width {
		return nil
	}
	if root == old.root {
		return next // the delta did not change the type: share the table
	}
	prev, cur := old.root.Populated, root.Populated
	removed, added := 0, 0
	for w := 0; w < max(len(prev), len(cur)); w++ {
		p, c := word(prev, w), word(cur, w)
		removed += bits.OnesCount64(p &^ c)
		added += bits.OnesCount64(c &^ p)
	}
	if removed*10 > old.count {
		return nil
	}
	next.count = old.count - removed + added
	if load := float64(next.count) / float64(next.size); load > maxDeltaLoad || load < minDeltaLoad {
		return nil
	}
	next.slots = old.slots.clone()
	for w := 0; w < len(prev); w++ {
		for gone := word(prev, w) &^ word(cur, w); gone != 0; gone &= gone - 1 {
			ordinal := int32(w<<6 + bits.TrailingZeros64(gone))
			if !old.remove(&next.slots, ordinal) {
				return nil
			}
		}
	}
	for w := 0; w < len(cur); w++ {
		for added := word(cur, w) &^ word(prev, w); added != 0; added &= added - 1 {
			ordinal := int32(w<<6 + bits.TrailingZeros64(added))
			h, err := next.recordHash(ordinal)
			if err != nil {
				return nil
			}
			next.insert(h, ordinal)
		}
	}
	return next
}

func word(words []uint64, w int) uint64 {
	if w < len(words) {
		return words[w]
	}
	return 0
}

// remove deletes ordinal from slots, a table laid out by s, and shifts back
// the records after it that would otherwise become unreachable. It reports
// false if the ordinal is not in the table.
func (s *uniqueState) remove(slots *fixedArray, ordinal int32) bool {
	h, err := s.recordHash(ordinal)
	if err != nil {
		return false
	}
	b := bucketOf(h, s.size)
	for n := uint64(0); ; n++ {
		v := slots.get(b)
		if v == 0 || n == s.size {
			return false
		}
		if v == s.slotValue(h, ordinal) {
			break
		}
		if b++; b == s.size {
			b = 0
		}
	}
	slots.set(b, 0)
	empty := b
	for {
		if b++; b == s.size {
			b = 0
		}
		v := slots.get(b)
		if v == 0 {
			return true
		}
		h, err := s.recordHash(s.slotOrdinal(v))
		if err != nil {
			return false
		}
		// The record may move to the empty bucket unless its home bucket
		// lies cyclically in (empty, b].
		if home := bucketOf(h, s.size); !cyclicallyBetween(empty, b, home) {
			slots.set(empty, v)
			slots.set(b, 0)
			empty = b
		}
	}
}

// cyclicallyBetween reports whether x lies in the cyclic interval (from, to].
func cyclicallyBetween(from, to, x uint64) bool {
	if to > from {
		return x > from && x <= to
	}
	return x > from || x <= to
}
