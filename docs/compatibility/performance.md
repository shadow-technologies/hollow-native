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

The recorded run ([`go.json`](https://github.com/shadow-technologies/hollow-native/blob/main/docs/compatibility/performance/go.json)) was measured on 14 December 2026, at commit `532cb19dd480` of this repository, with go1.23.4, OpenJDK 11.0.31 and Java Hollow 7.17.0, on linux/amd64 with 4 CPUs (AMD EPYC) and 7.75 GiB of memory.
Its data set is small: 40,000 top-level records in 4 versions (a 6.89 MiB snapshot, 30.7 MiB of blobs in all). Each workload ran in 3 fresh processes per implementation, with 5 iterations in each; figures are medians, and latencies are steady state unless noted. The ratio is Go divided by Java; lower is better.

All 48 metrics the comparison reports were at or below Java's; these are the main ones:

<div class="hn-perf" markdown>

| Workload | Metric | Java | Go | Go/Java |
| --- | --- | ---: | ---: | ---: |
| Load a snapshot | latency | 12.7 ms | 2.42 ms | 0.19 |
|  | retained heap | 8.55 MiB | 7.07 MiB | 0.83 |
|  | process peak RSS | 82.2 MiB | 21.3 MiB | 0.26 |
| Apply a delta | latency per delta | 12.3 ms | 2.70 ms | 0.22 |
|  | retained heap | 11.6 MiB | 6.95 MiB | 0.60 |
| Read every field of every record | latency per value | 25.2 ns | 11.3 ns | 0.45 |
| Primary key index | build | 1.91 ms | 758 µs | 0.40 |
|  | lookup | 93.4 ns | 29.0 ns | 0.31 |
|  | index memory | 130 KiB | 120 KiB | 0.93 |
| Hash index | build | 11.3 ms | 1.35 ms | 0.12 |
|  | lookup | 1.59 µs | 964 ns | 0.60 |
|  | index memory | 130 KiB | 81.4 KiB | 0.63 |
| Produce a snapshot cycle | latency per record | 14.5 µs | 10.9 µs | 0.75 |
| Produce a delta cycle | latency per record | 14.2 µs | 12.0 µs | 0.84 |
|  | write state retained heap | 27.9 MiB | 22.5 MiB | 0.81 |
| Blobs produced | snapshot size | 6.48 MiB | 6.47 MiB | 1.00 |
|  | delta size | 598 KiB | 598 KiB | 1.00 |
|  | reverse delta size | 606 KiB | 606 KiB | 1.00 |
| Populate from one thread | latency per record | 12.9 µs | 9.62 µs | 0.75 |
| Populate from four threads | latency per record | 6.87 µs | 6.31 µs | 0.92 |

</div>

The ratios within 0.15 of 1 (primary key index, index memory; populate from four threads, latency per record) may not hold at production scale: re-measure them there before relying on them.

??? note "All 48 metrics of the run"

    <div class="hn-perf" markdown>

    | Workload | Metric | Java | Go | Go/Java |
    | --- | --- | ---: | ---: | ---: |
    | Load a snapshot | load latency, steady | 12.7 ms | 2.42 ms | 0.19 |
    |  | load latency, first | 70.0 ms | 3.93 ms | 0.06 |
    |  | retained heap | 8.55 MiB | 7.07 MiB | 0.83 |
    |  | process peak RSS | 82.2 MiB | 21.3 MiB | 0.26 |
    |  | process CPU time | 643 ms | 40.6 ms | 0.06 |
    |  | process wall time | 299 ms | 38.0 ms | 0.13 |
    | Apply deltas | apply latency, steady | 12.3 ms | 2.70 ms | 0.22 |
    |  | apply latency, first | 32.5 ms | 3.86 ms | 0.12 |
    |  | retained heap | 11.6 MiB | 6.95 MiB | 0.60 |
    |  | process peak RSS | 106 MiB | 33.3 MiB | 0.31 |
    |  | process CPU time | 1.31 s | 148 ms | 0.11 |
    |  | process wall time | 548 ms | 80.3 ms | 0.15 |
    | Read every field | scan latency, steady | 25.2 ns | 11.3 ns | 0.45 |
    |  | scan latency, first | 51.1 ns | 11.8 ns | 0.23 |
    |  | retained heap | 8.54 MiB | 7.07 MiB | 0.83 |
    |  | process peak RSS | 99.4 MiB | 20.6 MiB | 0.21 |
    |  | process CPU time | 1.00 s | 109 ms | 0.11 |
    |  | process wall time | 426 ms | 104 ms | 0.24 |
    | Primary key index | build latency, steady | 1.91 ms | 758 µs | 0.40 |
    |  | build latency, first | 11.0 ms | 807 µs | 0.07 |
    |  | lookup latency, steady | 93.4 ns | 29.0 ns | 0.31 |
    |  | lookup latency, first | 201 ns | 30.2 ns | 0.15 |
    |  | retained heap | 8.70 MiB | 7.19 MiB | 0.83 |
    |  | index heap | 130 KiB | 120 KiB | 0.93 |
    |  | process peak RSS | 99.9 MiB | 21.3 MiB | 0.21 |
    |  | process CPU time | 613 ms | 49.5 ms | 0.08 |
    |  | process wall time | 290 ms | 42.1 ms | 0.15 |
    | Hash index | build latency, steady | 11.3 ms | 1.35 ms | 0.12 |
    |  | build latency, first | 29.2 ms | 1.44 ms | 0.05 |
    |  | lookup latency, steady | 1.59 µs | 964 ns | 0.60 |
    |  | lookup latency, first | 2.16 µs | 966 ns | 0.45 |
    |  | retained heap | 8.71 MiB | 7.15 MiB | 0.82 |
    |  | index heap | 130 KiB | 81.4 KiB | 0.63 |
    |  | process peak RSS | 134 MiB | 21.2 MiB | 0.16 |
    |  | process CPU time | 1.49 s | 236 ms | 0.16 |
    |  | process wall time | 677 ms | 226 ms | 0.33 |
    | Produce | delta-cycle latency, steady | 14.2 µs | 12.0 µs | 0.84 |
    |  | delta-cycle latency, first | 18.3 µs | 11.6 µs | 0.64 |
    |  | snapshot-cycle latency, steady | 14.5 µs | 10.9 µs | 0.75 |
    |  | snapshot-cycle latency, first | 24.8 µs | 10.8 µs | 0.43 |
    |  | retained heap | 27.9 MiB | 22.5 MiB | 0.81 |
    |  | delta size on disk | 598 KiB | 598 KiB | 1.00 |
    |  | reverse delta size on disk | 606 KiB | 606 KiB | 1.00 |
    |  | snapshot size on disk | 6.48 MiB | 6.47 MiB | 1.00 |
    | Populate concurrently | populate, 1 worker latency, steady | 12.9 µs | 9.62 µs | 0.75 |
    |  | populate, 1 worker latency, first | 17.2 µs | 9.90 µs | 0.58 |
    |  | populate, 4 workers latency, steady | 6.87 µs | 6.31 µs | 0.92 |
    |  | populate, 4 workers latency, first | 12.6 µs | 5.88 µs | 0.47 |

    </div>

<!-- perf:go:end -->

## Rust

The numbers below are the last recorded run of the comparison for Rust,
generated from the file it wrote; nobody types them in. The Rust
implementation is not released yet, and this run is provisional: it will be
recorded again on the release machine before the first release.

<!-- perf:rust:begin -->
<!-- Generated from docs/compatibility/performance/rust.json by go test ./internal/docsite -run TestDocsPerformancePage -update; edit that file's run, not this section. -->

The recorded run ([`rust.json`](https://github.com/shadow-technologies/hollow-native/blob/main/docs/compatibility/performance/rust.json)) was measured on 14 December 2026, at commit `532cb19dd480` of this repository, with rustc 1.100.1 (20ddd0171 2026-11-25), OpenJDK 11.0.31 and Java Hollow 7.17.0, on linux/amd64 with 4 CPUs (AMD EPYC) and 7.75 GiB of memory.
Its data set is small: 40,000 top-level records in 4 versions (a 6.89 MiB snapshot, 30.7 MiB of blobs in all). Each workload ran in 3 fresh processes per implementation, with 5 iterations in each; figures are medians, and latencies are steady state unless noted. The ratio is Rust divided by Java; lower is better.

Go ran every workload in the same run, on the same inputs, as an informational baseline (built with go1.23.4); the tables show its figures and Rust divided by Go. Of the 48 metrics compared with Go, 1 was above Go's by more than the 10% tolerance (apply deltas, apply latency, first, 1.17).

All 48 metrics the comparison reports were at or below Java's; these are the main ones:

<div class="hn-perf" markdown>

| Workload | Metric | Java | Go | Rust | Rust/Go | Rust/Java |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Load a snapshot | latency | 14.0 ms | 2.54 ms | 2.25 ms | 0.88 | 0.16 |
|  | retained heap | 8.55 MiB | 7.07 MiB | 6.88 MiB | 0.97 | 0.81 |
|  | process peak RSS | 81.9 MiB | 20.2 MiB | 10.5 MiB | 0.52 | 0.13 |
| Apply a delta | latency per delta | 12.7 ms | 2.86 ms | 3.11 ms | 1.09 | 0.24 |
|  | retained heap | 11.6 MiB | 6.95 MiB | 6.76 MiB | 0.97 | 0.58 |
| Read every field of every record | latency per value | 30.7 ns | 10.8 ns | 4.82 ns | 0.45 | 0.16 |
| Primary key index | build | 1.96 ms | 754 µs | 516 µs | 0.68 | 0.26 |
|  | lookup | 101 ns | 27.8 ns | 19.1 ns | 0.69 | 0.19 |
|  | index memory | 130 KiB | 120 KiB | 120 KiB | 1.00 | 0.93 |
| Hash index | build | 6.97 ms | 1.50 ms | 808 µs | 0.54 | 0.12 |
|  | lookup | 1.41 µs | 915 ns | 184 ns | 0.20 | 0.13 |
|  | index memory | 130 KiB | 81.4 KiB | 79.6 KiB | 0.98 | 0.61 |
| Produce a snapshot cycle | latency per record | 14.5 µs | 10.9 µs | 6.67 µs | 0.61 | 0.46 |
| Produce a delta cycle | latency per record | 13.9 µs | 12.3 µs | 8.36 µs | 0.68 | 0.60 |
|  | write state retained heap | 27.9 MiB | 22.5 MiB | 12.9 MiB | 0.57 | 0.46 |
| Blobs produced | snapshot size | 6.48 MiB | 6.47 MiB | 6.47 MiB | 1.00 | 1.00 |
|  | delta size | 598 KiB | 598 KiB | 598 KiB | 1.00 | 1.00 |
|  | reverse delta size | 606 KiB | 606 KiB | 606 KiB | 1.00 | 1.00 |
| Populate from one thread | latency per record | 12.9 µs | 9.89 µs | 6.05 µs | 0.61 | 0.47 |
| Populate from four threads | latency per record | 6.67 µs | 5.29 µs | 3.33 µs | 0.63 | 0.50 |

</div>

The ratios within 0.15 of 1 (primary key index, index memory) may not hold at production scale: re-measure them there before relying on them.

??? note "All 48 metrics of the run"

    <div class="hn-perf" markdown>

    | Workload | Metric | Java | Go | Rust | Rust/Go | Rust/Java |
    | --- | --- | ---: | ---: | ---: | ---: | ---: |
    | Load a snapshot | load latency, steady | 14.0 ms | 2.54 ms | 2.25 ms | 0.88 | 0.16 |
    |  | load latency, first | 76.4 ms | 3.88 ms | 3.51 ms | 0.91 | 0.05 |
    |  | retained heap | 8.55 MiB | 7.07 MiB | 6.88 MiB | 0.97 | 0.81 |
    |  | process peak RSS | 81.9 MiB | 20.2 MiB | 10.5 MiB | 0.52 | 0.13 |
    |  | process CPU time | 724 ms | 43.1 ms | 23.6 ms | 0.55 | 0.03 |
    |  | process wall time | 325 ms | 41.4 ms | 26.1 ms | 0.63 | 0.08 |
    | Apply deltas | apply latency, steady | 12.7 ms | 2.86 ms | 3.11 ms | 1.09 | 0.24 |
    |  | apply latency, first | 34.2 ms | 4.10 ms | 4.79 ms | 1.17 | 0.14 |
    |  | retained heap | 11.6 MiB | 6.95 MiB | 6.76 MiB | 0.97 | 0.58 |
    |  | process peak RSS | 105 MiB | 34.6 MiB | 22.7 MiB | 0.66 | 0.22 |
    |  | process CPU time | 1.45 s | 157 ms | 124 ms | 0.79 | 0.09 |
    |  | process wall time | 589 ms | 86.6 ms | 75.9 ms | 0.88 | 0.13 |
    | Read every field | scan latency, steady | 30.7 ns | 10.8 ns | 4.82 ns | 0.45 | 0.16 |
    |  | scan latency, first | 63.9 ns | 11.5 ns | 4.86 ns | 0.42 | 0.08 |
    |  | retained heap | 8.54 MiB | 7.07 MiB | 6.88 MiB | 0.97 | 0.81 |
    |  | process peak RSS | 100 MiB | 20.9 MiB | 10.8 MiB | 0.52 | 0.11 |
    |  | process CPU time | 1.04 s | 104 ms | 44.3 ms | 0.43 | 0.04 |
    |  | process wall time | 452 ms | 99.2 ms | 44.5 ms | 0.45 | 0.10 |
    | Primary key index | build latency, steady | 1.96 ms | 754 µs | 516 µs | 0.68 | 0.26 |
    |  | build latency, first | 10.6 ms | 799 µs | 525 µs | 0.66 | 0.05 |
    |  | lookup latency, steady | 101 ns | 27.8 ns | 19.1 ns | 0.69 | 0.19 |
    |  | lookup latency, first | 189 ns | 28.2 ns | 19.3 ns | 0.69 | 0.10 |
    |  | retained heap | 8.70 MiB | 7.19 MiB | 7.00 MiB | 0.97 | 0.81 |
    |  | index heap | 130 KiB | 120 KiB | 120 KiB | 1.00 | 0.93 |
    |  | process peak RSS | 98.8 MiB | 21.3 MiB | 11.5 MiB | 0.54 | 0.12 |
    |  | process CPU time | 578 ms | 44.1 ms | 27.9 ms | 0.63 | 0.05 |
    |  | process wall time | 279 ms | 37.5 ms | 28.0 ms | 0.75 | 0.10 |
    | Hash index | build latency, steady | 6.97 ms | 1.50 ms | 808 µs | 0.54 | 0.12 |
    |  | build latency, first | 26.2 ms | 1.36 ms | 887 µs | 0.65 | 0.03 |
    |  | lookup latency, steady | 1.41 µs | 915 ns | 184 ns | 0.20 | 0.13 |
    |  | lookup latency, first | 1.81 µs | 911 ns | 183 ns | 0.20 | 0.10 |
    |  | retained heap | 8.71 MiB | 7.15 MiB | 6.96 MiB | 0.97 | 0.80 |
    |  | index heap | 130 KiB | 81.4 KiB | 79.6 KiB | 0.98 | 0.61 |
    |  | process peak RSS | 136 MiB | 21.4 MiB | 11.5 MiB | 0.54 | 0.08 |
    |  | process CPU time | 1.30 s | 230 ms | 60.4 ms | 0.26 | 0.05 |
    |  | process wall time | 617 ms | 223 ms | 60.5 ms | 0.27 | 0.10 |
    | Produce | delta-cycle latency, steady | 13.9 µs | 12.3 µs | 8.36 µs | 0.68 | 0.60 |
    |  | delta-cycle latency, first | 16.8 µs | 11.9 µs | 8.68 µs | 0.73 | 0.52 |
    |  | snapshot-cycle latency, steady | 14.5 µs | 10.9 µs | 6.67 µs | 0.61 | 0.46 |
    |  | snapshot-cycle latency, first | 26.1 µs | 11.8 µs | 6.70 µs | 0.57 | 0.26 |
    |  | retained heap | 27.9 MiB | 22.5 MiB | 12.9 MiB | 0.57 | 0.46 |
    |  | delta size on disk | 598 KiB | 598 KiB | 598 KiB | 1.00 | 1.00 |
    |  | reverse delta size on disk | 606 KiB | 606 KiB | 606 KiB | 1.00 | 1.00 |
    |  | snapshot size on disk | 6.48 MiB | 6.47 MiB | 6.47 MiB | 1.00 | 1.00 |
    | Populate concurrently | populate, 1 worker latency, steady | 12.9 µs | 9.89 µs | 6.05 µs | 0.61 | 0.47 |
    |  | populate, 1 worker latency, first | 19.2 µs | 10.7 µs | 6.08 µs | 0.57 | 0.32 |
    |  | populate, 4 workers latency, steady | 6.67 µs | 5.29 µs | 3.33 µs | 0.63 | 0.50 |
    |  | populate, 4 workers latency, first | 11.2 µs | 4.65 µs | 2.49 µs | 0.53 | 0.22 |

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
