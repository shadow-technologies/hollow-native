// SPDX-License-Identifier: Apache-2.0

package write

import (
	"bytes"
	"errors"
	"fmt"
	"hash/maphash"
	"slices"
	"sync"
	"sync/atomic"
	"unsafe"
)

const (
	// pageSize bounds the byte pages records are stored in during the
	// exclusive phases of a cycle (compaction, restore). Pages are never
	// resized once full, so growing a large type copies nothing.
	pageSize = 1 << 18
	// stripePageMin and stripePageMax bound the pages of a stripe's arena,
	// which holds the records added during a cycle. Pages double from the
	// minimum, so small types stay small.
	stripePageMin = 1 << 10
	stripePageMax = 1 << 15
	// minBuckets is the size of a stripe's hash table when it gets its first
	// record.
	minBuckets = 8
	// stripeBits is log2 of the number of stripes a map's hash table is
	// partitioned into. Each stripe has its own lock, table and arena, so
	// goroutines adding to one type mostly do not contend.
	stripeBits = 5
	numStripes = 1 << stripeBits
	// minLocs is the initial capacity of the ordinal-to-record table.
	minLocs = 8
	// minBasePage is the smallest first base page; it grows by appending
	// until it reaches pageSize.
	minBasePage = 256
	// unsplitBelow is the number of records under which compaction returns
	// a split map to a single stripe: a small type does not keep the other
	// stripes' memory between cycles, and splitting it again, should adds
	// contend again, costs little.
	unsplitBelow = 4096
)

// ordinalMap is the Go counterpart of Java's ByteArrayOrdinalMap: it stores
// each distinct serialized record once and assigns it an ordinal.
//
// # Concurrency
//
// Adding records (getOrAssignGuarded), looking them up (get)
// and reading them by ordinal with recordShared are safe for concurrent
// use. Every other method (record, compact, put, reserve, relocate, clone,
// maxOrdinal, dataSize) is for the exclusive phases of a cycle, or for a
// caller holding the lock of the stripe that indexes the record.
//
// Java makes its map concurrent with lock-free lookups, a lock around
// assigning new ordinals and, optionally, four hash-partitioned maps. This
// map is partitioned more finely and never takes a map-wide lock on the
// common path:
//
//   - The hash table is split into numStripes stripes by the top bits of
//     the record's hash. A stripe is an open-addressed table with linear
//     probing, guarded by its own mutex, that grows on its own. Goroutines
//     adding records contend only when their records hash to the same
//     stripe at the same moment, and the lock is held only for the probe
//     and, for a new record, the copy of its bytes (serialization and
//     hashing happen before).
//   - Striping costs a single goroutine locality (many tables and arenas
//     instead of one), and an idle map memory, so a map starts unsplit,
//     with stripe 0 only, and splits the first time an add finds the
//     stripe's lock taken (split), allocating the other stripes then. A
//     map populated from one goroutine therefore works exactly like a
//     single-threaded map, and costs about as little.
//   - A new record's bytes go to its stripe's arena: pages that never move,
//     written under the stripe's lock. A record indexed by a stripe lives in
//     the base pages or in that stripe's arena, so probing reads nothing
//     another goroutine may be writing.
//   - Ordinals come from an atomic counter, or, while there are freed
//     ordinals, from the free list under its own lock; freed ordinals are
//     reused smallest first, as Java's FreeOrdinalTracker does (largest
//     first in the cycle after a restore, as Java's then). From one
//     goroutine ordinals are assigned exactly as by a single-threaded map;
//     from several, in some interleaving of the same sequence.
//   - The ordinal-to-record table (locs), and the population bitset a type
//     marks added records in (atomically, under the stripe's lock), only
//     grow while every stripe lock is held (lockAll), which excludes every
//     concurrent add. Writers of distinct ordinals never touch the same
//     entry. An ordinal is taken only when both have room for it, and is
//     then always used (allocate): a goroutine that finds the next ordinal
//     beyond them takes none, grows them and retries; capacity doubles, so
//     this happens a logarithmic number of times.
//
// Goroutines rarely wait for each other's locks, but every add still
// writes its stripe's lock word, and usually the population bitset and the
// ordinal table, on cache lines other cores wrote last; on four cores that
// traffic, not waiting, is most of what concurrent adds cost beyond the
// single-goroutine work (BenchmarkConcurrentAdd). Java's map finds an
// existing record without locking. Doing so here would take lock-free
// reads of the stripe tables, the ordinal table and the arena page lists,
// and population bits that can be set while the bitset grows.
//
// Each bucket packs the record's 32-bit hash with its ordinal, so probing
// rarely touches record bytes and growing a table never rehashes them.
//
// In the exclusive phases records are rewritten in ordinal order into the
// base pages (compact), the order blobs are written in.
type ordinalMap struct {
	// s0 is stripe 0, the only stripe until the map splits; rest holds
	// stripes 1 to numStripes-1 once it has. rest is set, once, with s0's
	// lock held, which every other user of rest holds or has held (see
	// lockAll).
	s0   stripe
	rest atomic.Pointer[[numStripes - 1]stripe]

	// The fields below are read by every add and written rarely; they are
	// kept off the cache lines of the allocator, which every new record
	// writes.

	// locs maps an ordinal to its record's location (packLoc). Its length
	// is the number of ordinals it has room for.
	locs []uint64

	// striped is set once the map has split into numStripes stripes; until
	// then every record is indexed by stripe 0. Only compaction, which has
	// the map exclusively, returns a small map to a single stripe.
	striped atomic.Bool
	// frozen holds the arena pages of stripe 0 from before the split. Once
	// the split spreads stripe 0's records over every stripe, those pages
	// are read under other stripes' locks, so stripe 0 must not append to
	// them; they are only replaced with every stripe locked.
	frozen [][]byte

	// base holds the pages written in exclusive phases.
	base    [][]byte
	current int // index of the base page small records are appended to, -1 if none
	// firstPage is the capacity the first base page starts with.
	firstPage int

	seed maphash.Seed

	_ [64]byte

	freeMu sync.Mutex
	free   []int32      // free ordinals below next, in descending order
	nfree  atomic.Int32 // len(free), read without the lock
	next   atomic.Int32 // lowest ordinal never assigned

	_ [64]byte
}

// stripeState is a stripe's content; stripe pads it to cache lines.
type stripeState struct {
	mu      sync.Mutex
	buckets []uint64 // hash<<32 | (ordinal+1), or 0 for an empty bucket
	pages   [][]byte // the arena: pages allocated at full length
	count   int32
	page    int32 // index of the page small records are appended to, -1 if none
	used    int32 // bytes used in that page
}

type stripe struct {
	stripeState
	_ [64 - unsafe.Sizeof(stripeState{})%64]byte
}

// A location packs where a record's bytes are: the segment (0 for the base
// pages, 1+i for stripe i's arena, frozenSegment for the frozen pages), the page within it and the offset of
// the record's VarInt length in the page; plus one, so that 0 means no
// record.
func packLoc(segment, page, offset int) uint64 {
	return (uint64(segment)<<56 | uint64(page)<<32 | uint64(uint32(offset))) + 1
}

func newOrdinalMap() *ordinalMap {
	m := &ordinalMap{current: -1, seed: maphash.MakeSeed()}
	m.s0.page = -1
	return m
}

// stripe returns stripe i, which exists: 0, or any once the map has split.
func (m *ordinalMap) stripe(i int) *stripe {
	if i == 0 {
		return &m.s0
	}
	return &m.rest.Load()[i-1]
}

// numStripesNow returns the number of stripes the map has.
func (m *ordinalMap) numStripesNow() int {
	if m.rest.Load() == nil {
		return 1
	}
	return numStripes
}

func (m *ordinalMap) hash(b []byte) uint32 {
	return uint32(maphash.Bytes(m.seed, b))
}

// frozenSegment is the location segment of the frozen pages.
const frozenSegment = numStripes + 1

func stripeOf(h uint32) int { return int(h >> (32 - stripeBits)) }

// stripeIndex returns the stripe that indexes a record of hash h.
func (m *ordinalMap) stripeIndex(h uint32) int {
	if m.striped.Load() {
		return stripeOf(h)
	}
	return 0
}

// lockStripe locks the stripe that indexes a record of hash h and returns
// it, and whether the lock was contended while the map was unsplit.
func (m *ordinalMap) lockStripe(h uint32) (s *stripe, si int, contended bool) {
	for {
		striped := m.striped.Load()
		si = 0
		if striped {
			si = stripeOf(h)
		}
		s = m.stripe(si)
		if !s.mu.TryLock() {
			s.mu.Lock()
			contended = !striped
		}
		if striped || !m.striped.Load() {
			return s, si, contended
		}
		s.mu.Unlock() // the map split while we waited
	}
}

// split spreads the records of stripe 0 over every stripe; see striped. It
// does nothing when guard (when not nil) no longer holds want.
func (m *ordinalMap) split(guard *atomic.Uint64, want uint64) {
	// Until the map splits, stripe 0's lock excludes every other user of
	// the map's shared state; the new stripes are not visible until rest
	// is published.
	s0 := &m.s0
	s0.mu.Lock()
	defer s0.mu.Unlock()
	if m.striped.Load() || guard != nil && guard.Load() != want {
		return
	}
	rest := new([numStripes - 1]stripe)
	for i := range rest {
		rest[i].page = -1
	}
	if len(s0.pages) > 0 {
		first := len(m.frozen)
		m.frozen = append(m.frozen, s0.pages...)
		for i, loc := range m.locs {
			if loc != 0 && (loc-1)>>56 == 1 {
				page := int((loc-1)>>32) & 0xFFFFFF
				m.locs[i] = packLoc(frozenSegment, first+page, int(uint32(loc-1)))
			}
		}
		s0.pages, s0.page, s0.used = nil, -1, 0
	}
	old := s0.buckets
	s0.buckets, s0.count = nil, 0
	for _, e := range old {
		if e != 0 {
			if si := stripeOf(uint32(e >> 32)); si == 0 {
				s0.insertEntry(e)
			} else {
				rest[si-1].insertEntry(e)
			}
		}
	}
	m.rest.Store(rest)
	m.striped.Store(true)
}

// record returns the serialized record at ordinal, or nil if there is none.
// The slice aliases the map's storage. The caller has the map exclusively,
// or holds the lock of the stripe indexing the record.
func (m *ordinalMap) record(ordinal int32) []byte {
	if ordinal < 0 || int(ordinal) >= len(m.locs) {
		return nil
	}
	return m.recordAt(m.locs[ordinal], m.base)
}

// recordAt returns the record at a location, reading base pages from base.
func (m *ordinalMap) recordAt(loc uint64, base [][]byte) []byte {
	if loc == 0 {
		return nil
	}
	loc--
	var page []byte
	switch segment := int(loc >> 56); segment {
	case 0:
		page = base[(loc>>32)&0xFFFFFF]
	case frozenSegment:
		page = m.frozen[(loc>>32)&0xFFFFFF]
	default:
		page = m.stripe(segment - 1).pages[(loc>>32)&0xFFFFFF]
	}
	n, p := readVarUint(page, int(uint32(loc)))
	return page[p : p+int(n)]
}

// recordShared is record for use alongside concurrent adds.
func (m *ordinalMap) recordShared(ordinal int32) []byte {
	// Any stripe's lock keeps locs and the frozen pages in place; an
	// arena's page list only changes under its own stripe's lock. The bytes
	// of a written record never change.
	s := &m.s0
	s.mu.Lock()
	var loc uint64
	if ordinal >= 0 && int(ordinal) < len(m.locs) {
		loc = m.locs[ordinal]
	}
	if segment := int((loc - 1) >> 56); loc == 0 || segment == 0 || segment == 1 || segment == frozenSegment {
		defer s.mu.Unlock()
		return m.recordAt(loc, m.base)
	}
	s.mu.Unlock()
	s = m.stripe(int((loc-1)>>56) - 1)
	s.mu.Lock()
	defer s.mu.Unlock()
	return m.recordAt(loc, m.base)
}

func (m *ordinalMap) has(ordinal int32) bool {
	return ordinal >= 0 && int(ordinal) < len(m.locs) && m.locs[ordinal] != 0
}

// maxOrdinal returns the highest ordinal holding a record, or -1.
func (m *ordinalMap) maxOrdinal() int32 {
	for o := min(m.next.Load(), int32(len(m.locs))) - 1; o >= 0; o-- {
		if m.locs[o] != 0 {
			return o
		}
	}
	return -1
}

// get returns the ordinal of an identical record, or -1.
func (m *ordinalMap) get(b []byte) int32 {
	h := m.hash(b)
	s, _, _ := m.lockStripe(h)
	ordinal, _ := s.find(m, b, h)
	s.mu.Unlock()
	return ordinal
}

// find returns the ordinal of b, or -1 and the empty bucket where b belongs
// (-1 when the stripe has no table yet). The caller holds the stripe's lock
// or has the map exclusively.
func (s *stripeState) find(m *ordinalMap, b []byte, h uint32) (int32, int) {
	if len(s.buckets) == 0 {
		return -1, -1
	}
	mask := len(s.buckets) - 1
	for i := int(h) & mask; ; i = (i + 1) & mask {
		e := s.buckets[i]
		if e == 0 {
			return -1, i
		}
		if uint32(e>>32) == h {
			ordinal := int32(uint32(e)) - 1
			if bytes.Equal(m.record(ordinal), b) {
				return ordinal, i
			}
		}
	}
}

// errPhaseChanged is returned by getOrAssignGuarded when the guard changed:
// the engine stopped accepting the add.
var errPhaseChanged = errors.New("the engine's phase changed during the add")

// errOrdinalsExhausted is returned when a record is new and every ordinal
// Hollow supports is taken.
var errOrdinalsExhausted = fmt.Errorf("no ordinal left: a type holds at most %d records", maxOrdinal+1)

// getOrAssignGuarded returns the ordinal of b, storing it under a free
// ordinal if it is new, and also adds the ordinal to populated
// (when not nil), atomically and under the stripe's lock; the populated set
// grows with the map's table. When guard is not nil, the add changes
// nothing, and returns errPhaseChanged, unless guard holds want under the
// stripe's lock (see Engine.quiesce). It returns errOrdinalsExhausted,
// having changed nothing, when b is new and every ordinal is taken.
func (m *ordinalMap) getOrAssignGuarded(b []byte, populated *bitSet, guard *atomic.Uint64, want uint64) (ordinal int32, added bool, err error) {
	h := m.hash(b)
	ordinal, added, contended, err := m.assign(b, h, populated, guard, want)
	if contended && err == nil {
		m.split(guard, want) // after the add: split takes every lock
	}
	return ordinal, added, err
}

func (m *ordinalMap) assign(b []byte, h uint32, populated *bitSet, guard *atomic.Uint64, want uint64) (ordinal int32, added, contended bool, err error) {
	for {
		s, si, c := m.lockStripe(h)
		contended = contended || c
		if guard != nil && guard.Load() != want {
			s.mu.Unlock()
			return -1, false, contended, errPhaseChanged
		}
		ordinal, bucket := s.find(m, b, h)
		if ordinal >= 0 {
			if populated != nil && !populated.atomicSet(ordinal) {
				s.mu.Unlock()
				m.grow(ordinal, populated, guard, want)
				continue
			}
			s.mu.Unlock()
			return ordinal, false, contended, nil
		}
		// Hollow's ordinals have 29 bits: an ordinal above maxOrdinal is
		// never taken (ByteArrayOrdinalMap.assignOrdinal checks before
		// assigning too), so a full type refuses the record without
		// storing or marking anything.
		ordinal, ok := m.allocate(min(m.capacity(populated), maxOrdinal+1))
		if !ok {
			s.mu.Unlock()
			if ordinal > maxOrdinal {
				return -1, false, contended, errOrdinalsExhausted
			}
			m.grow(ordinal, populated, guard, want)
			continue // another goroutine may have added b meanwhile
		}
		page, offset := s.store(b)
		m.locs[ordinal] = packLoc(si+1, page, offset)
		s.insert(bucket, h, ordinal)
		if populated != nil {
			populated.atomicSet(ordinal)
		}
		s.mu.Unlock()
		return ordinal, true, contended, nil
	}
}

// capacity returns the number of ordinals the table, and populated when not
// nil, have room for. The caller holds a stripe's lock.
func (m *ordinalMap) capacity(populated *bitSet) int32 {
	n := len(m.locs)
	if populated != nil {
		n = min(n, len(populated.words)*64)
	}
	return int32(n)
}

// allocate takes the smallest free ordinal, or else the next never-used
// one, and returns it and true if it is below limit. Otherwise it takes
// nothing and returns that ordinal and false, for the caller to make room
// for and retry.
//
// An ordinal taken is always used, as in Java, whose assignOrdinal grows
// the table before it takes one. One handed back could stay unused below
// the ordinals taken meanwhile: the goroutines adding may add the record it
// was for and take no ordinal once it is back. So during concurrent adds
// the free list only shrinks.
func (m *ordinalMap) allocate(limit int32) (int32, bool) {
	if m.nfree.Load() > 0 {
		m.freeMu.Lock()
		if n := len(m.free); n > 0 {
			ordinal := m.free[n-1]
			if ordinal >= limit {
				m.freeMu.Unlock()
				return ordinal, false
			}
			m.free = m.free[:n-1]
			m.nfree.Store(int32(n - 1))
			m.freeMu.Unlock()
			return ordinal, true
		}
		m.freeMu.Unlock()
	}
	for {
		next := m.next.Load()
		if next >= limit {
			return next, false
		}
		if m.next.CompareAndSwap(next, next+1) {
			return next, true
		}
	}
}

// grow makes room for ordinal in the table and in populated (when not nil),
// with every stripe locked. It does nothing when guard (when not nil) no
// longer holds want; the caller's retry then finds that out.
func (m *ordinalMap) grow(ordinal int32, populated *bitSet, guard *atomic.Uint64, want uint64) {
	m.lockAll()
	defer m.unlockAll()
	if guard != nil && guard.Load() != want {
		return
	}
	m.growLocs(ordinal)
	if populated != nil {
		populated.grow(int32(len(m.locs)))
	}
}

// growLocs makes room for ordinal in the table, growing it as append
// grows a slice: doubling a small table, by a quarter a large one. The
// caller has the map exclusively or holds every stripe's lock.
func (m *ordinalMap) growLocs(ordinal int32) {
	if int(ordinal) < len(m.locs) {
		return
	}
	n := len(m.locs)
	if n < 4096 {
		n *= 2
	} else {
		n += n / 4
	}
	grown := make([]uint64, max(int(ordinal)+1, n, minLocs))
	copy(grown, m.locs)
	m.locs = grown
}

// insert puts an entry into the bucket find returned, growing the table
// when it gets too full.
func (s *stripeState) insert(bucket int, h uint32, ordinal int32) {
	if bucket < 0 {
		s.buckets = make([]uint64, minBuckets)
		bucket = int(h) & (minBuckets - 1)
	}
	s.buckets[bucket] = uint64(h)<<32 | uint64(uint32(ordinal+1))
	s.count++
	if int(s.count)*10 > len(s.buckets)*7 {
		s.rehash(len(s.buckets) * 2)
	}
}

// insertEntry inserts a bucket entry without checking for duplicates.
func (s *stripeState) insertEntry(e uint64) {
	if len(s.buckets) == 0 {
		s.buckets = make([]uint64, minBuckets)
	}
	mask := len(s.buckets) - 1
	i := int(uint32(e>>32)) & mask
	for s.buckets[i] != 0 {
		i = (i + 1) & mask
	}
	s.buckets[i] = e
	s.count++
	if int(s.count)*10 > len(s.buckets)*7 {
		s.rehash(len(s.buckets) * 2)
	}
}

// remove empties a bucket, moving the entries after it in its probe
// sequence back so that each stays reachable from its home bucket
// (backward-shift deletion).
func (s *stripeState) remove(bucket int) {
	mask := len(s.buckets) - 1
	hole := bucket
	for j := (hole + 1) & mask; s.buckets[j] != 0; j = (j + 1) & mask {
		home := int(uint32(s.buckets[j]>>32)) & mask
		// The entry at j may fill the hole when the hole lies on its probe
		// path, from home to j.
		if (j-home)&mask >= (j-hole)&mask {
			s.buckets[hole] = s.buckets[j]
			hole = j
		}
	}
	s.buckets[hole] = 0
	s.count--
}

// rehash moves the buckets into a table of the given size (a power of two).
func (s *stripeState) rehash(size int) {
	old := s.buckets
	s.buckets = make([]uint64, size)
	mask := size - 1
	for _, e := range old {
		if e == 0 {
			continue
		}
		i := int(uint32(e>>32)) & mask
		for s.buckets[i] != 0 {
			i = (i + 1) & mask
		}
		s.buckets[i] = e
	}
}

// store copies a record (VarInt length, then the bytes) into the stripe's
// arena and returns its page and offset. The caller holds the stripe's
// lock.
func (s *stripeState) store(b []byte) (page, offset int) {
	need := varUintSize(uint64(len(b))) + len(b)
	var buf []byte
	switch {
	case need > stripePageMax/4:
		// Large records get a page of their own.
		buf = make([]byte, need)
		page = len(s.pages)
		s.pages = append(s.pages, buf)
	case s.page >= 0 && int(s.used)+need <= len(s.pages[s.page]):
		page, offset = int(s.page), int(s.used)
		buf = s.pages[page]
		s.used += int32(need)
	default:
		size := stripePageMin
		if s.page >= 0 {
			size = min(2*len(s.pages[s.page]), stripePageMax)
		}
		// A record below the large-record threshold can still exceed the
		// next page in the growth sequence; the page must hold it.
		for size < need {
			size *= 2
		}
		buf = make([]byte, size)
		page = len(s.pages)
		s.pages = append(s.pages, buf)
		s.page, s.used = int32(page), int32(need)
	}
	w := appendVarUint(buf[offset:offset:len(buf)], uint64(len(b)))
	_ = append(w, b...)
	return page, offset
}

// arenaSize returns the bytes the stripe's arena holds.
func (s *stripeState) arenaSize() int {
	n := 0
	for i, page := range s.pages {
		if i == int(s.page) {
			n += int(s.used)
		} else {
			n += len(page)
		}
	}
	return n
}

// lockAll takes every stripe's lock, in order, which excludes every
// concurrent add. Stripe 0's lock is taken first: while it is held the map
// cannot split, so the stripes locked are all there are, and unlockAll
// releases the same ones.
func (m *ordinalMap) lockAll() {
	m.s0.mu.Lock()
	if rest := m.rest.Load(); rest != nil {
		for i := range rest {
			rest[i].mu.Lock()
		}
	}
}

func (m *ordinalMap) unlockAll() {
	if rest := m.rest.Load(); rest != nil {
		for i := range rest {
			rest[i].mu.Unlock()
		}
	}
	m.s0.mu.Unlock()
}

// put stores b under a given ordinal, as Java's ByteArrayOrdinalMap.put does
// when restoring. When b is already indexed under another ordinal the copy
// is stored but not indexed, so lookups keep returning the first one. Free
// ordinals must be recalculated afterwards (reserve). Exclusive.
func (m *ordinalMap) put(ordinal int32, b []byte) {
	m.storeBase(ordinal, b)
	m.next.Store(max(m.next.Load(), ordinal+1))
	h := m.hash(b)
	s := m.stripe(m.stripeIndex(h))
	if existing, bucket := s.find(m, b, h); existing < 0 {
		s.insert(bucket, h, ordinal)
	}
}

// reserve recalculates the free ordinals from the stored records: every
// ordinal below the highest one holding a record is free when empty.
// Exclusive.
func (m *ordinalMap) reserve() {
	next := m.maxOrdinal() + 1
	m.next.Store(next)
	m.free = m.free[:0]
	for o := next - 1; o >= 0; o-- {
		if m.locs[o] == 0 {
			m.free = append(m.free, o)
		}
	}
	m.nfree.Store(int32(len(m.free)))
}

// supersede stores b under ordinal in place of old, the record stored and
// indexed there: lookups find b under ordinal, and no longer find old. It
// marks ordinal in populated (when not nil). It reports false, changing
// nothing, when old is not indexed under ordinal or b is already indexed.
// When guard is not nil, it returns errPhaseChanged, changing nothing,
// unless guard holds want (see getOrAssignGuarded).
//
// It takes every stripe's lock, so it is safe alongside concurrent adds,
// but costs more than one: it serves the first cycle after a restore under
// a grown data model (restoredObjects), and undoing that cycle.
func (m *ordinalMap) supersede(ordinal int32, old, b []byte, populated *bitSet, guard *atomic.Uint64, want uint64) (bool, error) {
	m.lockAll()
	defer m.unlockAll()
	if guard != nil && guard.Load() != want {
		return false, errPhaseChanged
	}
	h := m.hash(b)
	si := m.stripeIndex(h)
	s := m.stripe(si)
	if existing, _ := s.find(m, b, h); existing >= 0 {
		return false, nil
	}
	ho := m.hash(old)
	so := m.stripe(m.stripeIndex(ho))
	found, bucket := so.find(m, old, ho)
	if found != ordinal {
		return false, nil
	}
	so.remove(bucket)
	_, bucket = s.find(m, b, h)
	page, offset := s.store(b)
	m.locs[ordinal] = packLoc(si+1, page, offset)
	s.insert(bucket, h, ordinal)
	if populated != nil {
		populated.grow(int32(len(m.locs)))
		populated.atomicSet(ordinal)
	}
	return true, nil
}

// freeLargestFirst reorders the free ordinals so that the largest is taken
// first, as Java's FreeOrdinalTracker hands out the holes of a restored
// state (refilled in ascending order and not sorted). Exclusive.
func (m *ordinalMap) freeLargestFirst() {
	slices.Reverse(m.free)
}

// storeBase appends b to the base pages and points ordinal at it.
// Exclusive.
func (m *ordinalMap) storeBase(ordinal int32, b []byte) {
	need := varUintSize(uint64(len(b))) + len(b)
	var page int
	switch {
	case need > pageSize/4:
		// Large records get a page of their own.
		m.base = append(m.base, make([]byte, 0, need))
		page = len(m.base) - 1
	case m.current >= 0 && len(m.base[m.current])+need <= pageSize:
		page = m.current
	default:
		capacity := pageSize
		if len(m.base) == 0 {
			// Small types stay small; append grows the first page.
			capacity = max(minBasePage, min(m.firstPage, pageSize))
		}
		m.base = append(m.base, make([]byte, 0, capacity))
		m.current = len(m.base) - 1
		page = m.current
	}
	off := len(m.base[page])
	buf := appendVarUint(m.base[page], uint64(len(b)))
	m.base[page] = append(buf, b...)
	m.growLocs(ordinal)
	m.locs[ordinal] = packLoc(0, page, off)
}

// relocate stores the record of ordinal from under ordinal to as well, and
// points lookups at to. Exclusive.
func (m *ordinalMap) relocate(from, to int32, rec []byte) {
	rec = append([]byte(nil), rec...) // storeBase may move the page rec aliases
	m.storeBase(to, rec)
	m.next.Store(max(m.next.Load(), to+1))
	h := m.hash(rec)
	s := m.stripe(m.stripeIndex(h))
	if len(s.buckets) == 0 {
		return
	}
	mask := len(s.buckets) - 1
	for i := int(h) & mask; s.buckets[i] != 0; i = (i + 1) & mask {
		if int32(uint32(s.buckets[i]))-1 == from {
			s.buckets[i] = uint64(h)<<32 | uint64(uint32(to+1))
			return
		}
	}
}

// compact keeps only the records whose ordinals are in keep, reclaiming
// their storage and returning every other ordinal to the free pool
// (ByteArrayOrdinalMap.compact). Kept records are rewritten in ordinal
// order into the base pages, which is the order blobs are written in.
// Exclusive.
func (m *ordinalMap) compact(keep *bitSet) {
	oldBase, oldLocs := m.base, m.locs
	m.firstPage = m.dataSize() // at least what the kept records take
	m.base, m.current = nil, -1
	defer func() { m.frozen = nil }() // read while copying the kept records
	// Room for the kept ordinals; the next cycle grows the table as it adds.
	last := int32(-1)
	for i := len(oldLocs) - 1; i >= 0; i-- {
		if oldLocs[i] != 0 && keep.get(int32(i)) {
			last = int32(i)
			break
		}
	}
	m.locs = make([]uint64, max(int(last)+1, minLocs))
	for i, loc := range oldLocs {
		if o := int32(i); loc != 0 && keep.get(o) {
			m.storeBase(o, m.recordAt(loc, oldBase))
		}
	}
	stripes := m.numStripesNow()
	kept := make([]int, stripes)
	total := 0
	for i := range stripes {
		for _, e := range m.stripe(i).buckets {
			if e != 0 && m.has(int32(uint32(e))-1) {
				kept[i]++
			}
		}
		total += kept[i]
	}
	// The entries of every stripe, gathered into stripe 0 when the map
	// returns to a single stripe.
	unsplit := stripes > 1 && total < unsplitBelow
	old := make([][]uint64, stripes)
	for i := range stripes {
		s := m.stripe(i)
		old[i] = s.buckets
		s.buckets, s.count = nil, 0
		s.pages, s.page, s.used = nil, -1, 0
	}
	if unsplit {
		m.rest.Store(nil)
		m.striped.Store(false)
		kept = []int{total}
	}
	for i := range len(kept) {
		if kept[i] == 0 {
			continue
		}
		size := minBuckets
		for size*7 < kept[i]*10 {
			size *= 2
		}
		s := m.stripe(i)
		s.buckets = make([]uint64, size)
		from := old[i : i+1]
		if unsplit {
			from = old
		}
		for _, buckets := range from {
			for _, e := range buckets {
				if e != 0 && m.has(int32(uint32(e))-1) {
					s.insertEntry(e)
				}
			}
		}
	}
	m.reserve()
}

// dataSize returns the bytes held in record pages.
func (m *ordinalMap) dataSize() int {
	n := 0
	for _, p := range m.base {
		n += len(p)
	}
	for _, p := range m.frozen {
		n += len(p)
	}
	for i := range m.numStripesNow() {
		n += m.stripe(i).arenaSize()
	}
	return n
}

// bucketCount returns the total size of the stripes' tables.
func (m *ordinalMap) bucketCount() int {
	n := 0
	for i := range m.numStripesNow() {
		n += len(m.stripe(i).buckets)
	}
	return n
}
