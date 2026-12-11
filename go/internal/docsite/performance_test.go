// SPDX-License-Identifier: Apache-2.0

package docsite

// The measured numbers on docs/compatibility/performance.md come from a
// recorded run of the parity suite's performance comparison
// (go test ./parity -run TestPerformance -parity.perf -parity.perf.record),
// committed as docs/compatibility/performance/<implementation>.json. The
// page's tables and the sentences around them that state the conditions
// of the run are generated from that file, between the markers
// <!-- perf:<implementation>:begin --> and <!-- perf:<implementation>:end -->;
// TestDocsPerformancePage fails when they differ from what the file
// produces, and -update rewrites them.

import (
	"encoding/json"
	"fmt"
	"math"
	"os"
	"path"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
	"time"

	"github.com/shadow-technologies/hollow-native/go/parity"
)

const perfPage = "compatibility/performance.md"

// perfImpls are the implementations with a recorded run, each with its
// file under docs/ and its name in the tables.
var perfImpls = []struct{ name, file, label string }{
	{name: "go", file: "compatibility/performance/go.json", label: "Go"},
	{name: "rust", file: "compatibility/performance/rust.json", label: "Rust"},
}

// implLabel returns the name of an implementation in the tables.
func implLabel(name string) string {
	for _, impl := range perfImpls {
		if impl.name == name {
			return impl.label
		}
	}
	return name
}

// perfWorkloads names the comparison's workloads as the page does.
var perfWorkloads = map[string]string{
	"load-snapshot":       "Load a snapshot",
	"apply-deltas":        "Apply deltas",
	"read-all":            "Read every field",
	"primary-key-index":   "Primary key index",
	"hash-index":          "Hash index",
	"produce":             "Produce",
	"populate-concurrent": "Populate concurrently",
}

// perfHighlights are the rows of the main table: a workload's label (empty
// to continue the previous one), the metric as the page names it, and the
// workload and metric of the recorded run it shows.
var perfHighlights = []struct{ label, metric, workload, recorded string }{
	{"Load a snapshot", "latency", "load-snapshot", "load latency, steady"},
	{"", "retained heap", "load-snapshot", "retained heap"},
	{"", "process peak RSS", "load-snapshot", "process peak RSS"},
	{"Apply a delta", "latency per delta", "apply-deltas", "apply latency, steady"},
	{"", "retained heap", "apply-deltas", "retained heap"},
	{"Read every field of every record", "latency per value", "read-all", "scan latency, steady"},
	{"Primary key index", "build", "primary-key-index", "build latency, steady"},
	{"", "lookup", "primary-key-index", "lookup latency, steady"},
	{"", "index memory", "primary-key-index", "index heap"},
	{"Hash index", "build", "hash-index", "build latency, steady"},
	{"", "lookup", "hash-index", "lookup latency, steady"},
	{"", "index memory", "hash-index", "index heap"},
	{"Produce a snapshot cycle", "latency per record", "produce", "snapshot-cycle latency, steady"},
	{"Produce a delta cycle", "latency per record", "produce", "delta-cycle latency, steady"},
	{"", "write state retained heap", "produce", "retained heap"},
	{"Blobs produced", "snapshot size", "produce", "snapshot size on disk"},
	{"", "delta size", "produce", "delta size on disk"},
	{"", "reverse delta size", "produce", "reverse delta size on disk"},
	{"Populate from one thread", "latency per record", "populate-concurrent", "populate, 1 worker latency, steady"},
	{"Populate from four threads", "latency per record", "populate-concurrent", "populate, 4 workers latency, steady"},
}

// nearOne is how close to 1 a ratio must be for the page to call it out as
// one to re-measure at production scale.
const nearOne = 0.15

// TestDocsPerformancePage checks that the generated part of the measured
// performance page is what each implementation's recorded run produces,
// and that each recorded run is complete. With -update it rewrites the
// page.
func TestDocsPerformancePage(t *testing.T) {
	path := filepath.Join(docsDir, perfPage)
	page := readFile(t, path)
	updated := page
	for _, impl := range perfImpls {
		var report parity.PerfReport
		data := readFile(t, filepath.Join(docsDir, impl.file))
		if err := json.Unmarshal([]byte(data), &report); err != nil {
			t.Fatalf("docs/%s: %v", impl.file, err)
		}
		if report.Impl != impl.name {
			t.Errorf("docs/%s: records implementation %q, want %q", impl.file, report.Impl, impl.name)
		}
		if err := report.Complete(); err != nil {
			t.Errorf("docs/%s: %v", impl.file, err)
		}
		want, err := renderPerf(impl.name, impl.label, impl.file, &report)
		if err != nil {
			t.Errorf("docs/%s: %v", impl.file, err)
			continue
		}
		begin := "<!-- perf:" + impl.name + ":begin -->\n"
		end := "<!-- perf:" + impl.name + ":end -->"
		before, rest, ok1 := strings.Cut(updated, begin)
		have, after, ok2 := strings.Cut(rest, end)
		if !ok1 || !ok2 {
			t.Errorf("docs/%s: no %s ... %s section for %s", perfPage, strings.TrimSpace(begin), end, impl.label)
			continue
		}
		if have != want {
			if !*update {
				t.Errorf("docs/%s: the %s measurements differ from docs/%s; regenerate them with\n\tgo test ./internal/docsite -run TestDocsPerformancePage -update",
					perfPage, impl.label, impl.file)
			}
			updated = before + begin + want + end + after
		}
	}
	if *update && updated != page {
		if err := os.WriteFile(path, []byte(updated), 0o644); err != nil {
			t.Fatal(err)
		}
	}
}

// renderPerf writes the generated part of the page for one recorded run:
// the conditions of the run, the main table, a note on ratios close to 1,
// and every metric in a collapsed block.
func renderPerf(name, label, file string, r *parity.PerfReport) (string, error) {
	metrics := map[[2]string]parity.PerfMetric{}
	for _, w := range r.Workloads {
		for _, m := range w.Metrics {
			metrics[[2]string{w.Name, m.Metric}] = m
		}
	}
	date, err := time.Parse(time.RFC3339, r.Date)
	if err != nil {
		return "", fmt.Errorf("date %q: %v", r.Date, err)
	}
	e := r.Environment
	if e.Commit == "" || e.Toolchain == "" || e.Java == "" || e.Reference == "" {
		return "", fmt.Errorf("the run does not record its commit, toolchain, JVM and reference version")
	}
	var b strings.Builder
	fmt.Fprintf(&b, "<!-- Generated from docs/%s by go test ./internal/docsite -run TestDocsPerformancePage -update; edit that file's run, not this section. -->\n\n", file)

	commit := e.Commit
	if len(commit) > 12 {
		commit = commit[:12]
	}
	modified := ""
	if e.SourceModified {
		modified = " with uncommitted changes"
	}
	fmt.Fprintf(&b, "The recorded run ([`%s`](%s/docs/%s)) was measured on %s, at commit `%s`%s of this repository, with %s, %s and Java Hollow %s, on %s.\n",
		path.Base(file), repoBlob, file, date.Format("2 January 2006"), commit, modified, e.Toolchain, javaName(e.Java), strings.TrimPrefix(e.Reference, "v"), machine(e))
	fmt.Fprintf(&b, "Its data set is small: %s top-level records in %d versions (a %s snapshot, %s of blobs in all). ",
		thousands(r.Options.Records), r.Versions, size(float64(r.SnapshotBytes)), size(float64(r.BlobBytes)))
	fmt.Fprintf(&b, "Each workload ran in %d fresh processes per implementation, with %d iterations in each; figures are medians, and latencies are steady state unless noted. ",
		r.Options.Runs, r.Options.Iterations)
	fmt.Fprintf(&b, "The ratio is %s divided by Java; lower is better.\n\n", label)
	baseline := ""
	if r.Baseline != "" {
		baseline = implLabel(r.Baseline)
		toolchain := e.BaselineToolchain
		if toolchain == "" {
			toolchain = "an unrecorded toolchain"
		}
		fmt.Fprintf(&b, "%s ran every workload in the same run, on the same inputs, as an informational baseline (built with %s); the tables show its figures and %s divided by %s. ",
			baseline, toolchain, label, baseline)
		worse, total := r.WorseThanBaseline()
		var names []string
		for _, w := range r.Workloads {
			for _, m := range w.Metrics {
				if m.WorseThanBaseline {
					wl := perfWorkloads[w.Name]
					if wl == "" {
						wl = w.Name
					}
					names = append(names, fmt.Sprintf("%s, %s, %.2f", strings.ToLower(wl[:1])+wl[1:], m.Metric, m.BaselineRatio))
				}
			}
		}
		if worse == 0 {
			fmt.Fprintf(&b, "None of the %d metrics compared with %s was above %s's by more than the %.0f%% tolerance.\n\n", total, baseline, baseline, r.Options.Tolerance*100)
		} else {
			fmt.Fprintf(&b, "Of the %d metrics compared with %s, %d %s above %s's by more than the %.0f%% tolerance (%s).\n\n",
				total, baseline, worse, map[bool]string{true: "was", false: "were"}[worse == 1], baseline, r.Options.Tolerance*100, strings.Join(names, "; "))
		}
	}

	worse, total := r.Worse()
	atOrBelow := 0
	for _, w := range r.Workloads {
		for _, m := range w.Metrics {
			if m.Ratio <= 1 {
				atOrBelow++
			}
		}
	}
	switch {
	case atOrBelow == total:
		fmt.Fprintf(&b, "All %d metrics the comparison reports were at or below Java's; these are the main ones:\n\n", total)
	default:
		fmt.Fprintf(&b, "Of the %d metrics the comparison reports, %d were at or below Java's, %d above it by no more than the comparison's %.0f%% tolerance for noise, and %d worse; these are the main ones:\n\n",
			total, atOrBelow, total-atOrBelow-worse, r.Options.Tolerance*100, worse)
	}

	b.WriteString("<div class=\"hn-perf\" markdown>\n\n")
	b.WriteString(perfHeader("", label, baseline))
	for _, h := range perfHighlights {
		m, ok := metrics[[2]string{h.workload, h.recorded}]
		if !ok {
			return "", fmt.Errorf("no metric %q in workload %s, which the page's main table shows", h.recorded, h.workload)
		}
		b.WriteString(perfRow("", h.label, h.metric, m, baseline))
	}
	b.WriteString("\n</div>\n\n")

	// Blob sizes are exact, not measured, so they are not called out.
	var near []string
	group := ""
	for _, h := range perfHighlights {
		if h.label != "" {
			group = h.label
		}
		m := metrics[[2]string{h.workload, h.recorded}]
		if math.Abs(m.Ratio-1) <= nearOne && !strings.HasSuffix(h.recorded, "size on disk") {
			near = append(near, strings.ToLower(group[:1])+group[1:]+", "+h.metric)
		}
	}
	if len(near) > 0 {
		fmt.Fprintf(&b, "The ratios within %.2f of 1 (%s) may not hold at production scale: re-measure them there before relying on them.\n\n",
			nearOne, strings.Join(near, "; "))
	} else {
		b.WriteString("No ratio of the main table is within " + fmt.Sprintf("%.2f", nearOne) + " of 1; still, re-measure at production scale before relying on one.\n\n")
	}

	fmt.Fprintf(&b, "??? note \"All %d metrics of the run\"\n\n", total)
	b.WriteString("    <div class=\"hn-perf\" markdown>\n\n")
	b.WriteString(perfHeader("    ", label, baseline))
	for _, w := range r.Workloads {
		wl := perfWorkloads[w.Name]
		if wl == "" {
			wl = w.Name
		}
		for i, m := range w.Metrics {
			cell := ""
			if i == 0 {
				cell = wl
			}
			b.WriteString(perfRow("    ", cell, m.Metric, m, baseline))
		}
	}
	b.WriteString("\n    </div>\n\n")
	return b.String(), nil
}

// perfHeader returns the header of a measurements table: Java, the
// baseline when the run had one, the implementation, the ratio to the
// baseline, and last the ratio to Java, which the page's style emphasises.
func perfHeader(indent, label, baseline string) string {
	if baseline == "" {
		return fmt.Sprintf("%s| Workload | Metric | Java | %s | %s/Java |\n%s| --- | --- | ---: | ---: | ---: |\n", indent, label, label, indent)
	}
	return fmt.Sprintf("%s| Workload | Metric | Java | %s | %s | %s/%s | %s/Java |\n%s| --- | --- | ---: | ---: | ---: | ---: | ---: |\n",
		indent, baseline, label, label, baseline, label, indent)
}

// perfRow returns one row of a measurements table.
func perfRow(indent, workload, metric string, m parity.PerfMetric, baseline string) string {
	if baseline == "" {
		return fmt.Sprintf("%s| %s | %s | %s | %s | %.2f |\n", indent, workload, metric, value(m.Ref, m.Unit), value(m.Impl, m.Unit), m.Ratio)
	}
	base, ratio := "n/a", "n/a"
	if m.Baseline != 0 {
		base, ratio = value(m.Baseline, m.Unit), fmt.Sprintf("%.2f", m.BaselineRatio)
	}
	return fmt.Sprintf("%s| %s | %s | %s | %s | %s | %s | %.2f |\n", indent, workload, metric, value(m.Ref, m.Unit), base, value(m.Impl, m.Unit), ratio, m.Ratio)
}

// repoBlob is where links to files of the repository point.
const repoBlob = "https://github.com/shadow-technologies/hollow-native/blob/main"

var javaVersion = regexp.MustCompile(`^(\S+) version "([^"]+)"`)

// javaName turns the first line of java -version into "OpenJDK 17.0.13".
func javaName(line string) string {
	m := javaVersion.FindStringSubmatch(line)
	if m == nil {
		return line
	}
	vendor := map[string]string{"openjdk": "OpenJDK", "java": "Java"}[m[1]]
	if vendor == "" {
		vendor = m[1]
	}
	return vendor + " " + m[2]
}

func machine(e parity.PerfEnvironment) string {
	s := fmt.Sprintf("%s/%s with %d CPUs", e.OS, e.Arch, e.CPUs)
	if e.CPUModel != "" {
		s += " (" + e.CPUModel + ")"
	}
	if e.MemoryBytes > 0 {
		s += " and " + size(float64(e.MemoryBytes)) + " of memory"
	}
	return s
}

// thousands writes n with comma separators: 40,000.
func thousands(n int) string {
	s := fmt.Sprint(n)
	for i := len(s) - 3; i > 0; i -= 3 {
		s = s[:i] + "," + s[i:]
	}
	return s
}

// threeDigits writes v with three significant digits: 4.92, 23.0, 168.
func threeDigits(v float64) string {
	switch {
	case v >= 100:
		return fmt.Sprintf("%.0f", v)
	case v >= 10:
		return fmt.Sprintf("%.1f", v)
	}
	return fmt.Sprintf("%.2f", v)
}

func size(v float64) string {
	switch {
	case v >= 1<<30:
		return threeDigits(v/(1<<30)) + " GiB"
	case v >= 1<<20:
		return threeDigits(v/(1<<20)) + " MiB"
	case v >= 1<<10:
		return threeDigits(v/(1<<10)) + " KiB"
	}
	return fmt.Sprintf("%.0f B", v)
}

// value writes a measurement in its unit: bytes, or nanoseconds (in total
// or per operation, which the metric's name on the page says).
func value(v float64, unit string) string {
	switch unit {
	case "bytes":
		return size(v)
	case "ns", "ns/op":
		switch {
		case v >= 1e9:
			return threeDigits(v/1e9) + " s"
		case v >= 1e6:
			return threeDigits(v/1e6) + " ms"
		case v >= 1e3:
			return threeDigits(v/1e3) + " µs"
		}
		return threeDigits(v) + " ns"
	}
	return fmt.Sprintf("%g %s", v, unit)
}
