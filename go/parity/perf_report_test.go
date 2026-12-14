// SPDX-License-Identifier: Apache-2.0

package parity

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// The fields added for the baseline are omitted when there is none, so a
// recorded run without one (docs/compatibility/performance/go.json) reads
// and writes back byte for byte.
func TestPerfReportJSONWithoutBaselineUnchanged(t *testing.T) {
	root, err := RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(root, "docs", "compatibility", "performance", "go.json")
	recorded, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	var report PerfReport
	if err := json.Unmarshal(recorded, &report); err != nil {
		t.Fatal(err)
	}
	if report.Baseline != "" {
		t.Skipf("%s was recorded with a baseline", path)
	}
	again, err := json.MarshalIndent(&report, "", "  ")
	if err != nil {
		t.Fatal(err)
	}
	again = append(again, '\n')
	if !bytes.Equal(recorded, again) {
		t.Errorf("%s does not survive a round trip through PerfReport unchanged", path)
	}
}

func perfSamples(digest string, heap ...int64) []perfSample {
	var out []perfSample
	for _, h := range heap {
		s := perfSample{cpu: 1000, wall: 2000, rssBytes: h * 2}
		s.out.HeapBytes = h
		s.out.Digest = digest
		out = append(out, s)
	}
	return out
}

func TestCompareSamplesWithBaseline(t *testing.T) {
	ref := perfSamples("d", 100, 100, 100)
	impl := perfSamples("d", 50, 50, 50)
	base := perfSamples("d", 40, 40, 40)
	metrics := compareSamples("w", ref, impl, base, 0.10)
	var heap *PerfMetric
	for i := range metrics {
		if metrics[i].Metric == "retained heap" {
			heap = &metrics[i]
		}
	}
	if heap == nil {
		t.Fatalf("no retained heap metric in %+v", metrics)
	}
	if heap.Ratio != 0.5 || heap.Worse || heap.Baseline != 40 || heap.BaselineRatio != 1.25 || !heap.WorseThanBaseline {
		t.Errorf("retained heap = %+v, want ratio 0.5 (ok) and 1.25 to a baseline of 40 (worse)", *heap)
	}
	for _, m := range compareSamples("w", ref, impl, nil, 0.10) {
		if m.Baseline != 0 || m.BaselineRatio != 0 || m.WorseThanBaseline {
			t.Errorf("%s: baseline fields set without a baseline: %+v", m.Metric, m)
		}
	}
}

func TestPerfReportMarkdownWithBaseline(t *testing.T) {
	match, differ := true, false
	r := &PerfReport{
		Impl: "rust", Baseline: "go",
		Options:     PerfOptions{Runs: 1, Iterations: 2, Tolerance: 0.10, BaselineName: "go"},
		Environment: PerfEnvironment{Toolchain: "rustc 1.100.1", BaselineToolchain: "go1.23.4"},
		Workloads: []PerfWorkload{
			{Name: "read-all", What: "read every field", ResultsMatch: true, BaselineResultsMatch: &match, Metrics: []PerfMetric{
				{Metric: "retained heap", Unit: "bytes", Ref: 100, Impl: 50, Ratio: 0.5, Baseline: 40, BaselineRatio: 1.25, WorseThanBaseline: true},
				{Metric: "process CPU time", Unit: "ns", Ref: 100, Impl: 50, Ratio: 0.5},
			}},
			{Name: "produce", What: "produce", ImplError: "exit status 1", BaselineResultsMatch: &differ},
			{Name: "hash-index", What: "hash", ImplError: "exit status 1", BaselineError: "exit status 2"},
		},
	}
	md := r.Markdown()
	for _, want := range []string{
		"# Hollow performance report: rust vs Java reference (and vs go)",
		"rustc 1.100.1 (baseline go: go1.23.4)",
		"\"vs go\" is rust/go, above 1.10 marked worse than go",
		"| Metric | Java | rust | go | Ratio | vs go | |",
		"| retained heap | 100 B | 50 B | 40 B | 0.50 | 1.25 | ok, **worse than go** |",
		"| process CPU time | 100.0 ns | 50.0 ns | – | 0.50 | – | ok |",
		"**Baseline results differ:** go did not match Java's digest or phase counts",
		"**rust could not run this workload:**",
		"**The baseline, go, could not run this workload:**",
		"1 of 1 metrics compared with go are worse than go's (informational).",
	} {
		if !strings.Contains(md, want) {
			t.Errorf("markdown lacks %q:\n%s", want, md)
		}
	}
	if w, total := r.WorseThanBaseline(); w != 1 || total != 1 {
		t.Errorf("WorseThanBaseline = %d of %d, want 1 of 1", w, total)
	}
	// The baseline is informational: a run whose implementation ran
	// everything and agreed with Java is complete whatever the baseline did.
	complete := &PerfReport{Workloads: []PerfWorkload{{Name: "hash-index", ResultsMatch: true, BaselineError: "exit status 2"}, {Name: "produce", ResultsMatch: true, BaselineResultsMatch: &differ}}}
	if err := complete.Complete(); err != nil {
		t.Errorf("Complete = %v for a run whose baseline alone failed", err)
	}

	// Without a baseline the table keeps its columns.
	r.Baseline = ""
	if md := r.Markdown(); !strings.Contains(md, "| Metric | Java | rust | Ratio | |") || strings.Contains(md, "vs go") {
		t.Errorf("markdown without a baseline:\n%s", md)
	}
}

func TestSameWorkChecksEveryProcess(t *testing.T) {
	samples := func() []perfSample {
		s := perfSamples("123", 1, 2, 3)
		for i := range s {
			if err := json.Unmarshal([]byte(`{"phases":{"scan":{"ops":5,"ns":[10,20]}}}`), &s[i].out); err != nil {
				t.Fatal(err)
			}
		}
		return s
	}
	ref := samples()
	if !sameWork(ref, samples(), 2) {
		t.Fatal("matching results rejected")
	}
	for _, change := range []string{"digest", "phase", "operations", "timings"} {
		t.Run(change, func(t *testing.T) {
			got := samples()
			last := &got[2].out
			p := last.Phases["scan"]
			switch change {
			case "digest":
				last.Digest = "456"
			case "phase":
				delete(last.Phases, "scan")
			case "operations":
				p.Ops++
				last.Phases["scan"] = p
			case "timings":
				p.Ns = p.Ns[:1]
				last.Phases["scan"] = p
			}
			if sameWork(ref, got, 2) {
				t.Fatal("mismatch in last process went undetected")
			}
		})
	}
}

func TestRunPerfRejectsEmptyRuns(t *testing.T) {
	for _, o := range []PerfOptions{
		{Records: 1, Iterations: 1},
		{Records: 1, Runs: 1},
		{Iterations: 1, Runs: 1},
	} {
		if _, err := RunPerf("", "test", nil, "", o); err == nil || !strings.Contains(err.Error(), "positive") {
			t.Errorf("RunPerf(%+v) returned %v", o, err)
		}
	}
}
