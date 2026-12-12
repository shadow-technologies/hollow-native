// SPDX-License-Identifier: Apache-2.0

package write

import (
	"bytes"
	"fmt"
	"runtime"
	"sync"
	"testing"
)

func TestOrdinalMapDeduplicates(t *testing.T) {
	m := newOrdinalMap()
	a, added := m.getOrAssign([]byte("alpha"))
	if a != 0 || !added {
		t.Fatalf("first record = %d, added %t", a, added)
	}
	b, _ := m.getOrAssign([]byte("beta"))
	again, added := m.getOrAssign([]byte("alpha"))
	if again != a || added || b != 1 {
		t.Fatalf("alpha again = %d (added %t), beta = %d", again, added, b)
	}
	if got := m.get([]byte("beta")); got != b {
		t.Fatalf("get(beta) = %d", got)
	}
	if got := m.get([]byte("gamma")); got != -1 {
		t.Fatalf("get(gamma) = %d, want -1", got)
	}
	// The empty record is a record like any other.
	if e, _ := m.getOrAssign(nil); e != 2 || m.get([]byte{}) != 2 {
		t.Fatalf("empty record = %d", e)
	}
}

func TestOrdinalMapGrows(t *testing.T) {
	m := newOrdinalMap()
	const n = 200_000
	big := bytes.Repeat([]byte("x"), pageSize) // a record larger than a page
	for i := range n {
		rec := []byte(fmt.Sprintf("record-%d", i))
		if i == n/2 {
			rec = append(rec, big...)
		}
		if o, added := m.getOrAssign(rec); o != int32(i) || !added {
			t.Fatalf("record %d got ordinal %d (added %t)", i, o, added)
		}
	}
	for i := range n {
		rec := []byte(fmt.Sprintf("record-%d", i))
		if i == n/2 {
			rec = append(rec, big...)
		}
		if o := m.get(rec); o != int32(i) {
			t.Fatalf("get(record %d) = %d after growth", i, o)
		}
		if !bytes.Equal(m.record(int32(i)), rec) {
			t.Fatalf("record(%d) differs", i)
		}
	}
	if m.maxOrdinal() != n-1 || m.bucketCount() < n {
		t.Fatalf("maxOrdinal %d, %d buckets for %d records", m.maxOrdinal(), m.bucketCount(), n)
	}
}

// TestOrdinalMapHashCollisions stores records whose 32-bit hashes collide:
// the map must still tell them apart by their bytes.
func TestOrdinalMapHashCollisions(t *testing.T) {
	m := newOrdinalMap()
	seen := map[uint32][]byte{}
	var a, b []byte
	for i := 0; a == nil; i++ {
		rec := []byte(fmt.Sprintf("k%d", i))
		h := m.hash(rec)
		if other, ok := seen[h]; ok {
			a, b = other, rec
		}
		seen[h] = rec
	}
	oa, _ := m.getOrAssign(a)
	ob, added := m.getOrAssign(b)
	if oa == ob || !added {
		t.Fatalf("colliding records share ordinal %d", oa)
	}
	if m.get(a) != oa || m.get(b) != ob {
		t.Fatalf("lookups of colliding records = %d, %d; want %d, %d", m.get(a), m.get(b), oa, ob)
	}
	// Compaction keeps the colliding pair apart.
	keep := &bitSet{}
	keep.set(oa)
	keep.set(ob)
	m.compact(keep)
	if m.get(a) != oa || m.get(b) != ob {
		t.Fatalf("after compaction lookups = %d, %d", m.get(a), m.get(b))
	}
}

func TestOrdinalMapCompactFreesOrdinalsSmallestFirst(t *testing.T) {
	m := newOrdinalMap()
	for i := range 6 {
		m.getOrAssign([]byte{byte(i)})
	}
	keep := &bitSet{}
	for _, o := range []int32{1, 4} {
		keep.set(o)
	}
	m.compact(keep)
	if m.get([]byte{0}) != -1 || m.get([]byte{1}) != 1 || m.get([]byte{4}) != 4 {
		t.Fatalf("compaction kept the wrong records")
	}
	// Free ordinals below the highest kept one are reused smallest first,
	// then new ones follow.
	for _, want := range []int32{0, 2, 3, 5, 6} {
		if o, _ := m.getOrAssign([]byte{byte(100 + want)}); o != want {
			t.Fatalf("new record got ordinal %d, want %d", o, want)
		}
	}
}

// TestOrdinalMapConcurrent adds overlapping records from many goroutines,
// growing the tables and splitting the map while they run: every distinct
// record gets one ordinal, ordinals are dense, the populated set marks
// exactly them, and every record reads back, during the adds and after.
func TestOrdinalMapConcurrent(t *testing.T) {
	for _, splitEarly := range []bool{false, true} {
		m := newOrdinalMap()
		var populated bitSet
		const goroutines, n = 16, 20000
		records := make([][]byte, n)
		for i := range records {
			records[i] = []byte(fmt.Sprintf("record %d", i))
		}
		got := make([][]int32, goroutines)
		var wg sync.WaitGroup
		for g := range goroutines {
			wg.Add(1)
			go func() {
				defer wg.Done()
				got[g] = make([]int32, n)
				for k := range n {
					i := (k*7919 + g*104729) % n // each goroutine in its own order
					o, _ := m.getOrAssignMarked(records[i], &populated)
					got[g][i] = o
					// The ordinal an add returns holds the record while
					// others add, split the map and grow its tables.
					if k%16 == g%16 && !bytes.Equal(m.recordShared(o), records[i]) {
						t.Errorf("ordinal %d of record %d reads %q", o, i, m.recordShared(o))
						return
					}
					if splitEarly && g == 0 && k == 100 {
						m.split(nil, 0)
					}
				}
			}()
		}
		wg.Wait()
		if t.Failed() {
			return
		}
		if !m.striped.Load() {
			t.Fatalf("splitEarly=%v: the map did not split under contention", splitEarly)
		}
		for i := range n {
			for g := range goroutines {
				if got[g][i] != got[0][i] {
					t.Fatalf("record %d: ordinals %d and %d", i, got[0][i], got[g][i])
				}
			}
		}
		checkOrdinalMap(t, m, &populated, records, got[0])
		// Compaction after a concurrent cycle keeps every record under its
		// ordinal.
		m.compact(&populated)
		checkOrdinalMap(t, m, &populated, records, got[0])
	}
}

// TestOrdinalMapSingleGoroutineStaysUnsplit checks that a map populated
// from one goroutine never splits, so it works as a single-threaded map.
func TestOrdinalMapSingleGoroutineStaysUnsplit(t *testing.T) {
	m := newOrdinalMap()
	var populated bitSet
	for i := range 10000 {
		if o, _ := m.getOrAssignMarked([]byte(fmt.Sprint(i)), &populated); o != int32(i) {
			t.Fatalf("record %d got ordinal %d", i, o)
		}
	}
	if m.striped.Load() {
		t.Fatalf("a map used from one goroutine split")
	}
}

// TestOrdinalMapRecordLargerThanNextPage stores records that are below the
// large-record threshold but larger than the page the arena would allocate
// next, at every point of the page growth sequence.
func TestOrdinalMapRecordLargerThanNextPage(t *testing.T) {
	for _, size := range []int{stripePageMin - 1, stripePageMin, stripePageMin + 1, 3 * stripePageMin, stripePageMax/4 - 1, stripePageMax / 4} {
		m := newOrdinalMap()
		var want [][]byte
		for i := 0; i < 40; i++ {
			// Alternate small and large records so a large one often
			// arrives when the current page is nearly full.
			n := size
			if i%2 == 0 {
				n = 7
			}
			rec := bytes.Repeat([]byte{byte(i + 1)}, n)
			ordinal, _ := m.getOrAssign(rec)
			if int(ordinal) != len(want) {
				t.Fatalf("size %d: record %d got ordinal %d", size, i, ordinal)
			}
			want = append(want, rec)
		}
		for ordinal, rec := range want {
			if got := m.record(int32(ordinal)); !bytes.Equal(got, rec) {
				t.Fatalf("size %d: ordinal %d holds %d bytes, want %d", size, ordinal, len(got), len(rec))
			}
		}
	}
}

// TestOrdinalMapConcurrentBoundarySizes adds records of every size around
// the arena's page sizes and large-record thresholds (and the base pages',
// which compaction writes) from many goroutines, over several cycles of
// compaction: the map splits under contention, returns to one stripe when
// compaction finds it small, and splits again. Every record keeps one
// ordinal and reads back intact.
func TestOrdinalMapConcurrentBoundarySizes(t *testing.T) {
	var sizes []int
	for _, b := range []int{0, 1, 127, 128, stripePageMin, stripePageMax / 4, stripePageMax / 2, stripePageMax, pageSize / 4, pageSize} {
		for d := -2; d <= 2; d++ {
			if n := b + d - 3; n >= 0 { // minus the VarInt length prefix
				sizes = append(sizes, n)
			}
		}
	}
	record := func(cycle, i int) []byte {
		n := 5 + i%20
		if i < 3*len(sizes) {
			n = sizes[i%len(sizes)]
		}
		rec := bytes.Repeat([]byte{byte(i), byte(i >> 8)}, n/2+1)[:n]
		// Some records survive every cycle, the others change.
		if i%3 != 0 {
			rec = append(rec, byte(cycle))
		}
		return append(rec, byte(i>>16), byte(i>>8), byte(i))
	}
	m := newOrdinalMap()
	var populated bitSet
	const goroutines = 8
	for cycle := range 4 {
		count := unsplitBelow + 1000
		if cycle == 2 {
			count = 40 // a small cycle: compaction returns the map to one stripe
		}
		got := make([][]int32, goroutines)
		var wg sync.WaitGroup
		for g := range goroutines {
			wg.Add(1)
			go func() {
				defer wg.Done()
				got[g] = make([]int32, count)
				for k := range count {
					i := (k*31 + g*7) % count
					o, _ := m.getOrAssignMarked(record(cycle, i), &populated)
					got[g][i] = o
					if g == 0 && k == 30 {
						m.split(nil, 0) // split mid-cycle, whether or not adds contended yet
					}
					// Reads alongside the adds.
					if r := m.recordShared(o); !bytes.Equal(r, record(cycle, i)) {
						t.Errorf("cycle %d: ordinal %d reads %d bytes, want record %d", cycle, o, len(r), i)
						return
					}
				}
			}()
		}
		wg.Wait()
		seen := map[int32]int{}
		for i := range count {
			o := got[0][i]
			for g := range goroutines {
				if got[g][i] != o {
					t.Fatalf("cycle %d: record %d has ordinals %d and %d", cycle, i, o, got[g][i])
				}
			}
			if j, dup := seen[o]; dup {
				t.Fatalf("cycle %d: records %d and %d share ordinal %d", cycle, j, i, o)
			}
			seen[o] = i
			if !populated.get(o) || !bytes.Equal(m.record(o), record(cycle, i)) {
				t.Fatalf("cycle %d: ordinal %d is not record %d", cycle, o, i)
			}
		}
		if populated.cardinality() != count {
			t.Fatalf("cycle %d: %d populated, want %d", cycle, populated.cardinality(), count)
		}
		if !m.striped.Load() {
			t.Fatalf("cycle %d: the map did not split", cycle)
		}
		m.compact(&populated)
		if small := cycle == 2; m.striped.Load() == small {
			t.Fatalf("cycle %d: after compaction of %d records the map is split: %v", cycle, count, m.striped.Load())
		}
		for i := range count {
			if o := got[0][i]; m.get(record(cycle, i)) != o || !bytes.Equal(m.record(o), record(cycle, i)) {
				t.Fatalf("cycle %d: after compaction record %d is lost", cycle, i)
			}
		}
		populated.clearAll()
		populated.grow(int32(len(m.locs)))
	}
}

// checkOrdinalMap checks the state of a map populated from empty with
// records, which were added under ordinals (records[i] under ordinals[i]):
// every record holds its own ordinal, is indexed once and is marked in
// populated, and no ordinal was handed out without ending up holding one of
// the records, so the ordinals are exactly 0 to len(records)-1.
func checkOrdinalMap(t *testing.T, m *ordinalMap, populated *bitSet, records [][]byte, ordinals []int32) {
	t.Helper()
	seen := map[int32]int{}
	for i, rec := range records {
		o := ordinals[i]
		if j, dup := seen[o]; dup {
			t.Fatalf("records %d and %d share ordinal %d", j, i, o)
		}
		seen[o] = i
		if !bytes.Equal(m.record(o), rec) {
			t.Fatalf("ordinal %d reads %q, want %q", o, m.record(o), rec)
		}
		if got := m.get(rec); got != o {
			t.Fatalf("get(%q) = %d, want %d", rec, got, o)
		}
		if populated != nil && !populated.get(o) {
			t.Fatalf("ordinal %d of %q is not populated", o, rec)
		}
	}
	stored, indexed := 0, 0
	for o := range int32(len(m.locs)) {
		if m.has(o) {
			stored++
		}
	}
	for i := range m.numStripesNow() {
		indexed += int(m.stripe(i).count)
	}
	n := len(records)
	if stored != n || indexed != n {
		t.Fatalf("%d records stored and %d indexed, want %d", stored, indexed, n)
	}
	if populated != nil && populated.cardinality() != n {
		t.Fatalf("%d ordinals populated, want %d", populated.cardinality(), n)
	}
	if m.maxOrdinal() != int32(n-1) || m.next.Load() != int32(n) || len(m.free) != 0 {
		t.Fatalf("max ordinal %d, next %d, free %v; want %d dense ordinals", m.maxOrdinal(), m.next.Load(), m.free, n)
	}
}

// TestOrdinalMapConcurrentAtCapacity has goroutines add the same few new
// records at the moment the ordinal table is full, so that several of them
// find it full together and make room. The ordinals must stay dense: an
// ordinal handed to a goroutine that then finds its record added by another
// must not be left unused below the ordinals assigned meanwhile.
func TestOrdinalMapConcurrentAtCapacity(t *testing.T) {
	rounds := 1000
	if testing.Short() {
		rounds = 100
	}
	const goroutines = 8
	for round := range rounds {
		full := minLocs << (round % 6) // the table holds exactly this many
		fresh := 1 + round/6%4
		m := newOrdinalMap()
		var populated bitSet
		records := make([][]byte, full+fresh)
		ordinals := make([]int32, full+fresh)
		for i := range records {
			records[i] = []byte(fmt.Sprintf("record %d", i))
		}
		for i := range full {
			ordinals[i], _ = m.getOrAssignMarked(records[i], &populated)
		}
		if m.next.Load() != int32(len(m.locs)) {
			t.Fatalf("%d records fill %d ordinals", full, len(m.locs))
		}
		got := make([][]int32, goroutines)
		start := make(chan struct{})
		var wg sync.WaitGroup
		for g := range goroutines {
			wg.Add(1)
			go func() {
				defer wg.Done()
				got[g] = make([]int32, fresh)
				<-start
				for k := range fresh {
					i := (k + g) % fresh
					got[g][i], _ = m.getOrAssignMarked(records[full+i], &populated)
				}
			}()
		}
		close(start)
		wg.Wait()
		for i := range fresh {
			for g := range goroutines {
				if got[g][i] != got[0][i] {
					t.Fatalf("round %d: record %d got ordinals %d and %d", round, full+i, got[0][i], got[g][i])
				}
			}
			ordinals[full+i] = got[0][i]
		}
		checkOrdinalMap(t, m, &populated, records, ordinals)
	}
}

// TestOrdinalMapFullTableInterleaving replays the interleaving that left
// ordinals unused: goroutine A adds record b when the ordinal table is
// full, and before A has made room, another goroutine makes room and adds
// b. A must not have taken an ordinal it then leaves unused: here, one it
// would give back to the free list after b got the next ordinal, a hole
// below the ordinals assigned meanwhile. The free list's lock is held so
// that A, if it ever gives an ordinal back, stops before it does.
func TestOrdinalMapFullTableInterleaving(t *testing.T) {
	m := newOrdinalMap()
	var populated bitSet
	records := make([][]byte, minLocs+1)
	ordinals := make([]int32, len(records))
	for i := range records {
		records[i] = []byte(fmt.Sprintf("record %d", i))
	}
	for i := range minLocs {
		ordinals[i], _ = m.getOrAssignMarked(records[i], &populated)
	}
	if m.next.Load() != int32(len(m.locs)) {
		t.Fatalf("%d records fill %d ordinals", minLocs, len(m.locs))
	}
	b := records[minLocs]
	m.freeMu.Lock()
	done := make(chan int32)
	go func() { // A
		o, _ := m.getOrAssignMarked(b, &populated)
		done <- o
	}()
	for m.next.Load() == minLocs { // until A has taken an ordinal
		runtime.Gosched()
	}
	m.grow(minLocs, &populated, nil, 0) // as another goroutine adding would
	o, _ := m.getOrAssignMarked(b, &populated)
	m.freeMu.Unlock()
	if a := <-done; a != o {
		t.Fatalf("b got ordinals %d and %d", a, o)
	}
	ordinals[minLocs] = o
	checkOrdinalMap(t, m, &populated, records, ordinals)
}

// BenchmarkOrdinalMapAssign adds 100,000 distinct records to a new map from
// one goroutine, marking them populated, then adds them all again (lookups
// of existing records). ns/op is per add.
func BenchmarkOrdinalMapAssign(b *testing.B) {
	const n = 100_000
	records := make([][]byte, n)
	for i := range records {
		records[i] = []byte(fmt.Sprintf("record %d of the benchmark", i))
	}
	b.ResetTimer()
	for range b.N {
		m := newOrdinalMap()
		var populated bitSet
		for _, rec := range records {
			m.getOrAssignMarked(rec, &populated)
		}
		for _, rec := range records {
			m.getOrAssignMarked(rec, &populated)
		}
	}
	b.ReportMetric(float64(b.Elapsed().Nanoseconds())/float64(b.N*2*n), "ns/add")
}

// TestOrdinalMapConcurrentReusesFreeOrdinals adds records from many
// goroutines after a compaction freed every other ordinal, with a
// population set that has no room yet, so that the first adds find it full
// with free ordinals at hand: the records kept keep their ordinals, the new
// ones take the free ordinals and then new ones, and the ordinals stay
// dense.
func TestOrdinalMapConcurrentReusesFreeOrdinals(t *testing.T) {
	rounds := 600
	if testing.Short() {
		rounds = 60
	}
	const goroutines = 8
	for round := range rounds {
		n := 16 << (round % 6)
		m := newOrdinalMap()
		keep := &bitSet{}
		var records [][]byte
		var ordinals []int32
		for i := range n {
			rec := []byte(fmt.Sprintf("old %d", i))
			o, _ := m.getOrAssign(rec)
			if i%2 == 0 {
				keep.set(o)
				records, ordinals = append(records, rec), append(ordinals, o)
			}
		}
		m.compact(keep)
		kept, holes := len(records), int(m.nfree.Load())
		for i := range holes + round%5 {
			records = append(records, []byte(fmt.Sprintf("new %d", i)))
		}
		var populated bitSet
		got := make([][]int32, goroutines)
		start := make(chan struct{})
		var wg sync.WaitGroup
		for g := range goroutines {
			wg.Add(1)
			go func() {
				defer wg.Done()
				got[g] = make([]int32, len(records))
				<-start
				for k := range records {
					i := (k*7919 + g*104729) % len(records) // a permutation: 7919 is a prime above len(records)
					got[g][i], _ = m.getOrAssignMarked(records[i], &populated)
				}
			}()
		}
		close(start)
		wg.Wait()
		for i := range records {
			for g := range goroutines {
				if got[g][i] != got[0][i] {
					t.Fatalf("round %d: record %q got ordinals %d and %d", round, records[i], got[0][i], got[g][i])
				}
			}
			if i < kept && got[0][i] != ordinals[i] {
				t.Fatalf("round %d: kept record %q moved from ordinal %d to %d", round, records[i], ordinals[i], got[0][i])
			}
		}
		checkOrdinalMap(t, m, &populated, records, got[0])
	}
}

// getOrAssign is getOrAssignGuarded without a population set or a guard.
func (m *ordinalMap) getOrAssign(b []byte) (ordinal int32, added bool) {
	return m.getOrAssignMarked(b, nil)
}

// getOrAssignMarked is getOrAssignGuarded without a guard.
func (m *ordinalMap) getOrAssignMarked(b []byte, populated *bitSet) (ordinal int32, added bool) {
	ordinal, added, err := m.getOrAssignGuarded(b, populated, nil, 0)
	if err != nil {
		panic(err)
	}
	return ordinal, added
}

// Removing a bucket keeps every other entry reachable from its home bucket,
// across clusters of colliding hashes and the wrap at the table's end.
func TestStripeRemoveKeepsEntriesReachable(t *testing.T) {
	for seed := range 50 {
		var s stripeState
		s.buckets = make([]uint64, 64)
		live := map[uint64]bool{}
		// Hashes crowd a few home buckets, some near the end of the table.
		for i := range 40 {
			h := uint32((seed*7+i*i)%5*13 + 50)
			e := uint64(h)<<32 | uint64(i+1)
			s.insertEntry(e)
			live[e] = true
		}
		for i := 0; i < 40; i += 1 + (seed+i)%3 {
			mask := len(s.buckets) - 1
			for b, e := range s.buckets {
				if e != 0 && int32(uint32(e))-1 == int32(i) {
					s.remove(b)
					delete(live, e)
					break
				}
			}
			for e := range live {
				for b := int(uint32(e>>32)) & mask; ; b = (b + 1) & mask {
					if s.buckets[b] == e {
						break
					}
					if s.buckets[b] == 0 {
						t.Fatalf("seed %d: after removing %d, entry %x is unreachable", seed, i, e)
					}
				}
			}
			if int(s.count) != len(live) {
				t.Fatalf("seed %d: count %d, %d entries", seed, s.count, len(live))
			}
		}
	}
}
