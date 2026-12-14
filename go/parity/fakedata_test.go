// SPDX-License-Identifier: Apache-2.0

package parity_test

import (
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/shadow-technologies/hollow-native/go/parity"
)

var flagFakeAlso = flag.String("parity.fakedata.also", "", "second implementation to replay alongside Java and -parity.impl (go or name=command ...)")

// TestPublicFakeData checks the implementation against Java on the public
// Hollow fake-data corpus (tools/java-fixtures/download-fakedata.sh): a chain
// that Netflix's own producer published, with snapshots of about 170 MB and
// some hundred deltas, far larger than the generated scenarios.
//
// States this large are compared by digest rather than by dump: each driver
// folds every value of every record into the digest its `bench` workloads
// report (parity/README.md). The test requires, for every snapshot, that the
// implementation and Java compute the same digest when they load it, and
// when they reach it by applying the delta chain from the first snapshot.
//
// It runs when HOLLOW_FAKEDATA_DIR names a directory holding the corpus. The
// implementation is -parity.impl: the Go driver by default, or an external
// driver binary ("name=command ..."). Add -parity.fakedata.also to check
// two implementations against the very same Java runs.
func TestPublicFakeData(t *testing.T) {
	dir := os.Getenv("HOLLOW_FAKEDATA_DIR")
	if dir == "" {
		t.Skip("set HOLLOW_FAKEDATA_DIR to the downloaded public fake-data corpus to run this")
	}
	root, err := parity.RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	impl := processDriver(t, root, "-parity.impl", *flagImpl, "")
	jar, err := parity.BuildJavaDriver(root)
	if err != nil {
		t.Fatal(err)
	}
	if impl.name == "java" {
		t.Fatal("java is reserved for the reference driver")
	}
	drivers := []processImpl{{name: "java", command: []string{"java", "-Xmx3g", "-jar", jar}}, impl}
	if *flagFakeAlso != "" {
		extra := processDriver(t, root, "-parity.fakedata.also", *flagFakeAlso, "")
		if extra.name == impl.name || extra.name == "java" {
			t.Fatal("all drivers including Java must have distinct names")
		}
		drivers = append(drivers, extra)
	}
	store, err := parity.ListStore(dir)
	if err != nil {
		t.Fatal(err)
	}
	if len(store.Snapshots) == 0 {
		t.Fatalf("no snapshots in %s", dir)
	}
	chain := store.Chain()
	if len(chain) < 2 || len(chain) != len(store.Deltas)+1 {
		t.Fatalf("expected a single chain from the first snapshot, reached %d of %d deltas", len(chain)-1, len(store.Deltas))
	}
	var deltas []string
	for i := 1; i < len(chain); i++ {
		if chain[i] <= chain[i-1] {
			t.Fatalf("non-increasing delta %d to %d", chain[i-1], chain[i])
		}
		deltas = append(deltas, fmt.Sprintf("%d-%d", chain[i-1], chain[i]))
	}
	t.Logf("%d snapshots, a chain of %d versions", len(store.Snapshots), len(chain))

	// digest runs one bench workload in a fresh process and returns the
	// digest it reports.
	work := t.TempDir()
	digest := func(d processImpl, tag string, args ...string) string {
		t.Helper()
		out := filepath.Join(work, tag+".json")
		driver := parity.ExecDriver{ImplName: d.name, Command: d.command}
		if deadline, ok := t.Deadline(); ok {
			driver.Timeout = time.Until(deadline) - time.Second
			if driver.Timeout <= 0 {
				t.Fatal("no time left for public chain replay, increase -timeout")
			}
		}
		full := append([]string{"bench", "--iterations", "1", "--blobs", dir, "--out", out}, args...)
		if err := driver.Run(full...); err != nil {
			t.Fatalf("%s: %v", tag, err)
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
		if _, err := strconv.ParseUint(result.Digest, 10, 64); err != nil {
			t.Fatalf("%s: invalid digest: %v", tag, err)
		}
		t.Logf("%s: %s", tag, result.Digest)
		return result.Digest
	}

	// At every checkpoint compare all implementations with a fresh Java
	// load, including the result of replaying the deltas from the beginning.
	checkpoints := make(map[int64]bool)
	for _, v := range store.Snapshots {
		checkpoints[v] = true
	}
	for i, v := range chain {
		if !checkpoints[v] && i != len(deltas) {
			continue
		}
		var want string
		for _, d := range drivers {
			if checkpoints[v] {
				got := digest(d, fmt.Sprintf("%s-load-%d", d.name, v), "--workload", "read-all", "--snapshot", fmt.Sprint(v))
				if want == "" {
					want = got
				}
				if got != want {
					t.Errorf("snapshot %d: java reads digest %s, %s reads %s", v, want, d.name, got)
				}
			}
			if i > 0 {
				got := digest(d, fmt.Sprintf("%s-apply-%d", d.name, v), "--workload", "apply-deltas", "--snapshot", fmt.Sprint(chain[0]), "--deltas", strings.Join(deltas[:i], ","))
				if want == "" {
					want = got
				}
				if got != want {
					t.Errorf("version %d after %d deltas: %s reaches digest %s, want Java's %s", v, i, d.name, got, want)
				}
			}
		}
		delete(checkpoints, v)
	}
	if len(checkpoints) > 0 {
		t.Fatalf("unreachable snapshots: %v", checkpoints)
	}
}
