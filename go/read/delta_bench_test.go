// SPDX-License-Identifier: Apache-2.0

package read_test

import (
	"bufio"
	"bytes"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/parity/godriver"
	"github.com/shadow-technologies/hollow-native/go/parity/scenario"
	"github.com/shadow-technologies/hollow-native/go/read"
)

// The delta benchmarks run over the dataset of the parity suite's
// performance comparison (the catalog model: references, lists, sets and
// maps; four cycles of adds, modifications and removals).
//
// HOLLOW_BENCH_BLOBS names a directory of blobs to use instead (for example
// one produced by the Java reference driver: `java -jar
// parity/build/hollow-parity-java.jar produce --scenario DIR --out BLOBS`).
// Otherwise the Go driver produces HOLLOW_BENCH_RECORDS (default 20000)
// records into a temporary directory once per test binary.
var benchChain struct {
	once     sync.Once
	snapshot []byte
	deltas   [][]byte
	err      error
}

func loadBenchChain(b *testing.B) ([]byte, [][]byte) {
	b.Helper()
	benchChain.once.Do(func() {
		dir := os.Getenv("HOLLOW_BENCH_BLOBS")
		if dir == "" {
			records := 20000
			if s := os.Getenv("HOLLOW_BENCH_RECORDS"); s != "" {
				n, err := strconv.Atoi(s)
				if err != nil {
					benchChain.err = fmt.Errorf("HOLLOW_BENCH_RECORDS: %w", err)
					return
				}
				records = n
			}
			tmp, err := os.MkdirTemp("", "hollow-delta-bench-")
			if err != nil {
				benchChain.err = err
				return
			}
			defer os.RemoveAll(tmp)
			if dir, err = produceCatalogChain(tmp, records); err != nil {
				benchChain.err = err
				return
			}
		}
		benchChain.snapshot, benchChain.deltas, benchChain.err = readBenchChain(dir)
	})
	if benchChain.err != nil {
		b.Fatal(benchChain.err)
	}
	return benchChain.snapshot, benchChain.deltas
}

// produceCatalogChain produces with the Go driver, under dir, the blobs of
// the performance comparison's catalog scenario with the given number of
// top-level records, and returns the blob directory.
func produceCatalogChain(dir string, records int) (string, error) {
	gen := scenario.GenOptions{Seed: 42, Records: records, Cycles: 4, AddRate: 0.03, ModifyRate: 0.05, RemoveRate: 0.03, NullRate: 0.05}
	path, err := scenario.Generate("perf-catalog", scenario.CatalogModel(), gen).Save(filepath.Join(dir, "scenario"))
	if err != nil {
		return "", err
	}
	blobs := filepath.Join(dir, "blobs")
	if err := godriver.Run([]string{"produce", "--scenario", path, "--out", blobs}); err != nil {
		return "", fmt.Errorf("produce catalog blobs: %w", err)
	}
	return blobs, nil
}

// readBenchChain reads the first snapshot of dir and the forward deltas that
// follow it.
func readBenchChain(dir string) ([]byte, [][]byte, error) {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return nil, nil, err
	}
	var snapshots []int64
	deltaTo := map[int64]string{}
	for _, e := range entries {
		name := e.Name()
		if v, ok := strings.CutPrefix(name, "snapshot-"); ok {
			if n, err := strconv.ParseInt(v, 10, 64); err == nil {
				snapshots = append(snapshots, n)
			}
		} else if v, ok := strings.CutPrefix(name, "delta-"); ok {
			from, _, ok := strings.Cut(v, "-")
			if n, err := strconv.ParseInt(from, 10, 64); ok && err == nil {
				deltaTo[n] = name
			}
		}
	}
	if len(snapshots) == 0 {
		return nil, nil, fmt.Errorf("no snapshot in %s", dir)
	}
	first := slices.Min(snapshots)
	snapshot, err := os.ReadFile(filepath.Join(dir, fmt.Sprintf("snapshot-%d", first)))
	if err != nil {
		return nil, nil, err
	}
	var deltas [][]byte
	for v := first; deltaTo[v] != ""; {
		name := deltaTo[v]
		data, err := os.ReadFile(filepath.Join(dir, name))
		if err != nil {
			return nil, nil, err
		}
		deltas = append(deltas, data)
		next, err := strconv.ParseInt(name[strings.LastIndex(name, "-")+1:], 10, 64)
		if err != nil {
			return nil, nil, err
		}
		v = next
	}
	if len(deltas) == 0 {
		return nil, nil, fmt.Errorf("no delta chain in %s", dir)
	}
	return snapshot, deltas, nil
}

// BenchmarkApplyDeltaChain measures applying the whole forward chain to a
// freshly loaded snapshot; the reported time is per delta.
func BenchmarkApplyDeltaChain(b *testing.B) {
	snapshot, deltas := loadBenchChain(b)
	b.ReportAllocs()
	b.ResetTimer()
	for range b.N {
		b.StopTimer()
		engine, err := read.ReadSnapshot(bytes.NewReader(snapshot))
		if err != nil {
			b.Fatal(err)
		}
		b.StartTimer()
		for i, d := range deltas {
			if err := engine.ApplyDelta(bufio.NewReaderSize(bytes.NewReader(d), 1<<16)); err != nil {
				b.Fatalf("delta %d: %v", i, err)
			}
		}
	}
	b.ReportMetric(float64(b.Elapsed().Nanoseconds())/float64(b.N*len(deltas)), "ns/delta")
}

// BenchmarkLoadBenchSnapshot measures loading the chain's first snapshot.
func BenchmarkLoadBenchSnapshot(b *testing.B) {
	snapshot, _ := loadBenchChain(b)
	b.ReportAllocs()
	b.SetBytes(int64(len(snapshot)))
	b.ResetTimer()
	for range b.N {
		if _, err := read.ReadSnapshot(bufio.NewReaderSize(bytes.NewReader(snapshot), 1<<16)); err != nil {
			b.Fatal(err)
		}
	}
}
