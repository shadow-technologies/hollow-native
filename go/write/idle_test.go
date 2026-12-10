// SPDX-License-Identifier: Apache-2.0

package write

import (
	"fmt"
	"runtime"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

// heapPerTinyType returns the heap an engine holds per type, for a model of
// many types with one small record each, after a few cycles.
func heapPerTinyType(t *testing.T, concurrent bool) float64 {
	const types = 400
	var before, after runtime.MemStats
	runtime.GC()
	runtime.ReadMemStats(&before)
	e := New()
	for i := range types {
		s, err := schema.Object(fmt.Sprintf("T%d", i), []schema.Field{{Name: "id", Type: schema.Long}})
		if err != nil {
			t.Fatal(err)
		}
		if err := e.AddType(s); err != nil {
			t.Fatal(err)
		}
	}
	for cycle := range 3 {
		for i := range types {
			name := fmt.Sprintf("T%d", i)
			if concurrent {
				ts := e.typeState(name)
				ts.ords.split(nil, 0) // as if adds had contended
			}
			if _, err := e.Add(name, Record{"id": int64(cycle)}); err != nil {
				t.Fatal(err)
			}
		}
		e.phase.Store(phaseWriting) // as after writing the cycle's blobs
		e.PrepareForNextCycle()
	}
	runtime.GC()
	runtime.ReadMemStats(&after)
	runtime.KeepAlive(e)
	return float64(after.HeapAlloc-before.HeapAlloc) / types
}

// TestIdleCostPerType bounds the memory a small type costs between cycles,
// populated from one goroutine or from several (whose adds split its
// ordinal map): a data model can have hundreds of tiny types. Before the
// map was made concurrent a type cost about 5.2 KiB here.
func TestIdleCostPerType(t *testing.T) {
	for _, concurrent := range []bool{false, true} {
		perType := heapPerTinyType(t, concurrent)
		t.Logf("concurrent=%v: %.0f bytes per type", concurrent, perType)
		if perType > 3<<10 {
			t.Errorf("concurrent=%v: a type with one record holds %.0f bytes, want at most 3 KiB", concurrent, perType)
		}
	}
}
