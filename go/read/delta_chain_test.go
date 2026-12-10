// SPDX-License-Identifier: Apache-2.0

package read_test

import (
	"bytes"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/checksum"
	"github.com/shadow-technologies/hollow-native/go/read"
)

// TestApplyLargeDeltaChainMatchesSnapshots applies a delta chain large
// enough for types and shards to be rebuilt concurrently, under several
// GOMAXPROCS settings, and checks that after every delta the state is the
// one the corresponding snapshot holds, type by type.
func TestApplyLargeDeltaChainMatchesSnapshots(t *testing.T) {
	if testing.Short() {
		t.Skip("produces a large chain")
	}
	dir, err := produceCatalogChain(t.TempDir(), 6000)
	if err != nil {
		t.Fatal(err)
	}
	load := func(name string) read.Engine {
		t.Helper()
		data, err := os.ReadFile(filepath.Join(dir, name))
		if err != nil {
			t.Fatal(err)
		}
		e, err := read.ReadSnapshot(bytes.NewReader(data))
		if err != nil {
			t.Fatalf("%s: %v", name, err)
		}
		return e
	}
	for _, procs := range []int{1, 2, runtime.NumCPU()} {
		t.Run(fmt.Sprintf("GOMAXPROCS=%d", procs), func(t *testing.T) {
			defer runtime.GOMAXPROCS(runtime.GOMAXPROCS(procs))
			engine := load("snapshot-1")
			for v := 2; ; v++ {
				data, err := os.ReadFile(filepath.Join(dir, fmt.Sprintf("delta-%d-%d", v-1, v)))
				if os.IsNotExist(err) {
					if v < 4 {
						t.Fatalf("chain ends at version %d", v-1)
					}
					break
				}
				if err != nil {
					t.Fatal(err)
				}
				if err := engine.ApplyDelta(bytes.NewReader(data)); err != nil {
					t.Fatalf("delta to %d: %v", v, err)
				}
				want := load(fmt.Sprintf("snapshot-%d", v))
				for _, wt := range want.Types {
					gt, ok := engine.Type(wt.Schema.Name)
					if !ok {
						t.Fatalf("version %d: type %s missing", v, wt.Schema.Name)
					}
					if got, want := checksum.ForType(gt), checksum.ForType(wt); got != want {
						t.Errorf("version %d: type %s checksum %d, snapshot %d", v, wt.Schema.Name, got, want)
					}
				}
			}
		})
	}
}
