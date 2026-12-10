// SPDX-License-Identifier: Apache-2.0

package parity_test

import (
	"encoding/json"
	"flag"
	"os"
	"os/exec"
	"path/filepath"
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
	flagPerfRecord     = flag.Bool("parity.perf.record", false, "also write the run's full result to "+perfRecordFile+", the recorded data the documentation shows")
)

// perfRecordFile is where -parity.perf.record writes the run, relative to the
// repository root. Each implementation records its own file in that
// directory; go/internal/docsite generates the tables of
// docs/compatibility/performance.md from it and fails when they differ.
const perfRecordFile = "docs/compatibility/performance/go.json"

// TestPerformance compares resource use and latency with the Java reference
// on identical inputs. It is opt-in (-parity.perf) because it is slow and
// only meaningful on a quiet machine.
func TestPerformance(t *testing.T) {
	if !*flagPerf {
		t.Skip("performance comparison is opt-in: pass -parity.perf")
	}
	root, err := parity.RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	// The Go driver must run as its own process to be measured like the JVM.
	bin := filepath.Join(root, "parity", "build", "hollow-parity-go")
	build := exec.Command("go", "build", "-o", bin, "./cmd/hollow-parity")
	build.Dir = filepath.Join(root, "go")
	if out, err := build.CombinedOutput(); err != nil {
		t.Fatalf("build go driver: %v\n%s", err, out)
	}
	version := exec.Command("go", "env", "GOVERSION")
	version.Dir = build.Dir
	toolchain, err := version.Output()
	if err != nil {
		t.Fatalf("go env GOVERSION: %v", err)
	}
	opts := parity.PerfOptions{
		Records:    *flagPerfRecords,
		Iterations: *flagPerfIterations,
		Runs:       *flagPerfRuns,
		JavaArgs:   strings.Fields(*flagPerfJava),
		Tolerance:  *flagPerfTolerance,
	}
	report, err := parity.RunPerf(root, "go", []string{bin}, t.TempDir(), opts)
	if err != nil {
		t.Fatal(err)
	}
	report.Environment.Toolchain = strings.TrimSpace(string(toolchain))
	reportDir := filepath.Join(root, "parity", "build", "report")
	if err := os.MkdirAll(reportDir, 0o755); err != nil {
		t.Fatal(err)
	}
	markdown := report.Markdown()
	if err := os.WriteFile(filepath.Join(reportDir, "perf-go.md"), []byte(markdown), 0o644); err != nil {
		t.Fatal(err)
	}
	data, err := json.MarshalIndent(report, "", "  ")
	if err != nil {
		t.Fatal(err)
	}
	data = append(data, '\n')
	if err := os.WriteFile(filepath.Join(reportDir, "perf-go.json"), data, 0o644); err != nil {
		t.Fatal(err)
	}
	t.Logf("performance report: %s\n\n%s", filepath.Join(reportDir, "perf-go.md"), markdown)
	worse, total := report.Worse()
	t.Logf("%d of %d metrics are worse than the reference", worse, total)

	if *flagPerfRecord {
		// Only a run in which every workload ran and agreed with the
		// reference stands for the implementation.
		if err := report.Complete(); err != nil {
			t.Fatalf("not recorded: %v", err)
		}
		if report.Environment.SourceModified {
			t.Logf("warning: go/ or parity/ has uncommitted changes, so the recorded commit %s is not exactly what was measured", report.Environment.Commit)
		}
		path := filepath.Join(root, filepath.FromSlash(perfRecordFile))
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, data, 0o644); err != nil {
			t.Fatal(err)
		}
		t.Logf("recorded %s; regenerate the documentation page with: go test ./internal/docsite -run TestDocsPerformancePage -update", perfRecordFile)
	}

	if !*flagPerfEnforce {
		return
	}
	gaps, err := parity.LoadGaps(filepath.Join(root, "parity", "known-gaps", "go-perf.txt"))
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
