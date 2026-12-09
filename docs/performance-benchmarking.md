# Performance Benchmarking (Java vs Go)

This repository now includes a reproducible benchmark harness for comparing
core Java Hollow (`third_party/hollow-java/hollow-perf`) and Go Hollow
(`go/`) performance.

## What is benchmarked

The comparison currently aligns these workloads:

- Primary-key index build
- Primary-key index lookup
- Hash index build
- Hash index lookup
- Snapshot round-trip in memory
- Dataset resident memory after load and GC (Java + Go)

Go also includes an additional benchmark for delta transition application:

- Snapshot read + delta apply

The JMH-aligned round-trip benchmark uses `read.ReadSnapshotWithoutRecords`
(which is now equivalent to `read.ReadSnapshot`) and matches Java's compact
read-state behavior.

By default, `tools/perf/run_go_benchmarks.sh` runs only the `JMHAligned`
Go benchmarks used in the Java/Go comparison table to reduce cross-benchmark
interference from unrelated workloads.

## Run the full comparison

From the repository root:

`tools/perf/run_comparison.sh`

This writes:

- `tools/perf/results/java_go_comparison_report.md`
- `tools/perf/results/java_go_comparison_table.md`
- `tools/perf/results/java_go_dataset_memory_table.md`
- raw Go output, Java JMH JSON, and Java benchmark logs in the same directory.

## Tuning benchmark rigor

You can tune run duration with environment variables:

- `GO_BENCHTIME` (default: `1s`)
- `GO_BENCH_COUNT` (default: `1`)
- `GO_BENCH_PATTERN` (default: JMH-aligned workloads only)
- `JAVA_WARMUP_ITERS` (default: `2`)
- `JAVA_MEASURE_ITERS` (default: `3`)
- `JAVA_WARMUP_TIME` (default: `1s`)
- `JAVA_MEASURE_TIME` (default: `1s`)
- `JAVA_FORKS` (default: `1`)
- `DATASET_MEMORY_RECORD_COUNT` (default: `1000000`)

Example:

`GO_BENCHTIME=1s GO_BENCH_COUNT=3 JAVA_WARMUP_ITERS=3 JAVA_MEASURE_ITERS=5 tools/perf/run_comparison.sh`

## Notes for publishing numbers

- Use dedicated benchmark hardware with minimal background load.
- Pin CPU scaling/governor where possible.
- Re-run multiple times and publish median values, not a single run.
- Keep JVM and Go versions fixed for comparison runs.
- Include the generated raw outputs alongside any published summary table.
- For resident-memory claims, use the post-GC dataset-memory section in the report
  (`java_go_dataset_memory_table.md`) rather than allocation-rate (`B/op`) metrics.
