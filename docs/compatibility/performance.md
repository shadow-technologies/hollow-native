# Measured performance

Each implementation is required to use no more memory, CPU and disk than Java
Hollow, and to answer no slower. This page gives the last recorded
measurements, how they were taken, and what they do not tell you. After it
you can judge whether the numbers apply to your workload, and rerun them at
your scale.
{ .hn-lead }

## How it is measured

The parity suite's performance comparison generates one data set, has Java
produce the blobs, and runs each workload for both implementations in fresh
processes on identical inputs:

| Workload | Measures |
| --- | --- |
| Load a snapshot | Reading a snapshot from disk into a queryable state. |
| Apply deltas | Applying the forward delta chain to a loaded state. |
| Read every field | Reading every field of every record. |
| Primary key index | Building a primary key index; looking up every key and as many misses. |
| Hash index | Building a hash index on a low-cardinality field; querying it once per record. |
| Produce | Populating a write state and serializing a snapshot, then a delta and a reverse delta. |
| Populate concurrently | Populating a write state from one thread, then from four at once. |

For each it reports latency per operation (first iteration and steady
state), retained heap after garbage collection, index memory, blob sizes on
disk, and the process's peak RSS, CPU time and wall time, as a ratio to Java.
The comparison is kept honest by construction:

* **Same inputs.** Read workloads consume blobs Java produced, so a producer
  defect in the implementation cannot skew them.
* **Same work.** Every process must match Java's digest and phase counts.
  The write benchmarks check distinct record counts. The functional suite
  checks the contents of the records.
* **Fresh processes.** Process metrics include runtime start-up and JIT
  warm-up, which is what a deployment pays.

The method is described in full in the
[parity suite's README](https://github.com/shadow-technologies/hollow-native/blob/main/parity/README.md#performance-checks).
Any metric worse than Java's must be listed in the implementation's
performance known-gaps file
([`parity/known-gaps/go-perf.txt`](https://github.com/shadow-technologies/hollow-native/blob/main/parity/known-gaps/go-perf.txt)
for Go, `rust-perf.txt` for Rust), which is empty.

## Go

The numbers below are the last recorded run of the comparison for Go,
generated from the file it wrote; nobody types them in.

<!-- perf:go:begin -->
<!-- Generated from docs/compatibility/performance/go.json by go test ./internal/docsite -run TestDocsPerformancePage -update; edit that file's run, not this section. -->

The recorded run ([`go.json`](https://github.com/shadow-technologies/hollow-native/blob/main/docs/compatibility/performance/go.json)) was measured on 9 December 2026, at commit `308bbc8d2b40` of this repository, with go1.25.4, OpenJDK 11.0.31 and Java Hollow 7.17.0, on linux/amd64 with 4 CPUs (AMD EPYC) and 7.75 GiB of memory.
Its data set is small: 40,000 top-level records in 4 versions (a 6.89 MiB snapshot, 30.7 MiB of blobs in all). Each workload ran in 3 fresh processes per implementation, with 5 iterations in each; figures are medians, and latencies are steady state unless noted. The ratio is Go divided by Java; lower is better.

All 48 metrics the comparison reports were at or below Java's; these are the main ones:

<div class="hn-perf" markdown>

| Workload | Metric | Java | Go | Go/Java |
| --- | --- | ---: | ---: | ---: |
| Load a snapshot | latency | 24.6 ms | 6.79 ms | 0.28 |
|  | retained heap | 8.54 MiB | 7.07 MiB | 0.83 |
|  | process peak RSS | 82.5 MiB | 21.4 MiB | 0.26 |
| Apply a delta | latency per delta | 18.5 ms | 5.28 ms | 0.29 |
|  | retained heap | 11.6 MiB | 6.95 MiB | 0.60 |
| Read every field of every record | latency per value | 61.6 ns | 23.1 ns | 0.38 |
| Primary key index | build | 2.42 ms | 1.38 ms | 0.57 |
|  | lookup | 134 ns | 52.4 ns | 0.39 |
|  | index memory | 130 KiB | 120 KiB | 0.93 |
| Hash index | build | 17.0 ms | 2.50 ms | 0.15 |
|  | lookup | 2.45 µs | 898 ns | 0.37 |
|  | index memory | 130 KiB | 81.5 KiB | 0.63 |
| Produce a snapshot cycle | latency per record | 27.6 µs | 20.3 µs | 0.73 |
| Produce a delta cycle | latency per record | 26.5 µs | 22.6 µs | 0.85 |
|  | write state retained heap | 27.9 MiB | 22.5 MiB | 0.81 |
| Blobs produced | snapshot size | 6.48 MiB | 6.47 MiB | 1.00 |
|  | delta size | 598 KiB | 598 KiB | 1.00 |
|  | reverse delta size | 606 KiB | 606 KiB | 1.00 |
| Populate from one thread | latency per record | 22.0 µs | 16.0 µs | 0.72 |
| Populate from four threads | latency per record | 13.9 µs | 10.2 µs | 0.73 |

</div>

The ratios within 0.15 of 1 (primary key index, index memory; produce a delta cycle, latency per record) may not hold at production scale: re-measure them there before relying on them.

??? note "All 48 metrics of the run"

    <div class="hn-perf" markdown>

    | Workload | Metric | Java | Go | Go/Java |
    | --- | --- | ---: | ---: | ---: |
    | Load a snapshot | load latency, steady | 24.6 ms | 6.79 ms | 0.28 |
    |  | load latency, first | 137 ms | 7.04 ms | 0.05 |
    |  | retained heap | 8.54 MiB | 7.07 MiB | 0.83 |
    |  | process peak RSS | 82.5 MiB | 21.4 MiB | 0.26 |
    |  | process CPU time | 1.27 s | 80.4 ms | 0.06 |
    |  | process wall time | 616 ms | 66.7 ms | 0.11 |
    | Apply deltas | apply latency, steady | 18.5 ms | 5.28 ms | 0.29 |
    |  | apply latency, first | 58.2 ms | 7.27 ms | 0.13 |
    |  | retained heap | 11.6 MiB | 6.95 MiB | 0.60 |
    |  | process peak RSS | 105 MiB | 32.6 MiB | 0.31 |
    |  | process CPU time | 2.58 s | 244 ms | 0.09 |
    |  | process wall time | 1.01 s | 142 ms | 0.14 |
    | Read every field | scan latency, steady | 61.6 ns | 23.1 ns | 0.38 |
    |  | scan latency, first | 105 ns | 29.1 ns | 0.28 |
    |  | retained heap | 8.54 MiB | 7.06 MiB | 0.83 |
    |  | process peak RSS | 100 MiB | 20.9 MiB | 0.21 |
    |  | process CPU time | 1.70 s | 228 ms | 0.13 |
    |  | process wall time | 805 ms | 218 ms | 0.27 |
    | Primary key index | build latency, steady | 2.42 ms | 1.38 ms | 0.57 |
    |  | build latency, first | 20.0 ms | 2.21 ms | 0.11 |
    |  | lookup latency, steady | 134 ns | 52.4 ns | 0.39 |
    |  | lookup latency, first | 397 ns | 73.7 ns | 0.19 |
    |  | retained heap | 8.70 MiB | 7.18 MiB | 0.83 |
    |  | index heap | 130 KiB | 120 KiB | 0.93 |
    |  | process peak RSS | 104 MiB | 22.4 MiB | 0.21 |
    |  | process CPU time | 1.12 s | 93.7 ms | 0.08 |
    |  | process wall time | 515 ms | 84.3 ms | 0.16 |
    | Hash index | build latency, steady | 17.0 ms | 2.50 ms | 0.15 |
    |  | build latency, first | 64.5 ms | 2.31 ms | 0.04 |
    |  | lookup latency, steady | 2.45 µs | 898 ns | 0.37 |
    |  | lookup latency, first | 3.88 µs | 781 ns | 0.20 |
    |  | retained heap | 8.71 MiB | 7.15 MiB | 0.82 |
    |  | index heap | 130 KiB | 81.5 KiB | 0.63 |
    |  | process peak RSS | 131 MiB | 21.6 MiB | 0.16 |
    |  | process CPU time | 2.60 s | 236 ms | 0.09 |
    |  | process wall time | 1.16 s | 224 ms | 0.19 |
    | Produce | delta-cycle latency, steady | 26.5 µs | 22.6 µs | 0.85 |
    |  | delta-cycle latency, first | 39.3 µs | 20.5 µs | 0.52 |
    |  | snapshot-cycle latency, steady | 27.6 µs | 20.3 µs | 0.73 |
    |  | snapshot-cycle latency, first | 57.2 µs | 20.3 µs | 0.35 |
    |  | retained heap | 27.9 MiB | 22.5 MiB | 0.81 |
    |  | delta size on disk | 598 KiB | 598 KiB | 1.00 |
    |  | reverse delta size on disk | 606 KiB | 606 KiB | 1.00 |
    |  | snapshot size on disk | 6.48 MiB | 6.47 MiB | 1.00 |
    | Populate concurrently | populate, 1 worker latency, steady | 22.0 µs | 16.0 µs | 0.72 |
    |  | populate, 1 worker latency, first | 39.2 µs | 16.8 µs | 0.43 |
    |  | populate, 4 workers latency, steady | 13.9 µs | 10.2 µs | 0.73 |
    |  | populate, 4 workers latency, first | 25.3 µs | 10.8 µs | 0.43 |

    </div>

<!-- perf:go:end -->

## Rust

The numbers below are the last recorded run of the comparison for Rust,
generated from the file it wrote; nobody types them in. The Rust
implementation is not released yet, and this run is provisional: it will be
recorded again on the release machine before the first release.

<!-- perf:rust:begin -->
<!-- Generated from docs/compatibility/performance/rust.json by go test ./internal/docsite -run TestDocsPerformancePage -update; edit that file's run, not this section. -->

The recorded run ([`rust.json`](https://github.com/shadow-technologies/hollow-native/blob/main/docs/compatibility/performance/rust.json)) was measured on 11 December 2026, at commit `ae561c98ce7f` of this repository, with rustc 1.100.1 (20ddd0171 2026-11-25), OpenJDK 11.0.31 and Java Hollow 7.17.0, on linux/amd64 with 4 CPUs (AMD EPYC) and 7.75 GiB of memory.
Its data set is small: 40,000 top-level records in 4 versions (a 6.89 MiB snapshot, 30.7 MiB of blobs in all). Each workload ran in 3 fresh processes per implementation, with 5 iterations in each; figures are medians, and latencies are steady state unless noted. The ratio is Rust divided by Java; lower is better.

Go ran every workload in the same run, on the same inputs, as an informational baseline (built with go1.23.4); the tables show its figures and Rust divided by Go. None of the 48 metrics compared with Go was above Go's by more than the 10% tolerance.

All 48 metrics the comparison reports were at or below Java's; these are the main ones:

<div class="hn-perf" markdown>

| Workload | Metric | Java | Go | Rust | Rust/Go | Rust/Java |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Load a snapshot | latency | 23.2 ms | 6.76 ms | 5.73 ms | 0.85 | 0.25 |
|  | retained heap | 8.54 MiB | 7.07 MiB | 6.88 MiB | 0.97 | 0.81 |
|  | process peak RSS | 82.2 MiB | 21.2 MiB | 10.8 MiB | 0.51 | 0.13 |
| Apply a delta | latency per delta | 20.3 ms | 6.57 ms | 6.30 ms | 0.96 | 0.31 |
|  | retained heap | 11.6 MiB | 6.95 MiB | 6.76 MiB | 0.97 | 0.58 |
| Read every field of every record | latency per value | 38.8 ns | 23.9 ns | 7.53 ns | 0.32 | 0.19 |
| Primary key index | build | 3.48 ms | 1.42 ms | 887 µs | 0.63 | 0.25 |
|  | lookup | 124 ns | 68.9 ns | 32.7 ns | 0.47 | 0.26 |
|  | index memory | 130 KiB | 120 KiB | 120 KiB | 1.00 | 0.93 |
| Hash index | build | 18.5 ms | 3.01 ms | 1.48 ms | 0.49 | 0.08 |
|  | lookup | 2.53 µs | 1.82 µs | 309 ns | 0.17 | 0.12 |
|  | index memory | 130 KiB | 81.4 KiB | 79.6 KiB | 0.98 | 0.61 |
| Produce a snapshot cycle | latency per record | 28.5 µs | 19.3 µs | 9.55 µs | 0.49 | 0.33 |
| Produce a delta cycle | latency per record | 24.5 µs | 20.4 µs | 11.0 µs | 0.54 | 0.45 |
|  | write state retained heap | 27.9 MiB | 22.5 MiB | 12.9 MiB | 0.57 | 0.46 |
| Blobs produced | snapshot size | 6.48 MiB | 6.47 MiB | 6.47 MiB | 1.00 | 1.00 |
|  | delta size | 598 KiB | 598 KiB | 598 KiB | 1.00 | 1.00 |
|  | reverse delta size | 606 KiB | 606 KiB | 606 KiB | 1.00 | 1.00 |
| Populate from one thread | latency per record | 21.9 µs | 18.1 µs | 10.2 µs | 0.56 | 0.47 |
| Populate from four threads | latency per record | 11.3 µs | 10.1 µs | 7.38 µs | 0.73 | 0.65 |

</div>

The ratios within 0.15 of 1 (primary key index, index memory) may not hold at production scale: re-measure them there before relying on them.

??? note "All 48 metrics of the run"

    <div class="hn-perf" markdown>

    | Workload | Metric | Java | Go | Rust | Rust/Go | Rust/Java |
    | --- | --- | ---: | ---: | ---: | ---: | ---: |
    | Load a snapshot | load latency, steady | 23.2 ms | 6.76 ms | 5.73 ms | 0.85 | 0.25 |
    |  | load latency, first | 132 ms | 13.7 ms | 7.21 ms | 0.53 | 0.05 |
    |  | retained heap | 8.54 MiB | 7.07 MiB | 6.88 MiB | 0.97 | 0.81 |
    |  | process peak RSS | 82.2 MiB | 21.2 MiB | 10.8 MiB | 0.51 | 0.13 |
    |  | process CPU time | 1.08 s | 99.8 ms | 47.2 ms | 0.47 | 0.04 |
    |  | process wall time | 556 ms | 106 ms | 47.9 ms | 0.45 | 0.09 |
    | Apply deltas | apply latency, steady | 20.3 ms | 6.57 ms | 6.30 ms | 0.96 | 0.31 |
    |  | apply latency, first | 54.1 ms | 11.5 ms | 8.74 ms | 0.76 | 0.16 |
    |  | retained heap | 11.6 MiB | 6.95 MiB | 6.76 MiB | 0.97 | 0.58 |
    |  | process peak RSS | 101 MiB | 33.2 MiB | 23.0 MiB | 0.69 | 0.23 |
    |  | process CPU time | 2.45 s | 306 ms | 232 ms | 0.76 | 0.09 |
    |  | process wall time | 1.04 s | 186 ms | 140 ms | 0.75 | 0.13 |
    | Read every field | scan latency, steady | 38.8 ns | 23.9 ns | 7.53 ns | 0.32 | 0.19 |
    |  | scan latency, first | 138 ns | 23.2 ns | 7.82 ns | 0.34 | 0.06 |
    |  | retained heap | 8.54 MiB | 7.06 MiB | 6.88 MiB | 0.97 | 0.81 |
    |  | process peak RSS | 105 MiB | 20.8 MiB | 10.8 MiB | 0.52 | 0.10 |
    |  | process CPU time | 1.78 s | 200 ms | 70.5 ms | 0.35 | 0.04 |
    |  | process wall time | 874 ms | 201 ms | 71.0 ms | 0.35 | 0.08 |
    | Primary key index | build latency, steady | 3.48 ms | 1.42 ms | 887 µs | 0.63 | 0.25 |
    |  | build latency, first | 22.0 ms | 1.90 ms | 957 µs | 0.50 | 0.04 |
    |  | lookup latency, steady | 124 ns | 68.9 ns | 32.7 ns | 0.47 | 0.26 |
    |  | lookup latency, first | 419 ns | 56.6 ns | 41.8 ns | 0.74 | 0.10 |
    |  | retained heap | 8.70 MiB | 7.18 MiB | 7.00 MiB | 0.97 | 0.81 |
    |  | index heap | 130 KiB | 120 KiB | 120 KiB | 1.00 | 0.93 |
    |  | process peak RSS | 105 MiB | 22.4 MiB | 11.5 MiB | 0.51 | 0.11 |
    |  | process CPU time | 1.07 s | 91.5 ms | 64.3 ms | 0.70 | 0.06 |
    |  | process wall time | 544 ms | 84.7 ms | 65.5 ms | 0.77 | 0.12 |
    | Hash index | build latency, steady | 18.5 ms | 3.01 ms | 1.48 ms | 0.49 | 0.08 |
    |  | build latency, first | 59.8 ms | 2.55 ms | 1.59 ms | 0.62 | 0.03 |
    |  | lookup latency, steady | 2.53 µs | 1.82 µs | 309 ns | 0.17 | 0.12 |
    |  | lookup latency, first | 3.79 µs | 1.80 µs | 335 ns | 0.19 | 0.09 |
    |  | retained heap | 8.71 MiB | 7.15 MiB | 6.96 MiB | 0.97 | 0.80 |
    |  | index heap | 130 KiB | 81.4 KiB | 79.6 KiB | 0.98 | 0.61 |
    |  | process peak RSS | 133 MiB | 21.5 MiB | 11.6 MiB | 0.54 | 0.09 |
    |  | process CPU time | 2.46 s | 444 ms | 118 ms | 0.27 | 0.05 |
    |  | process wall time | 1.16 s | 440 ms | 119 ms | 0.27 | 0.10 |
    | Produce | delta-cycle latency, steady | 24.5 µs | 20.4 µs | 11.0 µs | 0.54 | 0.45 |
    |  | delta-cycle latency, first | 33.6 µs | 19.4 µs | 12.5 µs | 0.64 | 0.37 |
    |  | snapshot-cycle latency, steady | 28.5 µs | 19.3 µs | 9.55 µs | 0.49 | 0.33 |
    |  | snapshot-cycle latency, first | 48.4 µs | 19.5 µs | 15.8 µs | 0.81 | 0.33 |
    |  | retained heap | 27.9 MiB | 22.5 MiB | 12.9 MiB | 0.57 | 0.46 |
    |  | delta size on disk | 598 KiB | 598 KiB | 598 KiB | 1.00 | 1.00 |
    |  | reverse delta size on disk | 606 KiB | 606 KiB | 606 KiB | 1.00 | 1.00 |
    |  | snapshot size on disk | 6.48 MiB | 6.47 MiB | 6.47 MiB | 1.00 | 1.00 |
    | Populate concurrently | populate, 1 worker latency, steady | 21.9 µs | 18.1 µs | 10.2 µs | 0.56 | 0.47 |
    |  | populate, 1 worker latency, first | 41.9 µs | 20.0 µs | 14.3 µs | 0.71 | 0.34 |
    |  | populate, 4 workers latency, steady | 11.3 µs | 10.1 µs | 7.38 µs | 0.73 | 0.65 |
    |  | populate, 4 workers latency, first | 25.3 µs | 12.2 µs | 7.22 µs | 0.59 | 0.29 |

    </div>

<!-- perf:rust:end -->

## What these numbers do not tell you

* **Scale.** The recorded data set is small, because of the machine the
  comparison runs on. Production data sets are often hundreds of times
  larger; rerun the comparison at your size before relying on a ratio close
  to 1.
* **Your data model and access pattern.** The workloads read every field,
  look up every key, and produce from one generated data set. A service that
  reads a few fields of a wide model, or has a different mix of types, may
  see different ratios.
* **Warm-up and start-up.** "Steady state" is the JVM after warm-up. Cold
  latencies, process start-up, CPU time and peak RSS favour Go and Rust
  further.
* **Producer input.** The produce-side latencies include turning each input
  record into write records, the same work in both drivers. Because the
  produce workload parses a large JSON input first, it reports retained heap
  as growth over the loaded input and omits whole-process figures.
* **Variance.** Each figure comes from three processes on one machine;
  differences of a few percent can be noise.

## Running it

The comparison is opt-in and needs memory: the data set is generated in the
test process, and each workload runs a JVM and a driver process. About 40,000
records peak around 2 GB. From the `go` directory, on a quiet machine, with
nothing else running:

```bash
go test ./parity -run TestPerformance -parity.perf -parity.perf.records 40000 -parity.perf.java "-Xmx1500m" -v
```

For Rust, build the driver first (`cargo build --release -p hollow-parity`
from `rust/`), and measure it with Go as the baseline:

```bash
go test ./parity -run TestPerformance -parity.perf -parity.impl "rust=$PWD/../rust/target/release/hollow-parity" -parity.impl.toolchain "$(rustc --version)" -parity.perf.baseline go -parity.perf.records 40000 -parity.perf.java "-Xmx1500m" -v
```

The report is written to `parity/build/report/perf-go.md` and `perf-go.json`
(`perf-rust.md` and `perf-rust.json` for Rust),
which are not committed. `-parity.perf.enforce` turns worse-than-Java metrics
into failures unless they are listed in the known-gaps file. Continuous
integration runs the comparison at 20,000 records for information only,
since shared runners are too noisy to gate on.

## Sustained consumer refreshes

To check a long-lived consumer on your workload, copy a representative
snapshot and its forward deltas into a local directory in Hollow's
filesystem layout. Keep that copy unchanged during the run. Use the same
Rust build as above and run from `go/` on a quiet machine. Choose the heap
size for your dataset. This example needs at least eleven deltas.

```bash
go test ./parity -run '^TestRefreshPerformance$' -count=1 -timeout 30m -v \
  -parity.refresh -parity.refresh.blobs=/absolute/path/to/store \
  -parity.refresh.warmup=10 -parity.refresh.steps=0 \
  -parity.impl "rust=$PWD/../rust/target/release/hollow-parity" \
  -parity.impl.toolchain "$(rustc --version)" -parity.perf.baseline go \
  -parity.perf.java=-Xmx1500m -parity.perf.runs=3
```

All three consumers load the earliest snapshot, warm up on ten deltas and
time every remaining forward refresh. The harness checks every transition
and compares the final digest. For a public example, use the
[Netflix book catalog](../rust/testing.md#the-public-fake-data-set).
Also compare application reads, indexes and failure recovery before
deploying. A matching final digest alone cannot verify those paths.

The report at `parity/build/report/refresh-rust.md` lists p50, p95 and
p99 per process. Its JSON companion keeps each sample. With fewer than
100 samples p99 is the slowest refresh. Use a longer chain to estimate
tail latency. Compare allocation counts within a runtime across revisions.
Go measures the whole process, Java measures calling-thread bytes when
available and Rust counts allocations on the calling thread. Reports can
contain private versions, digests and machine details. Keep them local.

## Recording a run

The numbers on this page are refreshed at each release, on the release
machine, by recording a run and regenerating the page. From the `go`
directory, with every change committed (the run records the commit it
measured):

```bash
go test ./parity -run TestPerformance -parity.perf -parity.perf.records=40000 -parity.perf.runs=3 -parity.perf.iterations=5 -parity.perf.java="-Xmx1500m" -parity.perf.record -count=1 -timeout 15m
go test ./internal/docsite -run TestDocsPerformancePage -update
```

`-parity.perf.record` writes the whole run to
`docs/compatibility/performance/go.json`: every workload and metric with
both implementations' values and the ratio, the options, the machine, the
data set, the versions of Go, the JDK and Java Hollow, the commit of this
repository and the date. It refuses a run in which a workload failed or
the two implementations' results differ. The second command regenerates the
section of this page between its `perf:go` markers from that file; `go test
./...` fails while the two disagree. Commit both. For Rust, add
`-parity.perf.record` to the Rust command above: the run is written to
`docs/compatibility/performance/rust.json`, with the Go baseline's figures
in its `baseline` fields, and the page's `perf:rust` section, Go column
included, is regenerated from it by the same second command. Use as many records as the
release machine can hold; the parity suite's README gives the memory each
size needs.
