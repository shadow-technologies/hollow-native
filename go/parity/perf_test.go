// SPDX-License-Identifier: Apache-2.0

package parity_test

import (
	"encoding/json"
	"flag"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/parity"
)

var (
	flagPerf           = flag.Bool("parity.perf", false, "run the performance comparison against the Java reference")
	flagPerfRecords    = flag.Int("parity.perf.records", 20000, "top-level records in the performance dataset")
	flagPerfRuns       = flag.Int("parity.perf.runs", 3, "fresh processes per workload and implementation")
	flagPerfIterations = flag.Int("parity.perf.iterations", 7, "iterations of each workload inside one process")
	flagPerfTolerance  = flag.Float64("parity.perf.tolerance", 0.10, "relative slack before a metric counts as worse than the reference")
	flagPerfJava       = flag.String("parity.perf.java", "", "extra JVM flags for the reference, space separated (e.g. \"-Xmx4g\")")
	flagPerfEnforce    = flag.Bool("parity.perf.enforce", false, "fail when a metric is worse than the reference and not acknowledged in parity/known-gaps/<impl>-perf.txt")
	flagPerfRecord     = flag.Bool("parity.perf.record", false, "also write the run's full result to docs/compatibility/performance/<impl>.json, the recorded data the documentation shows")
	flagPerfBaseline   = flag.String("parity.perf.baseline", "", `a second implementation to measure in the same run, for comparison only: "go" or "name=command ..." (not enforced)`)
	flagImplToolchain  = flag.String("parity.impl.toolchain", "", `the toolchain that built an external -parity.impl driver, for the performance report (e.g. "rustc 1.100.1")`)
	flagBaseToolchain  = flag.String("parity.perf.baseline.toolchain", "", "the toolchain that built an external -parity.perf.baseline driver, for the performance report")
)

// perfRecordFile is where -parity.perf.record writes an implementation's
// run, relative to the repository root. Each implementation records its own
// file in that directory; go/internal/docsite generates the tables of
// docs/compatibility/performance.md from it and fails when they differ.
func perfRecordFile(impl string) string {
	return "docs/compatibility/performance/" + impl + ".json"
}

// processImpl is an implementation's driver as a binary that runs in a
// process of its own, which is how the performance comparison and the
// public fake-data test run every driver.
type processImpl struct {
	name    string
	command []string
	// toolchain built the driver; empty when not known.
	toolchain string
}

// processDriver resolves an implementation spec, as -parity.impl takes it
// ("go" or "name=command ..."), to a driver binary: "go" builds
// go/cmd/hollow-parity, and an external driver is run as given, its
// toolchain being what the caller was told. flagName names the flag the
// spec came from, for messages.
func processDriver(t *testing.T, root, flagName, spec, toolchain string) processImpl {
	t.Helper()
	switch spec {
	case "go":
		// The Go driver must run as its own process to be measured like
		// the JVM.
		bin := filepath.Join(root, "parity", "build", "hollow-parity-go")
		build := exec.Command("go", "build", "-o", bin, "./cmd/hollow-parity")
		build.Dir = filepath.Join(root, "go")
		if out, err := build.CombinedOutput(); err != nil {
			t.Fatalf("build go driver: %v\n%s", err, out)
		}
		version := exec.Command("go", "env", "GOVERSION")
		version.Dir = build.Dir
		out, err := version.Output()
		if err != nil {
			t.Fatalf("go env GOVERSION: %v", err)
		}
		return processImpl{name: "go", command: []string{bin}, toolchain: strings.TrimSpace(string(out))}
	case "java":
		t.Fatalf("%s=java is not meaningful here: it is the functional suite's self-check, and this test compares an implementation with the Java reference; pass %s=go or %s=\"name=command ...\"", flagName, flagName, flagName)
	}
	name, command, err := externalImpl(spec)
	if err != nil {
		t.Fatalf(`%s must be "go" or "name=command ...": %v`, flagName, err)
	}
	return processImpl{name: name, command: command, toolchain: toolchain}
}

// TestPerformance compares resource use and latency with the Java reference
// on identical inputs. It is opt-in (-parity.perf) because it is slow and
// only meaningful on a quiet machine. The implementation is -parity.impl:
// the Go driver by default, or an external driver binary; with
// -parity.perf.baseline a second implementation runs every workload too,
// for an informational comparison.
func TestPerformance(t *testing.T) {
	if !*flagPerf {
		t.Skip("performance comparison is opt-in: pass -parity.perf")
	}
	root, err := parity.RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	impl := processDriver(t, root, "-parity.impl", *flagImpl, *flagImplToolchain)
	if impl.toolchain == "" {
		t.Logf("warning: the report will not name the toolchain that built %s's driver; pass -parity.impl.toolchain", impl.name)
	}
	opts := parity.PerfOptions{
		Records:    *flagPerfRecords,
		Iterations: *flagPerfIterations,
		Runs:       *flagPerfRuns,
		JavaArgs:   strings.Fields(*flagPerfJava),
		Tolerance:  *flagPerfTolerance,
		SourceDirs: sourceDirs(root, impl.name),
	}
	var baseline processImpl
	if *flagPerfBaseline != "" {
		baseline = processDriver(t, root, "-parity.perf.baseline", *flagPerfBaseline, *flagBaseToolchain)
		opts.BaselineName, opts.BaselineCommand = baseline.name, baseline.command
		for _, dir := range sourceDirs(root, baseline.name) {
			if !slices.Contains(opts.SourceDirs, dir) {
				opts.SourceDirs = append(opts.SourceDirs, dir)
			}
		}
	}
	report, err := parity.RunPerf(root, impl.name, impl.command, t.TempDir(), opts)
	if err != nil {
		t.Fatal(err)
	}
	report.Environment.Toolchain = impl.toolchain
	report.Environment.BaselineToolchain = baseline.toolchain
	reportDir := filepath.Join(root, "parity", "build", "report")
	if err := os.MkdirAll(reportDir, 0o755); err != nil {
		t.Fatal(err)
	}
	markdown := report.Markdown()
	reportName := "perf-" + impl.name
	if err := os.WriteFile(filepath.Join(reportDir, reportName+".md"), []byte(markdown), 0o644); err != nil {
		t.Fatal(err)
	}
	data, err := json.MarshalIndent(report, "", "  ")
	if err != nil {
		t.Fatal(err)
	}
	data = append(data, '\n')
	if err := os.WriteFile(filepath.Join(reportDir, reportName+".json"), data, 0o644); err != nil {
		t.Fatal(err)
	}
	t.Logf("performance report: %s\n\n%s", filepath.Join(reportDir, reportName+".md"), markdown)
	worse, total := report.Worse()
	t.Logf("%d of %d metrics are worse than the reference", worse, total)
	if report.Baseline != "" {
		worse, total := report.WorseThanBaseline()
		t.Logf("%d of %d metrics are worse than the baseline, %s (informational)", worse, total, report.Baseline)
	}

	if *flagPerfRecord {
		// Only a run in which every workload ran and agreed with the
		// reference stands for the implementation.
		if err := report.Complete(); err != nil {
			t.Fatalf("not recorded: %v", err)
		}
		if report.Environment.SourceModified {
			t.Logf("warning: %s has uncommitted changes, so the recorded commit %s is not exactly what was measured", strings.Join(append([]string{"go/", "parity/"}, opts.SourceDirs...), ", "), report.Environment.Commit)
		}
		record := perfRecordFile(impl.name)
		path := filepath.Join(root, filepath.FromSlash(record))
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, data, 0o644); err != nil {
			t.Fatal(err)
		}
		t.Logf("recorded %s; regenerate the documentation page with: go test ./internal/docsite -run TestDocsPerformancePage -update", record)
	}

	if !*flagPerfEnforce {
		return
	}
	// Enforcement compares with the reference only; the baseline is
	// informational.
	gaps, err := parity.LoadGaps(filepath.Join(root, "parity", "known-gaps", impl.name+"-perf.txt"))
	if err != nil {
		t.Fatal(err)
	}
	require := func(workload, metric string, bad bool, problem string) {
		if gap := gaps.Match(workload, metric, bad); bad && gap == nil {
			t.Errorf("%s/%s: %s", workload, metric, problem)
		}
	}
	for _, w := range report.Workloads {
		require(w.Name, "runs", w.ImplError != "", "implementation could not run the workload: "+w.ImplError)
		if w.ImplError != "" {
			continue
		}
		require(w.Name, "results-match", !w.ResultsMatch, "implementations computed different results")
		for _, m := range w.Metrics {
			slug := strings.NewReplacer(" ", "-", ",", "").Replace(m.Metric)
			require(w.Name, slug, m.Worse, "worse than the reference")
		}
	}
	for _, stale := range gaps.Stale() {
		t.Errorf("%s:%d: nothing matching %q is worse than the reference any more; delete this entry", gaps.Path, stale.Line, stale.Pattern)
	}
}

// sourceDirs returns the implementation's own source directory, relative to
// the repository root, when it is not already one the performance
// environment probes (go/ and parity/): the directory named after the
// implementation (rust/ for "rust"), if there is one.
func sourceDirs(root, impl string) []string {
	if impl == "go" || impl == "parity" {
		return nil
	}
	if info, err := os.Stat(filepath.Join(root, impl)); err == nil && info.IsDir() {
		return []string{impl}
	}
	return nil
}
