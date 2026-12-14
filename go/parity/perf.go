// SPDX-License-Identifier: Apache-2.0

package parity

import (
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"runtime/debug"
	"sort"
	"strings"
	"time"

	"github.com/shadow-technologies/hollow-native/go/parity/scenario"
)

// PerfOptions sizes a performance comparison.
type PerfOptions struct {
	// Records is the number of top-level records in the dataset.
	Records int `json:"records"`
	// Iterations is how often each workload repeats inside one process; the
	// first iteration is reported as "first", the rest as "steady".
	Iterations int `json:"iterations"`
	// Runs is the number of fresh processes per workload and implementation.
	Runs int `json:"runs"`
	// JavaArgs are extra JVM flags for the reference (e.g. -Xmx2g).
	JavaArgs []string `json:"javaArgs"`
	// Tolerance is the relative slack before a metric counts as worse than
	// the reference (0.10 = 10%), absorbing run-to-run noise. The same
	// tolerance applies to the comparison with the baseline.
	Tolerance float64 `json:"tolerance"`
	// BaselineName and BaselineCommand, when BaselineCommand is set, name a
	// second implementation's driver that runs every workload too, on the
	// same inputs and in the same run, alternating with the reference and
	// the implementation process by process. The report then compares the
	// implementation with it as well as with the reference. The comparison
	// with the baseline is informational: Complete and the reference
	// ratios do not depend on it.
	BaselineName    string   `json:"baseline,omitempty"`
	BaselineCommand []string `json:"-"`
	// SourceDirs are directories, relative to the repository root, that hold
	// sources of what is measured besides go/ and parity/ (such as rust/ for
	// the Rust implementation); uncommitted changes in them set
	// PerfEnvironment.SourceModified.
	SourceDirs []string `json:"sourceDirs,omitempty"`
}

// PerfEnvironment describes what a comparison ran on and with, so that a
// recorded run states its conditions.
type PerfEnvironment struct {
	OS   string `json:"os"`
	Arch string `json:"arch"`
	CPUs int    `json:"cpus"`
	// CPUModel and MemoryBytes are read from /proc on Linux, and empty
	// elsewhere.
	CPUModel    string `json:"cpuModel,omitempty"`
	MemoryBytes int64  `json:"memoryBytes,omitempty"`
	// Toolchain is the compiler that built the implementation's driver, such
	// as go1.25.4; the caller that built it fills it in. BaselineToolchain
	// is the same for the baseline's driver, when there is one.
	Toolchain         string `json:"toolchain,omitempty"`
	BaselineToolchain string `json:"baselineToolchain,omitempty"`
	// Java is the first line of `java -version`.
	Java string `json:"java"`
	// Reference is the tag (or description) of the Java Hollow checkout in
	// third_party/hollow-java, and ReferenceCommit its commit.
	Reference       string `json:"reference"`
	ReferenceCommit string `json:"referenceCommit"`
	// Commit is the commit of this repository the run measured, and
	// SourceModified reports uncommitted changes under go/, parity/ or
	// PerfOptions.SourceDirs at the time, in which case the run measured
	// something else.
	Commit         string `json:"commit"`
	SourceModified bool   `json:"sourceModified"`
}

// PerfMetric is one compared measurement. Lower is better for all of them.
type PerfMetric struct {
	Workload string  `json:"workload"`
	Metric   string  `json:"metric"`
	Unit     string  `json:"unit"`
	Ref      float64 `json:"reference"`
	Impl     float64 `json:"implementation"`
	// Ratio is Impl/Ref; at most 1 means the implementation is at least as
	// good as the reference.
	Ratio float64 `json:"ratio"`
	// Worse reports Ratio > 1 + tolerance.
	Worse bool `json:"worse"`
	// Baseline is the baseline implementation's value, when the run had a
	// baseline and it reported this metric; BaselineRatio is Impl/Baseline,
	// and WorseThanBaseline reports BaselineRatio > 1 + tolerance. They are
	// informational.
	Baseline          float64 `json:"baseline,omitempty"`
	BaselineRatio     float64 `json:"baselineRatio,omitempty"`
	WorseThanBaseline bool    `json:"worseThanBaseline,omitempty"`
}

// PerfWorkload is the outcome of one workload.
type PerfWorkload struct {
	Name string `json:"name"`
	What string `json:"what"`
	// ImplError is set when the implementation could not run the workload.
	ImplError string `json:"implementationError,omitempty"`
	// ResultsMatch reports whether every run matched the reference digest,
	// operation counts and number of timings for each reference phase.
	ResultsMatch bool `json:"resultsMatch"`
	// BaselineError is set when the run had a baseline and it could not run
	// the workload. Otherwise, with a baseline, BaselineResultsMatch reports
	// whether the baseline computed the reference's digest; it is nil
	// without a baseline.
	BaselineError        string       `json:"baselineError,omitempty"`
	BaselineResultsMatch *bool        `json:"baselineResultsMatch,omitempty"`
	Metrics              []PerfMetric `json:"metrics"`
}

// PerfReport is a full performance comparison.
type PerfReport struct {
	Impl string `json:"implementation"`
	// Baseline names the baseline implementation (PerfOptions.BaselineName)
	// when the run had one.
	Baseline string `json:"baseline,omitempty"`
	// Date is when the run started, in RFC 3339 form, UTC.
	Date        string          `json:"date"`
	Options     PerfOptions     `json:"options"`
	Environment PerfEnvironment `json:"environment"`
	// Machine and Dataset describe the run in words.
	Machine string `json:"machine"`
	Dataset string `json:"dataset"`
	// Versions is the number of states in the dataset's delta chain;
	// SnapshotBytes the size of its last snapshot, and BlobBytes the size of
	// all its blobs.
	Versions      int            `json:"versions"`
	SnapshotBytes int64          `json:"snapshotBytes"`
	BlobBytes     int64          `json:"blobBytes"`
	Workloads     []PerfWorkload `json:"workloads"`
}

// Worse returns how many metrics are worse than the reference, and how many
// were compared.
func (r *PerfReport) Worse() (worse, total int) {
	for _, w := range r.Workloads {
		for _, m := range w.Metrics {
			total++
			if m.Worse {
				worse++
			}
		}
	}
	return worse, total
}

// WorseThanBaseline returns how many metrics are worse than the baseline's,
// and how many were compared with it; both are zero without a baseline.
func (r *PerfReport) WorseThanBaseline() (worse, total int) {
	for _, w := range r.Workloads {
		for _, m := range w.Metrics {
			if m.Baseline == 0 {
				continue
			}
			total++
			if m.WorseThanBaseline {
				worse++
			}
		}
	}
	return worse, total
}

// Complete reports why a run cannot stand for the implementation's
// performance (a workload the implementation could not run, or one whose
// results differ from the reference's), or nil.
func (r *PerfReport) Complete() error {
	var problems []string
	for _, w := range r.Workloads {
		switch {
		case w.ImplError != "":
			problems = append(problems, w.Name+": the implementation could not run it")
		case !w.ResultsMatch:
			problems = append(problems, w.Name+": the results differ from the reference's")
		}
	}
	if len(problems) > 0 {
		return fmt.Errorf("incomplete comparison: %s", strings.Join(problems, "; "))
	}
	return nil
}

// benchOutput mirrors the JSON every driver writes for a bench workload.
type benchOutput struct {
	Phases map[string]struct {
		Ops int64   `json:"ops"`
		Ns  []int64 `json:"ns"`
	} `json:"phases"`
	Counters     map[string]int64 `json:"counters"`
	HeapBytes    int64            `json:"heapBytes"`
	PeakRSSBytes int64            `json:"peakRssBytes"`
	Digest       string           `json:"digest"`
}

type perfSample struct {
	out      benchOutput
	wall     time.Duration
	cpu      time.Duration
	rssBytes int64
}

// RunPerf compares the implementation's driver binary against the Java
// reference on identical inputs, and against the baseline's driver too when
// o.BaselineCommand is set. Read-side workloads consume blobs produced by
// the reference, so a producer defect cannot skew them.
//
// Within a workload the processes alternate between the drivers run by run
// (reference, implementation, baseline, reference, ...), so that load on
// the machine that drifts during the run affects them alike.
//
// Every measurement runs in a fresh process, so wall time, CPU time and peak
// RSS include runtime startup (and, for Java, JIT warm-up), which is what a
// deployment pays. In-process timings are reported both for the first
// iteration and for the steady state.
func RunPerf(root, implName string, implCommand []string, workDir string, o PerfOptions) (*PerfReport, error) {
	if o.Runs < 1 || o.Iterations < 1 || o.Records < 1 {
		return nil, fmt.Errorf("performance runs, iterations and records must all be positive")
	}
	started := time.Now().UTC()
	jar, err := BuildJavaDriver(root)
	if err != nil {
		return nil, err
	}
	refCommand := append(append([]string{"java"}, o.JavaArgs...), "-jar", jar)

	gen := scenario.GenOptions{Seed: 42, Records: o.Records, Cycles: 4, AddRate: 0.03, ModifyRate: 0.05, RemoveRate: 0.03, NullRate: 0.05}
	scn := scenario.Generate("perf-catalog", scenario.CatalogModel(), gen)
	scenarioPath, err := scn.Save(filepath.Join(workDir, "scenario"))
	if err != nil {
		return nil, err
	}
	// The dataset now lives on disk; release it so the orchestrator does not
	// compete for memory with the processes it is about to measure.
	scn = nil
	debug.FreeOSMemory()
	blobs := filepath.Join(workDir, "blobs")
	if out, err := exec.Command(refCommand[0], append(refCommand[1:], "produce", "--scenario", scenarioPath, "--out", blobs)...).CombinedOutput(); err != nil {
		return nil, fmt.Errorf("reference could not produce the perf dataset: %w\n%s", err, head(string(out), 20))
	}
	store, err := ListStore(blobs)
	if err != nil {
		return nil, err
	}
	chain := store.Chain()
	if len(chain) < 2 {
		return nil, fmt.Errorf("perf dataset has no delta chain")
	}
	first, last := fmt.Sprint(chain[0]), fmt.Sprint(chain[len(chain)-1])
	var deltas []string
	var blobBytes int64
	for i := 1; i < len(chain); i++ {
		deltas = append(deltas, fmt.Sprintf("%d-%d", chain[i-1], chain[i]))
	}
	for _, size := range store.Sizes {
		blobBytes += size
	}

	env := perfEnvironment(root, refCommand[0], o.SourceDirs)
	report := &PerfReport{
		Impl:        implName,
		Baseline:    o.BaselineName,
		Date:        started.Format(time.RFC3339),
		Options:     o,
		Environment: env,
		Machine:     env.describe(),
		Dataset: fmt.Sprintf("%d top-level records, %d versions, snapshot %s, %s of blobs in total",
			o.Records, len(chain), byteSize(store.Sizes["snapshot-"+last]), byteSize(blobBytes)),
		Versions:      len(chain),
		SnapshotBytes: store.Sizes["snapshot-"+last],
		BlobBytes:     blobBytes,
	}
	workloads := []struct {
		name, what string
		args       []string
	}{
		{"load-snapshot", "read a snapshot from disk into a queryable state", []string{"--blobs", blobs, "--snapshot", last}},
		{"apply-deltas", "apply the forward delta chain to a loaded state", []string{"--blobs", blobs, "--snapshot", first, "--deltas", strings.Join(deltas, ",")}},
		{"read-all", "read every field of every record", []string{"--blobs", blobs, "--snapshot", last}},
		{"primary-key-index", "build a primary key index, then look up every key and as many misses", []string{"--blobs", blobs, "--snapshot", last, "--type", "Title", "--field", "id"}},
		{"hash-index", "build a hash index on a low-cardinality field, then query it once per record", []string{"--blobs", blobs, "--snapshot", last, "--type", "Title", "--field", "year"}},
		{"produce", "populate a write state and serialize a snapshot, then a delta and reverse delta", []string{"--scenario", scenarioPath}},
		{"populate-concurrent", "populate a write state from one thread, then from four at once", []string{"--scenario", scenarioPath, "--workers", "4"}},
	}
	hasBaseline := len(o.BaselineCommand) > 0
	for _, w := range workloads {
		args := append([]string{"bench", "--workload", w.name, "--iterations", fmt.Sprint(o.Iterations)}, w.args...)
		var ref, impl, base []perfSample
		var implErr, baseErr error
		for run := 0; run < o.Runs; run++ {
			sample, err := perfRun(refCommand, args, workDir, fmt.Sprintf("reference-java-%s-%d", w.name, run))
			if err != nil {
				return nil, fmt.Errorf("reference failed workload %s: %w", w.name, err)
			}
			ref = append(ref, sample)
			// A driver that failed once is not run again for this workload.
			if implErr == nil {
				sample, implErr = perfRun(implCommand, args, workDir, fmt.Sprintf("impl-%s-%s-%d", implName, w.name, run))
				impl = append(impl, sample)
			}
			if hasBaseline && baseErr == nil {
				sample, baseErr = perfRun(o.BaselineCommand, args, workDir, fmt.Sprintf("baseline-%s-%s-%d", o.BaselineName, w.name, run))
				base = append(base, sample)
			}
		}
		result := PerfWorkload{Name: w.name, What: w.what}
		if hasBaseline {
			if baseErr != nil {
				result.BaselineError = head(baseErr.Error(), 4)
				base = nil
			} else {
				match := sameWork(ref, base, o.Iterations)
				result.BaselineResultsMatch = &match
			}
		}
		if implErr != nil {
			result.ImplError = head(implErr.Error(), 4)
		} else {
			result.ResultsMatch = sameWork(ref, impl, o.Iterations)
			result.Metrics = compareSamples(w.name, ref, impl, base, o.Tolerance)
		}
		report.Workloads = append(report.Workloads, result)
	}
	return report, nil
}

// perfEnvironment probes the machine, the JVM and the two git checkouts. A
// probe that fails leaves its field empty rather than failing the run.
func perfEnvironment(root, java string, sourceDirs []string) PerfEnvironment {
	env := PerfEnvironment{OS: runtime.GOOS, Arch: runtime.GOARCH, CPUs: runtime.NumCPU()}
	if data, err := os.ReadFile("/proc/cpuinfo"); err == nil {
		for _, line := range strings.Split(string(data), "\n") {
			if key, value, ok := strings.Cut(line, ":"); ok && strings.TrimSpace(key) == "model name" {
				env.CPUModel = strings.Join(strings.Fields(value), " ")
				break
			}
		}
	}
	if data, err := os.ReadFile("/proc/meminfo"); err == nil {
		for _, line := range strings.Split(string(data), "\n") {
			var kib int64
			if _, err := fmt.Sscanf(line, "MemTotal: %d kB", &kib); err == nil {
				env.MemoryBytes = kib << 10
				break
			}
		}
	}
	// java -version prints to standard error.
	if out, err := exec.Command(java, "-version").CombinedOutput(); err == nil {
		env.Java, _, _ = strings.Cut(strings.TrimSpace(string(out)), "\n")
	}
	git := func(dir string, args ...string) string {
		out, err := exec.Command("git", append([]string{"-C", dir}, args...)...).Output()
		if err != nil {
			return ""
		}
		return strings.TrimSpace(string(out))
	}
	reference := filepath.Join(root, "third_party", "hollow-java")
	env.Reference = git(reference, "describe", "--tags", "--always")
	env.ReferenceCommit = git(reference, "rev-parse", "HEAD")
	env.Commit = git(root, "rev-parse", "HEAD")
	env.SourceModified = git(root, append([]string{"status", "--porcelain", "--", "go", "parity"}, sourceDirs...)...) != ""
	return env
}

// describe is the machine in words: "linux/amd64, 4 CPUs (model), 7.8 GiB".
func (e PerfEnvironment) describe() string {
	s := fmt.Sprintf("%s/%s, %d CPUs", e.OS, e.Arch, e.CPUs)
	if e.CPUModel != "" {
		s += " (" + e.CPUModel + ")"
	}
	if e.MemoryBytes > 0 {
		s += ", " + byteSize(e.MemoryBytes) + " of memory"
	}
	return s
}

// perfRun runs one workload in a fresh process; tag names its output file.
func perfRun(command, args []string, workDir, tag string) (perfSample, error) {
	out := filepath.Join(workDir, "results", tag+".json")
	if err := os.MkdirAll(filepath.Dir(out), 0o755); err != nil {
		return perfSample{}, err
	}
	cmd := exec.Command(command[0], append(append(append([]string(nil), command[1:]...), args...), "--out", out)...)
	start := time.Now()
	output, err := cmd.CombinedOutput()
	wall := time.Since(start)
	if err != nil {
		return perfSample{}, fmt.Errorf("%w\n%s", err, head(strings.TrimSpace(string(output)), 8))
	}
	data, err := os.ReadFile(out)
	if err != nil {
		return perfSample{}, err
	}
	sample := perfSample{wall: wall, cpu: cmd.ProcessState.UserTime() + cmd.ProcessState.SystemTime(), rssBytes: peakRSS(cmd.ProcessState)}
	if err := json.Unmarshal(data, &sample.out); err != nil {
		return perfSample{}, fmt.Errorf("malformed bench output %s: %w", out, err)
	}
	// Prefer the driver's own reading of the kernel high-water mark: on
	// Linux the exit rusage of a child is floored at its parent's RSS.
	if sample.out.PeakRSSBytes > 0 {
		sample.rssBytes = sample.out.PeakRSSBytes
	}
	return sample, nil
}

// sameWork checks every process contributing to the medians. A driver
// must time the same number of operations in each phase as Java does.
// Otherwise even matching digests can hide an incorrect per-operation cost.
func sameWork(ref, samples []perfSample, iterations int) bool {
	if len(ref) == 0 || len(samples) != len(ref) {
		return false
	}
	for i, r := range ref {
		got := samples[i].out
		if r.out.Digest == "" || r.out.Digest != got.Digest || len(r.out.Phases) == 0 {
			return false
		}
		for name, want := range r.out.Phases {
			p, ok := got.Phases[name]
			if !ok || want.Ops <= 0 || p.Ops != want.Ops || len(p.Ns) != iterations || len(want.Ns) != iterations {
				return false
			}
		}
	}
	return true
}

// compareSamples turns the samples of one workload into metrics; base holds
// the baseline's samples, or nothing.
func compareSamples(workload string, ref, impl, base []perfSample, tolerance float64) []PerfMetric {
	var metrics []PerfMetric
	add := func(metric, unit string, value func(perfSample) (float64, bool)) {
		r, okR := medianOf(ref, value)
		i, okI := medianOf(impl, value)
		if !okR || !okI {
			return
		}
		m := PerfMetric{Workload: workload, Metric: metric, Unit: unit, Ref: r, Impl: i}
		if r > 0 {
			m.Ratio = i / r
			m.Worse = m.Ratio > 1+tolerance
		}
		if b, okB := medianOf(base, value); okB && b > 0 {
			m.Baseline = b
			m.BaselineRatio = i / b
			m.WorseThanBaseline = m.BaselineRatio > 1+tolerance
		}
		metrics = append(metrics, m)
	}
	phases := make([]string, 0, len(ref[0].out.Phases))
	for name := range ref[0].out.Phases {
		phases = append(phases, name)
	}
	sort.Strings(phases)
	for _, phase := range phases {
		perOp := func(pick func(ns []int64) (float64, bool)) func(perfSample) (float64, bool) {
			return func(s perfSample) (float64, bool) {
				p, ok := s.out.Phases[phase]
				if !ok || p.Ops == 0 || len(p.Ns) == 0 {
					return 0, false
				}
				v, ok := pick(p.Ns)
				return v / float64(p.Ops), ok
			}
		}
		add(phase+" latency, steady", "ns/op", perOp(func(ns []int64) (float64, bool) {
			if len(ns) < 2 {
				return 0, false
			}
			rest := append([]int64(nil), ns[1:]...)
			sort.Slice(rest, func(a, b int) bool { return rest[a] < rest[b] })
			return float64(rest[len(rest)/2]), true
		}))
		add(phase+" latency, first", "ns/op", perOp(func(ns []int64) (float64, bool) { return float64(ns[0]), true }))
	}
	add("retained heap", "bytes", func(s perfSample) (float64, bool) { return float64(s.out.HeapBytes), s.out.HeapBytes > 0 })
	counters := make([]string, 0, len(ref[0].out.Counters))
	for name := range ref[0].out.Counters {
		counters = append(counters, name)
	}
	sort.Strings(counters)
	for _, name := range counters {
		if name == "inputRecords" {
			continue
		}
		add(counterLabel(name), "bytes", func(s perfSample) (float64, bool) {
			v, ok := s.out.Counters[name]
			return float64(v), ok && v > 0
		})
	}
	// A workload that reports how much input it loaded spends most of its
	// process parsing that input rather than in the library, so whole-process
	// figures would compare the drivers' JSON handling, not the
	// implementations. Its heap figure is already net of the input.
	if _, inputDominated := ref[0].out.Counters["inputRecords"]; inputDominated {
		return metrics
	}
	add("process peak RSS", "bytes", func(s perfSample) (float64, bool) { return float64(s.rssBytes), s.rssBytes > 0 })
	add("process CPU time", "ns", func(s perfSample) (float64, bool) { return float64(s.cpu.Nanoseconds()), true })
	add("process wall time", "ns", func(s perfSample) (float64, bool) { return float64(s.wall.Nanoseconds()), true })
	return metrics
}

func counterLabel(name string) string {
	switch name {
	case "indexHeapBytes":
		return "index heap"
	case "snapshotBytes":
		return "snapshot size on disk"
	case "deltaBytes":
		return "delta size on disk"
	case "reverseDeltaBytes":
		return "reverse delta size on disk"
	}
	return name
}

func medianOf(samples []perfSample, value func(perfSample) (float64, bool)) (float64, bool) {
	var values []float64
	for _, s := range samples {
		if v, ok := value(s); ok {
			values = append(values, v)
		}
	}
	if len(values) == 0 {
		return 0, false
	}
	sort.Float64s(values)
	return values[len(values)/2], true
}

func byteSize(n int64) string {
	switch {
	case n >= 1<<30:
		return fmt.Sprintf("%.2f GiB", float64(n)/(1<<30))
	case n >= 1<<20:
		return fmt.Sprintf("%.1f MiB", float64(n)/(1<<20))
	case n >= 1<<10:
		return fmt.Sprintf("%.1f KiB", float64(n)/(1<<10))
	}
	return fmt.Sprintf("%d B", n)
}

func formatMetric(v float64, unit string) string {
	switch unit {
	case "bytes":
		return byteSize(int64(v))
	case "ns", "ns/op":
		suffix := ""
		if unit == "ns/op" {
			suffix = "/op"
		}
		switch {
		case v >= 1e9:
			return fmt.Sprintf("%.2f s%s", v/1e9, suffix)
		case v >= 1e6:
			return fmt.Sprintf("%.1f ms%s", v/1e6, suffix)
		case v >= 1e3:
			return fmt.Sprintf("%.1f µs%s", v/1e3, suffix)
		}
		return fmt.Sprintf("%.1f ns%s", v, suffix)
	}
	return fmt.Sprintf("%g %s", v, unit)
}

// Markdown renders the comparison.
func (r *PerfReport) Markdown() string {
	var b strings.Builder
	fmt.Fprintf(&b, "# Hollow performance report: %s vs Java reference", r.Impl)
	if r.Baseline != "" {
		fmt.Fprintf(&b, " (and vs %s)", r.Baseline)
	}
	b.WriteString("\n\n")
	fmt.Fprintf(&b, "- Date: %s\n- Machine: %s\n- Dataset: %s\n", r.Date, r.Machine, r.Dataset)
	e := r.Environment
	fmt.Fprintf(&b, "- Versions: %s", e.Toolchain)
	if r.Baseline != "" {
		fmt.Fprintf(&b, " (baseline %s: %s)", r.Baseline, e.BaselineToolchain)
	}
	fmt.Fprintf(&b, ", Java Hollow %s (%s), JVM %s; this repository at %s", e.Reference, e.ReferenceCommit, e.Java, e.Commit)
	if e.SourceModified {
		b.WriteString(" with uncommitted changes")
	}
	b.WriteString("\n")
	fmt.Fprintf(&b, "- Method: %d fresh processes per workload and implementation (median reported), %d iterations inside each; ", r.Options.Runs, r.Options.Iterations)
	fmt.Fprintf(&b, "\"first\" is the first iteration, \"steady\" the median of the rest.\n")
	fmt.Fprintf(&b, "- Ratio is %s/Java; lower is better, and above %.2f counts as worse than the reference.\n", r.Impl, 1+r.Options.Tolerance)
	if r.Baseline != "" {
		fmt.Fprintf(&b, "- Baseline: %[2]s ran every workload too, alternating with Java and %[1]s process by process; \"vs %[2]s\" is %[1]s/%[2]s, above %.2[3]f marked worse than %[2]s. It is informational: only the ratio to Java is enforced.\n", r.Impl, r.Baseline, 1+r.Options.Tolerance)
	}
	for _, w := range r.Workloads {
		fmt.Fprintf(&b, "\n## `%s`\n\n%s.\n\n", w.Name, strings.ToUpper(w.What[:1])+w.What[1:])
		if w.BaselineError != "" {
			fmt.Fprintf(&b, "**The baseline, %s, could not run this workload:**\n\n```\n%s\n```\n\n", r.Baseline, w.BaselineError)
		} else if w.BaselineResultsMatch != nil && !*w.BaselineResultsMatch {
			fmt.Fprintf(&b, "**Baseline results differ:** %s did not match Java's digest or phase counts, so its timings below are indicative only.\n\n", r.Baseline)
		}
		if w.ImplError != "" {
			fmt.Fprintf(&b, "**%s could not run this workload:**\n\n```\n%s\n```\n", r.Impl, w.ImplError)
			continue
		}
		if !w.ResultsMatch {
			fmt.Fprintf(&b, "**Results differ:** a digest or phase count differed from Java in at least one run. Treat the timings below as indicative only.\n\n")
		}
		if r.Baseline == "" {
			fmt.Fprintf(&b, "| Metric | Java | %s | Ratio | |\n|---|---:|---:|---:|---|\n", r.Impl)
		} else {
			fmt.Fprintf(&b, "| Metric | Java | %s | %s | Ratio | vs %s | |\n|---|---:|---:|---:|---:|---:|---|\n", r.Impl, r.Baseline, r.Baseline)
		}
		for _, m := range w.Metrics {
			verdict := "ok"
			if m.Worse {
				verdict = "**worse**"
			}
			if r.Baseline == "" {
				fmt.Fprintf(&b, "| %s | %s | %s | %.2f | %s |\n", m.Metric, formatMetric(m.Ref, m.Unit), formatMetric(m.Impl, m.Unit), m.Ratio, verdict)
				continue
			}
			baseline, vsBaseline := "–", "–"
			if m.Baseline != 0 {
				baseline, vsBaseline = formatMetric(m.Baseline, m.Unit), fmt.Sprintf("%.2f", m.BaselineRatio)
				if m.WorseThanBaseline {
					verdict += ", **worse than " + r.Baseline + "**"
				}
			}
			fmt.Fprintf(&b, "| %s | %s | %s | %s | %.2f | %s | %s |\n", m.Metric, formatMetric(m.Ref, m.Unit), formatMetric(m.Impl, m.Unit), baseline, m.Ratio, vsBaseline, verdict)
		}
	}
	worse, total := r.Worse()
	fmt.Fprintf(&b, "\n## Summary\n\n%d of %d metrics are worse than the reference.\n", worse, total)
	if r.Baseline != "" {
		worse, total := r.WorseThanBaseline()
		fmt.Fprintf(&b, "%d of %d metrics compared with %s are worse than %s's (informational).\n", worse, total, r.Baseline, r.Baseline)
	}
	return b.String()
}
