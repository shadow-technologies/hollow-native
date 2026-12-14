// SPDX-License-Identifier: Apache-2.0

package parity_test

import (
	"encoding/json"
	"flag"
	"fmt"
	"math"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/shadow-technologies/hollow-native/go/parity"
)

var (
	flagRefresh       = flag.Bool("parity.refresh", false, "measure sustained consumer refreshes separately from the performance gate")
	flagRefreshSteps  = flag.Int("parity.refresh.steps", 120, "measured deltas per process (0 for all remaining deltas of an existing store)")
	flagRefreshWarmup = flag.Int("parity.refresh.warmup", 20, "untimed deltas after the initial snapshot")
	flagRefreshBlobs  = flag.String("parity.refresh.blobs", "", "existing filesystem store to replay instead of generating a rolling catalog")
)

// Counters are optional and have deliberately different names. Missing
// values must never be treated as zero allocations.
type refreshSample struct {
	NS                    []int64 `json:"ns"`
	Version               *int64  `json:"version"`
	Digest                string  `json:"digest"`
	ProcessAllocatedBytes *int64  `json:"processAllocatedBytes,omitempty"`
	ProcessAllocations    *int64  `json:"processAllocations,omitempty"`
	ThreadAllocatedBytes  *int64  `json:"threadAllocatedBytes,omitempty"`
	ThreadAllocations     *int64  `json:"threadAllocations,omitempty"`
}

type refreshRun struct {
	Driver string `json:"driver"`
	Run    int    `json:"run"`
	P50    int64  `json:"p50Ns"`
	P95    int64  `json:"p95Ns"`
	P99    int64  `json:"p99Ns"`
	refreshSample
}

type refreshReport struct {
	Environment parity.PerfEnvironment `json:"environment"`
	JavaArgs    []string               `json:"javaArgs"`
	Records     int                    `json:"generatedMovies,omitempty"`
	Versions    []int64                `json:"versions"`
	Warmup      int                    `json:"warmupDeltas"`
	Runs        []refreshRun           `json:"runs"`
}

// TestRefreshPerformance is opt-in. The performance gate keeps its own
// workloads, recorded reports and enforcement rules.
func TestRefreshPerformance(t *testing.T) {
	if !*flagRefresh {
		t.Skip("pass -parity.refresh to measure sustained refreshes")
	}
	warmup, steps := *flagRefreshWarmup, *flagRefreshSteps
	if warmup < 0 || steps < 0 || *flagPerfRuns < 1 || warmup > math.MaxInt32-steps {
		t.Fatal("require nonnegative warmup and steps totaling at most 2147483647, and positive runs")
	}
	root, err := parity.RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	jar, err := parity.BuildJavaDriver(root)
	if err != nil {
		t.Fatal(err)
	}
	report := refreshReport{JavaArgs: strings.Fields(*flagPerfJava), Warmup: warmup}
	java := processImpl{name: "java", command: append(append([]string{"java"}, report.JavaArgs...), "-jar", jar)}
	impl := processDriver(t, root, "-parity.impl", *flagImpl, *flagImplToolchain)
	drivers := []processImpl{java, impl}
	var baseline processImpl
	if *flagPerfBaseline != "" {
		baseline = processDriver(t, root, "-parity.perf.baseline", *flagPerfBaseline, *flagBaseToolchain)
		drivers = append(drivers, baseline)
	}
	if impl.name == java.name || baseline.name == java.name || impl.name == baseline.name {
		t.Fatal("reference, implementation and optional baseline must have distinct names")
	}
	dirs := sourceDirs(root, impl.name)
	if baseline.name != "" {
		dirs = append(dirs, sourceDirs(root, baseline.name)...)
	}
	report.Environment = parity.PerfEnvironmentForTest(root, "java", dirs)
	report.Environment.Toolchain = impl.toolchain
	report.Environment.BaselineToolchain = baseline.toolchain

	work := t.TempDir()
	blobs := *flagRefreshBlobs
	if blobs == "" {
		if steps == 0 || *flagPerfRecords <= 0 || *flagPerfRecords > math.MaxInt32 {
			t.Fatal("generated chain requires positive steps and a positive int32 record count")
		}
		blobs = filepath.Join(work, "blobs")
		report.Records = *flagPerfRecords
		runRefreshCommand(t, java, "refresh-chain", "--out", blobs, "--records", strconv.Itoa(report.Records), "--steps", strconv.Itoa(steps+warmup))
	}
	store, err := parity.ListStore(blobs)
	if err != nil {
		t.Fatal(err)
	}
	report.Versions, err = refreshVersions(store, warmup, steps)
	if err != nil {
		t.Fatal(err)
	}
	var text strings.Builder
	for _, v := range report.Versions {
		fmt.Fprintln(&text, v)
	}
	versions := filepath.Join(work, "versions")
	if err := os.WriteFile(versions, []byte(text.String()), 0o600); err != nil {
		t.Fatal(err)
	}

	// Rotate the first process each round, always starting with Java in
	// the first round so every subsequent digest has a reference.
	for round := range *flagPerfRuns {
		for i := range drivers {
			d := drivers[(round+i)%len(drivers)]
			out := filepath.Join(work, fmt.Sprintf("%s-%d.json", d.name, round))
			runRefreshCommand(t, d, "refresh", "--blobs", blobs, "--versions", versions, "--warmup", strconv.Itoa(warmup), "--out", out)
			data, err := os.ReadFile(out)
			if err != nil {
				t.Fatal(err)
			}
			if err := report.add(d.name, round+1, data); err != nil {
				t.Fatalf("%s run %d: %v", d.name, round+1, err)
			}
		}
	}
	dir := filepath.Join(root, "parity", "build", "report")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	base := filepath.Join(dir, "refresh-"+impl.name)
	data, err := json.MarshalIndent(report, "", "  ")
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(base+".json", append(data, '\n'), 0o644); err != nil {
		t.Fatal(err)
	}
	markdown := report.markdown()
	if err := os.WriteFile(base+".md", []byte(markdown), 0o644); err != nil {
		t.Fatal(err)
	}
	t.Logf("\n%s", markdown)
}

func runRefreshCommand(t *testing.T, d processImpl, args ...string) {
	t.Helper()
	driver := parity.ExecDriver{ImplName: d.name, Command: d.command}
	if deadline, ok := t.Deadline(); ok {
		driver.Timeout = time.Until(deadline) - time.Second
		if driver.Timeout <= 0 {
			t.Fatal("no time left for refresh driver, increase -timeout")
		}
	}
	if err := driver.Run(args...); err != nil {
		t.Fatalf("%s %s: %v", d.name, args[0], err)
	}
}

func refreshVersions(store *parity.Store, warmup, steps int) ([]int64, error) {
	chain := store.Chain()
	if len(chain) == 0 {
		return nil, fmt.Errorf("no snapshot in %s", store.Dir)
	}
	available := len(chain) - 1
	if available <= warmup || steps > available-warmup {
		return nil, fmt.Errorf("only %d forward deltas after snapshot %d, need %d warm-up and %d measured (at least one)", available, chain[0], warmup, steps)
	}
	if steps > 0 {
		chain = chain[:1+warmup+steps]
	}
	// Java matches "delta-1" against both "delta-1-2" and "delta-10-11".
	// A second match (including a shortcut) makes the plan depend on the
	// filesystem's iteration order. Reject it before measuring anything.
	var deltas []string
	for name := range store.Sizes {
		if strings.HasPrefix(name, "delta-") {
			deltas = append(deltas, name)
		}
	}
	slices.Sort(deltas)
	for i, next := range chain[1:] {
		if next <= chain[i] {
			return nil, fmt.Errorf("non-forward delta %d to %d", chain[i], next)
		}
		prefix := fmt.Sprintf("delta-%d", chain[i])
		first, _ := slices.BinarySearch(deltas, prefix)
		if first+1 < len(deltas) && strings.HasPrefix(deltas[first+1], prefix) {
			return nil, fmt.Errorf("ambiguous Java filesystem prefix %q matches %s and %s", prefix, deltas[first], deltas[first+1])
		}
	}
	return chain, nil
}

func (r *refreshReport) add(name string, run int, data []byte) error {
	var sample refreshSample
	if err := json.Unmarshal(data, &sample); err != nil {
		return err
	}
	n := len(r.Versions) - 1 - r.Warmup
	last := r.Versions[len(r.Versions)-1]
	if sample.Version == nil || *sample.Version != last {
		return fmt.Errorf("missing or unexpected final version, want %d", last)
	}
	if n < 1 || len(sample.NS) != n {
		return fmt.Errorf("got %d refresh samples, want %d", len(sample.NS), n)
	}
	if _, err := strconv.ParseUint(sample.Digest, 10, 64); err != nil {
		return fmt.Errorf("invalid digest: %w", err)
	}
	if len(r.Runs) > 0 && sample.Digest != r.Runs[0].Digest {
		return fmt.Errorf("digest %s differs from Java's %s", sample.Digest, r.Runs[0].Digest)
	}
	for _, counter := range []*int64{sample.ProcessAllocatedBytes, sample.ProcessAllocations, sample.ThreadAllocations} {
		if counter != nil && *counter < 0 {
			return fmt.Errorf("negative allocation counter")
		}
	}
	if sample.ThreadAllocatedBytes != nil && *sample.ThreadAllocatedBytes < -1 {
		return fmt.Errorf("invalid thread allocated byte count")
	}
	if (name == "go" && (sample.ProcessAllocatedBytes == nil || sample.ProcessAllocations == nil)) ||
		(name == "rust" && sample.ThreadAllocations == nil) || (name == "java" && sample.ThreadAllocatedBytes == nil) {
		return fmt.Errorf("missing allocation counter")
	}
	// Nearest rank over this process only. Preserve raw order for diagnosing
	// individual slow versions, pauses and warm-up trends.
	sorted := slices.Clone(sample.NS)
	slices.Sort(sorted)
	if sorted[0] <= 0 {
		return fmt.Errorf("nonpositive refresh duration")
	}
	percentile := func(p int64) int64 { return sorted[(int64(n)*p-1)/100] }
	r.Runs = append(r.Runs, refreshRun{
		Driver: name, Run: run, P50: percentile(50), P95: percentile(95), P99: percentile(99), refreshSample: sample,
	})
	return nil
}

func (r *refreshReport) markdown() string {
	var b strings.Builder
	fmt.Fprintln(&b, "# Sustained consumer refresh")
	fmt.Fprintln(&b)
	n := len(r.Versions) - 1 - r.Warmup
	if r.Records > 0 {
		fmt.Fprintf(&b, "Java-generated catalog of %d movies. ", r.Records)
	} else {
		fmt.Fprint(&b, "Existing filesystem store. ")
	}
	fmt.Fprintf(&b, "Each process loaded snapshot %d, warmed up on %d deltas and measured %d through version %d.\n\n", r.Versions[0], r.Warmup, n, r.Versions[len(r.Versions)-1])
	if n < 100 {
		fmt.Fprintln(&b, "**Smoke test only.** Fewer than 100 samples per process, so p99 is the maximum.")
		fmt.Fprintln(&b)
	}
	fmt.Fprintln(&b, "| Driver | Run | p50 ms | p95 ms | p99 ms | Process B/refresh | Process allocations/refresh | Calling thread B/refresh | Calling thread allocations/refresh |")
	fmt.Fprintln(&b, "|---|---:|---:|---:|---:|---:|---:|---:|---:|")
	mean := func(total *int64) string {
		if total == nil || *total < 0 {
			return "—"
		}
		return fmt.Sprintf("%.1f", float64(*total)/float64(n))
	}
	for _, run := range r.Runs {
		fmt.Fprintf(&b, "| %s | %d | %.4f | %.4f | %.4f | %s | %s | %s | %s |\n", run.Driver, run.Run,
			float64(run.P50)/1e6, float64(run.P95)/1e6, float64(run.P99)/1e6,
			mean(run.ProcessAllocatedBytes), mean(run.ProcessAllocations), mean(run.ThreadAllocatedBytes), mean(run.ThreadAllocations))
	}
	fmt.Fprintln(&b)
	fmt.Fprintln(&b, "Nearest-rank latency per process. Allocation counters include the listener and driver. Scopes and units differ across runtimes. Rust counts reallocations. A dash means unavailable.")
	return b.String()
}
