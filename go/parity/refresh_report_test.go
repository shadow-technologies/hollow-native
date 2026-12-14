// SPDX-License-Identifier: Apache-2.0

package parity_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/parity"
	"github.com/shadow-technologies/hollow-native/go/parity/godriver"
)

func TestRefreshVersions(t *testing.T) {
	store := &parity.Store{Snapshots: []int64{11, 99}, Deltas: map[int64]int64{11: 42, 42: 55, 55: 99}}
	for _, tc := range []struct {
		warmup, steps int
		want          []int64
	}{
		{0, 0, []int64{11, 42, 55, 99}},
		{1, 1, []int64{11, 42, 55}},
		{1, 3, nil},
		{3, 0, nil},
	} {
		got, err := refreshVersions(store, tc.warmup, tc.steps)
		if !slices.Equal(got, tc.want) || (err != nil) != (tc.want == nil) {
			t.Errorf("warmup=%d steps=%d: got %v, %v, want %v", tc.warmup, tc.steps, got, err, tc.want)
		}
	}
	store.Deltas[55] = 11
	if _, err := refreshVersions(store, 0, 0); err == nil {
		t.Error("accepted a cycle")
	}
	if _, err := refreshVersions(&parity.Store{}, 0, 0); err == nil {
		t.Error("accepted a store with no snapshot")
	}
	for _, conflict := range []string{"delta-10-11", "delta-1-3"} {
		s := parity.Store{
			Snapshots: []int64{1}, Deltas: map[int64]int64{1: 2},
			Sizes: map[string]int64{"delta-1-2": 1, conflict: 1},
		}
		if _, err := refreshVersions(&s, 0, 1); err == nil || !strings.Contains(err.Error(), "ambiguous") {
			t.Errorf("expected directory order ambiguity for %s, got %v", conflict, err)
		}
	}
}

func TestRefreshReport(t *testing.T) {
	r := refreshReport{Versions: make([]int64, 203), Warmup: 2}
	for i := range r.Versions {
		r.Versions[i] = int64(i)
	}
	ns := make([]int64, 200)
	for i := range ns {
		ns[i] = int64(len(ns) - i)
	}
	data, err := json.Marshal(map[string]any{"ns": ns, "digest": "42", "version": 202, "threadAllocatedBytes": -1})
	if err != nil {
		t.Fatal(err)
	}
	if err := r.add("java", 1, data); err != nil {
		t.Fatal(err)
	}
	got := r.Runs[0]
	if got.P50 != 100 || got.P95 != 190 || got.P99 != 198 || !slices.Equal(got.NS, ns) {
		t.Errorf("wrong nearest ranks or timing order: %+v", got)
	}
	if !strings.Contains(r.markdown(), "| — | — | — | — |") {
		t.Error("missing counters rendered as measured allocations")
	}
}

func TestRefreshRejectedSamples(t *testing.T) {
	r := refreshReport{Versions: []int64{10, 20, 30}}
	if err := r.add("java", 1, []byte(`{"ns":[1,2],"digest":"42","version":30,"threadAllocatedBytes":100}`)); err != nil {
		t.Fatal(err)
	}
	for _, data := range []string{
		`{"ns":[1,2],"digest":"43","version":30,"threadAllocations":1}`,
		`{"ns":[1,2],"digest":"42","version":20,"threadAllocations":1}`,
		`{"ns":[1],"digest":"42","version":30,"threadAllocations":1}`,
		`{"ns":[0,1],"digest":"42","version":30,"threadAllocations":1}`,
		`{"ns":[1,2],"digest":"42","version":30,"threadAllocations":-1}`,
		`{"ns":[1,2],"digest":"42","version":30}`,
		`{"ns":[1,2],"digest":"42","threadAllocations":1}`,
		`{"ns":[1,2],"version":30,"threadAllocations":1}`,
	} {
		if err := r.add("rust", 1, []byte(data)); err == nil {
			t.Errorf("accepted %s", data)
		}
	}
	if len(r.Runs) != 1 {
		t.Fatal("invalid samples entered the report")
	}
}

// Exercise the driver through a real consumer without requiring a JDK or
// including timing thresholds in ordinary unit tests.
func TestRefreshDriver(t *testing.T) {
	root, err := parity.RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	store := t.TempDir()
	scenario := filepath.Join(root, "parity", "scenarios", "edge-dedup.json")
	if err := godriver.Run([]string{"produce", "--scenario", scenario, "--out", store}); err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	path, out := filepath.Join(dir, "versions"), filepath.Join(dir, "sample.json")
	run := func(versions, warmup string) error {
		if err := os.WriteFile(path, []byte(versions), 0o600); err != nil {
			t.Fatal(err)
		}
		return godriver.Run([]string{"refresh", "--blobs", store, "--versions", path, "--warmup", warmup, "--out", out})
	}
	if err := run("1\n2\n3\n", "1"); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(out)
	if err != nil {
		t.Fatal(err)
	}
	r := refreshReport{Versions: []int64{1, 2, 3}, Warmup: 1}
	if err := r.add("go", 1, data); err != nil {
		t.Fatal(err)
	}
	if err := run("1\n2\n3\n", "2"); err == nil {
		t.Error("accepted a run without measured deltas")
	}
	if err := run("1\n3\n", "0"); err == nil || !strings.Contains(err.Error(), "expected a single delta:3") {
		t.Errorf("multi-delta refresh should fail, got %v", err)
	}
}
