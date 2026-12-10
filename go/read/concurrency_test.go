// SPDX-License-Identifier: Apache-2.0

package read_test

import (
	"bytes"
	"sync"
	"testing"
)

// Readers of an engine may run while a copy of it applies a delta: the copy
// replaces the states it changes and never writes to the ones it shares.
// Run with -race.
func TestReadersOfAnEngineRunWhileACopyAppliesADelta(t *testing.T) {
	engine := loadSnapshot(t, "snapshot-1.bin", nil)
	want := dumpEngine(engine)
	delta := fixture(t, "delta-1-2.bin")

	var wg sync.WaitGroup
	stop := make(chan struct{})
	for range 4 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for {
				select {
				case <-stop:
					return
				default:
				}
				if got := dumpEngine(engine); got != want {
					t.Errorf("reader saw the engine change under it")
					return
				}
			}
		}()
	}
	for range 20 {
		next := engine
		if err := next.ApplyDelta(bytes.NewReader(delta)); err != nil {
			t.Fatalf("ApplyDelta() error = %v", err)
		}
	}
	close(stop)
	wg.Wait()
}
