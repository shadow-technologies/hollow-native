// SPDX-License-Identifier: Apache-2.0

package write

import (
	"bytes"
	"errors"
	"maps"
	"strings"
	"sync"
	"sync/atomic"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

func guardTestEngine(t *testing.T) (*Engine, *typeState) {
	t.Helper()
	e := New()
	s, err := schema.Object("Item", []schema.Field{{Name: "id", Type: schema.Long}})
	if err != nil {
		t.Fatal(err)
	}
	if err := e.AddType(s); err != nil {
		t.Fatal(err)
	}
	return e, e.typeState("Item")
}

// A new record that would need an ordinal above Hollow's 29-bit maximum is
// refused before anything is stored or marked populated, as Java's
// ByteArrayOrdinalMap.assignOrdinal checks before assigning.
func TestAddBeyondMaxOrdinalStoresNothing(t *testing.T) {
	e, ts := guardTestEngine(t)
	if _, err := e.Add("Item", Record{"id": int64(1)}); err != nil {
		t.Fatal(err)
	}
	ts.ords.next.Store(maxOrdinal + 1) // as if every ordinal were taken
	_, err := e.Add("Item", Record{"id": int64(2)})
	if err == nil || !errors.Is(err, errOrdinalsExhausted) || !strings.Contains(err.Error(), "Item") {
		t.Fatalf("Add to a full type: err = %v, want errOrdinalsExhausted naming the type", err)
	}
	if n := e.PopulatedCount("Item"); n != 1 {
		t.Errorf("PopulatedCount = %d after the refused add, want 1", n)
	}
	if o, err := e.Lookup("Item", Record{"id": int64(2)}); err != nil || o != -1 {
		t.Errorf("Lookup of the refused record = %d, %v; want -1 (not stored)", o, err)
	}
	// An existing record needs no new ordinal and is still accepted.
	if o, err := e.Add("Item", Record{"id": int64(1)}); err != nil || o != 0 {
		t.Errorf("re-adding an existing record = %d, %v; want 0, nil", o, err)
	}
}

// An add that read the engine's phase before a write or the end of a cycle
// changes nothing when it reaches the ordinal map afterwards.
func TestAddFromAnEarlierPhaseIsRefused(t *testing.T) {
	e, ts := guardTestEngine(t)
	stale := e.phase.Load()
	if err := e.WriteSnapshot(new(bytes.Buffer)); err != nil {
		t.Fatal(err)
	}
	e.PrepareForNextCycle()
	if e.isWriting() {
		t.Fatal("the next cycle should accept records")
	}
	r := newObjectRecord(ts.layout)
	r.SetLong("id", 7)
	if _, err := ts.addIn(r.serialize(), stale); !errors.Is(err, ErrNotAcceptingRecords) {
		t.Fatalf("add from the previous cycle: err = %v, want ErrNotAcceptingRecords", err)
	}
	if n := e.PopulatedCount("Item"); n != 0 {
		t.Errorf("PopulatedCount = %d, want 0", n)
	}
	if o, err := e.Lookup("Item", Record{"id": int64(7)}); err != nil || o != -1 {
		t.Errorf("Lookup = %d, %v; want -1", o, err)
	}
	if _, err := e.Add("Item", Record{"id": int64(7)}); err != nil {
		t.Errorf("add in the current cycle: %v", err)
	}
}

// Writing while goroutines are still adding (a misuse) must not race with
// them: run with -race. Every add that succeeded is in the snapshot, and
// every other add was refused with ErrNotAcceptingRecords.
func TestWriteOverlappingAddsRefusesThem(t *testing.T) {
	for round := range 20 {
		e, _ := guardTestEngine(t)
		var (
			wg       sync.WaitGroup
			added    atomic.Int64
			started  = make(chan struct{})
			startOne sync.Once
		)
		for g := range 4 {
			wg.Add(1)
			go func() {
				defer wg.Done()
				for i := 0; ; i++ {
					_, err := e.Add("Item", Record{"id": int64(g<<32 | i)})
					if errors.Is(err, ErrNotAcceptingRecords) {
						return
					}
					if err != nil {
						t.Error(err)
						return
					}
					added.Add(1)
					if i == 100 {
						startOne.Do(func() { close(started) })
					}
				}
			}()
		}
		<-started
		var snapshot bytes.Buffer
		if err := e.WriteSnapshot(&snapshot); err != nil && !errors.Is(err, ErrAddDuringWrite) {
			t.Fatal(err)
		}
		wg.Wait()
		if got, want := e.PopulatedCount("Item"), int(added.Load()); got != want {
			t.Fatalf("round %d: %d records populated, %d adds succeeded", round, got, want)
		}
		// Write again, without the report of overlapping adds, to compare.
		e.overlapped.Store(false)
		var again bytes.Buffer
		if err := e.WriteSnapshot(&again); err != nil {
			t.Fatal(err)
		}
		if !bytes.Equal(snapshot.Bytes(), again.Bytes()) {
			t.Fatalf("round %d: refused adds changed the state after the write", round)
		}
		e.PrepareForNextCycle()
	}
}

// An add that started before the cycle's first write and is refused because
// of it makes the cycle's writes fail with ErrAddDuringWrite, until the next
// cycle. An add refused because the cycle ended does not.
func TestAddOverlappingAWriteFailsTheCyclesWrites(t *testing.T) {
	e, ts := guardTestEngine(t)
	if _, err := e.Add("Item", Record{"id": int64(1)}); err != nil {
		t.Fatal(err)
	}
	before := e.phase.Load()
	if err := e.WriteSnapshot(new(bytes.Buffer)); err != nil {
		t.Fatalf("write with no add overlapping it: %v", err)
	}
	r := newObjectRecord(ts.layout)
	r.SetLong("id", 2)
	if _, err := ts.addIn(r.serialize(), before); !errors.Is(err, ErrNotAcceptingRecords) {
		t.Fatalf("add overlapping the write: err = %v, want ErrNotAcceptingRecords", err)
	}
	for name, write := range map[string]func() error{
		"snapshot":      func() error { return e.WriteSnapshot(new(bytes.Buffer)) },
		"delta":         func() error { return e.WriteDelta(new(bytes.Buffer)) },
		"reverse delta": func() error { return e.WriteReverseDelta(new(bytes.Buffer)) },
		"header":        func() error { return e.WriteHeader(new(bytes.Buffer)) },
	} {
		if err := write(); !errors.Is(err, ErrAddDuringWrite) {
			t.Errorf("%s after an overlapping add: err = %v, want ErrAddDuringWrite", name, err)
		}
	}
	e.PrepareForNextCycle()
	// The refused add of the previous cycle, refused again now that the
	// cycle has ended, is not an overlap with this cycle's writes.
	if _, err := ts.addIn(r.serialize(), before); !errors.Is(err, ErrNotAcceptingRecords) {
		t.Fatalf("add from the previous cycle: err = %v, want ErrNotAcceptingRecords", err)
	}
	if _, err := e.Add("Item", Record{"id": int64(3)}); err != nil {
		t.Fatal(err)
	}
	if err := e.WriteSnapshot(new(bytes.Buffer)); err != nil {
		t.Fatalf("write in the next cycle: %v", err)
	}
}

// AddStruct adds the records a struct references in the cycle it started
// in: each of its adds, collections included, is refused once that cycle
// has ended, so a struct is never split over two cycles.
func TestStructAddsArePinnedToTheirCycle(t *testing.T) {
	e := New()
	type Item struct {
		ID   int64
		Tags []string
	}
	if _, err := AddStruct(e, Item{ID: 1, Tags: []string{"a"}}); err != nil {
		t.Fatal(err)
	}
	stale := cycleAdder{e, e.phase.Load()}
	if err := e.WriteSnapshot(new(bytes.Buffer)); err != nil {
		t.Fatal(err)
	}
	e.PrepareForNextCycle()
	counts := func() map[string]int {
		c := map[string]int{}
		for _, name := range []string{"Item", "ListOfString", "String"} {
			c[name] = e.PopulatedCount(name)
		}
		return c
	}
	before := counts()
	str, err := e.NewObjectRecord("String")
	if err != nil {
		t.Fatal(err)
	}
	str.SetString("value", "b")
	if _, err := stale.AddObject(str); !errors.Is(err, ErrNotAcceptingRecords) {
		t.Errorf("AddObject from the previous cycle: err = %v", err)
	}
	if _, err := stale.AddList("ListOfString", []Ref{0}); !errors.Is(err, ErrNotAcceptingRecords) {
		t.Errorf("AddList from the previous cycle: err = %v", err)
	}
	if got := counts(); !maps.Equal(got, before) {
		t.Errorf("populated counts changed from %v to %v", before, got)
	}
}
