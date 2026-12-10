// SPDX-License-Identifier: Apache-2.0

package parity_test

import (
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/parity"
)

// TestPublicFakeData checks the implementation against Java on the public
// Hollow fake-data corpus (tools/java-fixtures/download-fakedata.sh): a chain
// that Netflix's own producer published, with snapshots of about 170 MB and
// some hundred deltas, far larger than the generated scenarios.
//
// States this large are compared by digest rather than by dump: each driver
// folds every value of every record into the digest its `bench` workloads
// report (parity/README.md). The test requires, for every snapshot, that Go
// and Java compute the same digest when they load it, and when they reach it
// by applying the delta chain from the first snapshot.
//
// It runs when HOLLOW_FAKEDATA_DIR names a directory holding the corpus.
func TestPublicFakeData(t *testing.T) {
	dir := os.Getenv("HOLLOW_FAKEDATA_DIR")
	if dir == "" {
		t.Skip("set HOLLOW_FAKEDATA_DIR to the downloaded public fake-data corpus to run this")
	}
	root, err := parity.RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	jar, err := parity.BuildJavaDriver(root)
	if err != nil {
		t.Fatal(err)
	}
	bin := filepath.Join(root, "parity", "build", "hollow-parity-go")
	build := exec.Command("go", "build", "-o", bin, "./cmd/hollow-parity")
	build.Dir = filepath.Join(root, "go")
	if out, err := build.CombinedOutput(); err != nil {
		t.Fatalf("build go driver: %v\n%s", err, out)
	}
	drivers := []struct {
		name    string
		command []string
	}{
		{"java", []string{"java", "-Xmx3g", "-jar", jar}},
		{"go", []string{bin}},
	}
	store, err := parity.ListStore(dir)
	if err != nil {
		t.Fatal(err)
	}
	if len(store.Snapshots) == 0 {
		t.Fatalf("no snapshots in %s", dir)
	}
	chain := store.Chain()
	t.Logf("%d snapshots, a chain of %d versions", len(store.Snapshots), len(chain))

	// digest runs one bench workload in a fresh process and returns the
	// digest it reports.
	work := t.TempDir()
	digest := func(command []string, tag string, args ...string) string {
		t.Helper()
		out := filepath.Join(work, tag+".json")
		full := append(append(append([]string(nil), command[1:]...), "bench", "--iterations", "1", "--blobs", dir, "--out", out), args...)
		if output, err := exec.Command(command[0], full...).CombinedOutput(); err != nil {
			t.Fatalf("%s: %v\n%s", tag, err, output)
		}
		data, err := os.ReadFile(out)
		if err != nil {
			t.Fatal(err)
		}
		var result struct {
			Digest string `json:"digest"`
		}
		if err := json.Unmarshal(data, &result); err != nil {
			t.Fatal(err)
		}
		return result.Digest
	}

	first := store.Snapshots[0]
	for _, version := range store.Snapshots {
		// The deltas that lead from the first snapshot to this version.
		var deltas []string
		reached := false
		for i := 1; i < len(chain) && !reached; i++ {
			deltas = append(deltas, fmt.Sprintf("%d-%d", chain[i-1], chain[i]))
			reached = chain[i] == version
		}
		var loaded []string
		for _, d := range drivers {
			tag := fmt.Sprintf("%s-load-%d", d.name, version)
			loaded = append(loaded, digest(d.command, tag, "--workload", "read-all", "--snapshot", fmt.Sprint(version)))
		}
		if loaded[0] != loaded[1] {
			t.Errorf("snapshot %d: java reads digest %s, go reads %s", version, loaded[0], loaded[1])
		}
		if !reached {
			continue // the first snapshot itself, or one the chain does not pass through
		}
		for i, d := range drivers {
			tag := fmt.Sprintf("%s-apply-%d", d.name, version)
			got := digest(d.command, tag, "--workload", "apply-deltas", "--snapshot", fmt.Sprint(first), "--deltas", strings.Join(deltas, ","))
			if got != loaded[i] {
				t.Errorf("version %d: %s reaches digest %s through %d deltas, but loads digest %s from the snapshot", version, d.name, got, len(deltas), loaded[i])
			}
		}
	}

	// The whole chain, past the last snapshot: both must end in the same state.
	var all []string
	for i := 1; i < len(chain); i++ {
		all = append(all, fmt.Sprintf("%d-%d", chain[i-1], chain[i]))
	}
	if len(all) > 0 {
		var ends []string
		for _, d := range drivers {
			ends = append(ends, digest(d.command, d.name+"-apply-all", "--workload", "apply-deltas", "--snapshot", fmt.Sprint(first), "--deltas", strings.Join(all, ",")))
		}
		if ends[0] != ends[1] {
			t.Errorf("after all %d deltas: java reaches digest %s, go reaches %s", len(all), ends[0], ends[1])
		}
	}
}
