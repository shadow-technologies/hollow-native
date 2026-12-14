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

The recorded run ([`go.json`](https://github.com/shadow-technologies/hollow-native/blob/main/docs/compatibility/performance/go.json)) was measured on 14 December 2026, at commit `4594f78e991f` of this repository, with go1.23.4, OpenJDK 11.0.31 and Java Hollow 7.17.0, on linux/amd64 with 4 CPUs (AMD EPYC) and 7.75 GiB of memory.
Its data set is small: 40,000 top-level records in 4 versions (a 6.89 MiB snapshot, 30.7 MiB of blobs in all). Each workload ran in 3 fresh processes per implementation, with 5 iterations in each; figures are medians, and latencies are steady state unless noted. The ratio is Go divided by Java; lower is better.

All 48 metrics the comparison reports were at or below Java's; these are the main ones:

<div class="hn-perf" markdown>

| Workload | Metric | Java | Go | Go/Java |
| --- | --- | ---: | ---: | ---: |
| Load a snapshot | latency | 26.1 ms | 7.08 ms | 0.27 |
|  | retained heap | 8.55 MiB | 7.07 MiB | 0.83 |
|  | process peak RSS | 79.0 MiB | 20.4 MiB | 0.26 |
| Apply a delta | latency per delta | 22.2 ms | 5.99 ms | 0.27 |
|  | retained heap | 11.6 MiB | 6.94 MiB | 0.60 |
| Read every field of every record | latency per value | 71.0 ns | 24.0 ns | 0.34 |
| Primary key index | build | 3.51 ms | 1.47 ms | 0.42 |
|  | lookup | 182 ns | 49.4 ns | 0.27 |
|  | index memory | 130 KiB | 120 KiB | 0.93 |
| Hash index | build | 17.4 ms | 2.40 ms | 0.14 |
|  | lookup | 2.35 µs | 1.89 µs | 0.80 |
|  | index memory | 130 KiB | 81.4 KiB | 0.63 |
| Produce a snapshot cycle | latency per record | 20.9 µs | 17.7 µs | 0.84 |
| Produce a delta cycle | latency per record | 20.2 µs | 17.9 µs | 0.89 |
|  | write state retained heap | 27.9 MiB | 22.5 MiB | 0.81 |
| Blobs produced | snapshot size | 6.48 MiB | 6.47 MiB | 1.00 |
|  | delta size | 598 KiB | 598 KiB | 1.00 |
|  | reverse delta size | 606 KiB | 606 KiB | 1.00 |
| Populate from one thread | latency per record | 18.6 µs | 14.7 µs | 0.79 |
| Populate from four threads | latency per record | 10.3 µs | 7.07 µs | 0.68 |

</div>

The ratios within 0.15 of 1 (primary key index, index memory; produce a delta cycle, latency per record) may not hold at production scale: re-measure them there before relying on them.

??? note "All 48 metrics of the run"

    <div class="hn-perf" markdown>

    | Workload | Metric | Java | Go | Go/Java |
    | --- | --- | ---: | ---: | ---: |
    | Load a snapshot | load latency, steady | 26.1 ms | 7.08 ms | 0.27 |
    |  | load latency, first | 185 ms | 9.72 ms | 0.05 |
    |  | retained heap | 8.55 MiB | 7.07 MiB | 0.83 |
    |  | process peak RSS | 79.0 MiB | 20.4 MiB | 0.26 |
    |  | process CPU time | 1.43 s | 97.3 ms | 0.07 |
    |  | process wall time | 699 ms | 88.7 ms | 0.13 |
    | Apply deltas | apply latency, steady | 22.2 ms | 5.99 ms | 0.27 |
    |  | apply latency, first | 64.2 ms | 8.50 ms | 0.13 |
    |  | retained heap | 11.6 MiB | 6.94 MiB | 0.60 |
    |  | process peak RSS | 102 MiB | 34.3 MiB | 0.34 |
    |  | process CPU time | 2.65 s | 279 ms | 0.11 |
    |  | process wall time | 1.12 s | 158 ms | 0.14 |
    | Read every field | scan latency, steady | 71.0 ns | 24.0 ns | 0.34 |
    |  | scan latency, first | 153 ns | 22.9 ns | 0.15 |
    |  | retained heap | 8.54 MiB | 7.07 MiB | 0.83 |
    |  | process peak RSS | 99.6 MiB | 20.5 MiB | 0.21 |
    |  | process CPU time | 2.34 s | 217 ms | 0.09 |
    |  | process wall time | 1.10 s | 205 ms | 0.19 |
    | Primary key index | build latency, steady | 3.51 ms | 1.47 ms | 0.42 |
    |  | build latency, first | 28.2 ms | 1.40 ms | 0.05 |
    |  | lookup latency, steady | 182 ns | 49.4 ns | 0.27 |
    |  | lookup latency, first | 467 ns | 60.7 ns | 0.13 |
    |  | retained heap | 8.70 MiB | 7.19 MiB | 0.83 |
    |  | index heap | 130 KiB | 120 KiB | 0.93 |
    |  | process peak RSS | 104 MiB | 22.1 MiB | 0.21 |
    |  | process CPU time | 1.21 s | 90.8 ms | 0.08 |
    |  | process wall time | 587 ms | 77.3 ms | 0.13 |
    | Hash index | build latency, steady | 17.4 ms | 2.40 ms | 0.14 |
    |  | build latency, first | 59.5 ms | 2.55 ms | 0.04 |
    |  | lookup latency, steady | 2.35 µs | 1.89 µs | 0.80 |
    |  | lookup latency, first | 4.44 µs | 2.21 µs | 0.50 |
    |  | retained heap | 8.71 MiB | 7.15 MiB | 0.82 |
    |  | index heap | 130 KiB | 81.4 KiB | 0.63 |
    |  | process peak RSS | 125 MiB | 21.2 MiB | 0.17 |
    |  | process CPU time | 2.61 s | 459 ms | 0.18 |
    |  | process wall time | 1.24 s | 446 ms | 0.36 |
    | Produce | delta-cycle latency, steady | 20.2 µs | 17.9 µs | 0.89 |
    |  | delta-cycle latency, first | 25.8 µs | 17.7 µs | 0.69 |
    |  | snapshot-cycle latency, steady | 20.9 µs | 17.7 µs | 0.84 |
    |  | snapshot-cycle latency, first | 38.7 µs | 17.7 µs | 0.46 |
    |  | retained heap | 27.9 MiB | 22.5 MiB | 0.81 |
    |  | delta size on disk | 598 KiB | 598 KiB | 1.00 |
    |  | reverse delta size on disk | 606 KiB | 606 KiB | 1.00 |
    |  | snapshot size on disk | 6.48 MiB | 6.47 MiB | 1.00 |
    | Populate concurrently | populate, 1 worker latency, steady | 18.6 µs | 14.7 µs | 0.79 |
    |  | populate, 1 worker latency, first | 26.7 µs | 15.7 µs | 0.59 |
    |  | populate, 4 workers latency, steady | 10.3 µs | 7.07 µs | 0.68 |
    |  | populate, 4 workers latency, first | 16.1 µs | 7.20 µs | 0.45 |

    </div>

<!-- perf:go:end -->

## Rust

The numbers below are the last recorded run of the comparison for Rust,
generated from the file it wrote; nobody types them in. The Rust
implementation is not released yet, and this run is provisional: it will be
recorded again on the release machine before the first release.

<!-- perf:rust:begin -->
<!-- Generated from docs/compatibility/performance/rust.json by go test ./internal/docsite -run TestDocsPerformancePage -update; edit that file's run, not this section. -->

The recorded run ([`rust.json`](https://github.com/shadow-technologies/hollow-native/blob/main/docs/compatibility/performance/rust.json)) was measured on 14 December 2026, at commit `4594f78e991f` of this repository, with rustc 1.100.1 (20ddd0171 2026-11-25), OpenJDK 11.0.31 and Java Hollow 7.17.0, on linux/amd64 with 4 CPUs (AMD EPYC) and 7.75 GiB of memory.
Its data set is small: 40,000 top-level records in 4 versions (a 6.89 MiB snapshot, 30.7 MiB of blobs in all). Each workload ran in 3 fresh processes per implementation, with 5 iterations in each; figures are medians, and latencies are steady state unless noted. The ratio is Rust divided by Java; lower is better.

Go ran every workload in the same run, on the same inputs, as an informational baseline (built with go1.23.4); the tables show its figures and Rust divided by Go. Of the 48 metrics compared with Go, 1 was above Go's by more than the 10% tolerance (apply deltas, apply latency, first, 1.24).

All 48 metrics the comparison reports were at or below Java's; these are the main ones:

<div class="hn-perf" markdown>

| Workload | Metric | Java | Go | Rust | Rust/Go | Rust/Java |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Load a snapshot | latency | 25.3 ms | 6.76 ms | 5.94 ms | 0.88 | 0.24 |
|  | retained heap | 8.54 MiB | 7.07 MiB | 6.88 MiB | 0.97 | 0.81 |
|  | process peak RSS | 81.7 MiB | 21.6 MiB | 10.5 MiB | 0.49 | 0.13 |
| Apply a delta | latency per delta | 19.8 ms | 5.95 ms | 5.33 ms | 0.90 | 0.27 |
|  | retained heap | 11.6 MiB | 6.95 MiB | 6.76 MiB | 0.97 | 0.58 |
| Read every field of every record | latency per value | 66.0 ns | 21.7 ns | 7.84 ns | 0.36 | 0.12 |
| Primary key index | build | 4.32 ms | 1.31 ms | 883 µs | 0.68 | 0.20 |
|  | lookup | 144 ns | 49.3 ns | 31.9 ns | 0.65 | 0.22 |
|  | index memory | 130 KiB | 120 KiB | 120 KiB | 1.00 | 0.93 |
| Hash index | build | 9.47 ms | 2.39 ms | 1.78 ms | 0.74 | 0.19 |
|  | lookup | 2.95 µs | 1.85 µs | 300 ns | 0.16 | 0.10 |
|  | index memory | 130 KiB | 81.5 KiB | 79.6 KiB | 0.98 | 0.61 |
| Produce a snapshot cycle | latency per record | 22.3 µs | 19.2 µs | 9.63 µs | 0.50 | 0.43 |
| Produce a delta cycle | latency per record | 23.3 µs | 20.4 µs | 11.9 µs | 0.58 | 0.51 |
|  | write state retained heap | 27.9 MiB | 22.5 MiB | 12.9 MiB | 0.57 | 0.46 |
| Blobs produced | snapshot size | 6.48 MiB | 6.47 MiB | 6.47 MiB | 1.00 | 1.00 |
|  | delta size | 598 KiB | 598 KiB | 598 KiB | 1.00 | 1.00 |
|  | reverse delta size | 606 KiB | 606 KiB | 606 KiB | 1.00 | 1.00 |
| Populate from one thread | latency per record | 30.3 µs | 19.7 µs | 11.7 µs | 0.59 | 0.39 |
| Populate from four threads | latency per record | 14.1 µs | 9.34 µs | 6.17 µs | 0.66 | 0.44 |

</div>

The ratios within 0.15 of 1 (primary key index, index memory) may not hold at production scale: re-measure them there before relying on them.

??? note "All 48 metrics of the run"

    <div class="hn-perf" markdown>

    | Workload | Metric | Java | Go | Rust | Rust/Go | Rust/Java |
    | --- | --- | ---: | ---: | ---: | ---: | ---: |
    | Load a snapshot | load latency, steady | 25.3 ms | 6.76 ms | 5.94 ms | 0.88 | 0.24 |
    |  | load latency, first | 179 ms | 12.1 ms | 6.23 ms | 0.52 | 0.03 |
    |  | retained heap | 8.54 MiB | 7.07 MiB | 6.88 MiB | 0.97 | 0.81 |
    |  | process peak RSS | 81.7 MiB | 21.6 MiB | 10.5 MiB | 0.49 | 0.13 |
    |  | process CPU time | 1.19 s | 90.2 ms | 45.3 ms | 0.50 | 0.04 |
    |  | process wall time | 693 ms | 86.7 ms | 47.2 ms | 0.54 | 0.07 |
    | Apply deltas | apply latency, steady | 19.8 ms | 5.95 ms | 5.33 ms | 0.90 | 0.27 |
    |  | apply latency, first | 59.9 ms | 8.18 ms | 10.1 ms | 1.24 | 0.17 |
    |  | retained heap | 11.6 MiB | 6.95 MiB | 6.76 MiB | 0.97 | 0.58 |
    |  | process peak RSS | 99.3 MiB | 31.5 MiB | 23.3 MiB | 0.74 | 0.24 |
    |  | process CPU time | 2.52 s | 287 ms | 230 ms | 0.80 | 0.09 |
    |  | process wall time | 1.06 s | 165 ms | 137 ms | 0.83 | 0.13 |
    | Read every field | scan latency, steady | 66.0 ns | 21.7 ns | 7.84 ns | 0.36 | 0.12 |
    |  | scan latency, first | 112 ns | 19.4 ns | 7.98 ns | 0.41 | 0.07 |
    |  | retained heap | 8.54 MiB | 7.07 MiB | 6.88 MiB | 0.97 | 0.81 |
    |  | process peak RSS | 102 MiB | 20.8 MiB | 10.7 MiB | 0.52 | 0.10 |
    |  | process CPU time | 2.17 s | 189 ms | 71.8 ms | 0.38 | 0.03 |
    |  | process wall time | 941 ms | 181 ms | 72.2 ms | 0.40 | 0.08 |
    | Primary key index | build latency, steady | 4.32 ms | 1.31 ms | 883 µs | 0.68 | 0.20 |
    |  | build latency, first | 22.0 ms | 1.44 ms | 884 µs | 0.61 | 0.04 |
    |  | lookup latency, steady | 144 ns | 49.3 ns | 31.9 ns | 0.65 | 0.22 |
    |  | lookup latency, first | 410 ns | 47.3 ns | 31.7 ns | 0.67 | 0.08 |
    |  | retained heap | 8.70 MiB | 7.19 MiB | 7.00 MiB | 0.97 | 0.81 |
    |  | index heap | 130 KiB | 120 KiB | 120 KiB | 1.00 | 0.93 |
    |  | process peak RSS | 107 MiB | 21.4 MiB | 11.4 MiB | 0.53 | 0.11 |
    |  | process CPU time | 1.26 s | 101 ms | 57.9 ms | 0.57 | 0.05 |
    |  | process wall time | 549 ms | 87.7 ms | 58.2 ms | 0.66 | 0.11 |
    | Hash index | build latency, steady | 9.47 ms | 2.39 ms | 1.78 ms | 0.74 | 0.19 |
    |  | build latency, first | 55.6 ms | 2.43 ms | 1.95 ms | 0.80 | 0.04 |
    |  | lookup latency, steady | 2.95 µs | 1.85 µs | 300 ns | 0.16 | 0.10 |
    |  | lookup latency, first | 3.66 µs | 1.75 µs | 394 ns | 0.22 | 0.11 |
    |  | retained heap | 8.71 MiB | 7.15 MiB | 6.96 MiB | 0.97 | 0.80 |
    |  | index heap | 130 KiB | 81.5 KiB | 79.6 KiB | 0.98 | 0.61 |
    |  | process peak RSS | 134 MiB | 22.5 MiB | 11.6 MiB | 0.52 | 0.09 |
    |  | process CPU time | 2.51 s | 446 ms | 119 ms | 0.27 | 0.05 |
    |  | process wall time | 1.13 s | 432 ms | 119 ms | 0.27 | 0.11 |
    | Produce | delta-cycle latency, steady | 23.3 µs | 20.4 µs | 11.9 µs | 0.58 | 0.51 |
    |  | delta-cycle latency, first | 30.3 µs | 18.4 µs | 11.8 µs | 0.64 | 0.39 |
    |  | snapshot-cycle latency, steady | 22.3 µs | 19.2 µs | 9.63 µs | 0.50 | 0.43 |
    |  | snapshot-cycle latency, first | 42.0 µs | 18.5 µs | 11.2 µs | 0.60 | 0.27 |
    |  | retained heap | 27.9 MiB | 22.5 MiB | 12.9 MiB | 0.57 | 0.46 |
    |  | delta size on disk | 598 KiB | 598 KiB | 598 KiB | 1.00 | 1.00 |
    |  | reverse delta size on disk | 606 KiB | 606 KiB | 606 KiB | 1.00 | 1.00 |
    |  | snapshot size on disk | 6.48 MiB | 6.47 MiB | 6.47 MiB | 1.00 | 1.00 |
    | Populate concurrently | populate, 1 worker latency, steady | 30.3 µs | 19.7 µs | 11.7 µs | 0.59 | 0.39 |
    |  | populate, 1 worker latency, first | 47.9 µs | 20.9 µs | 10.4 µs | 0.50 | 0.22 |
    |  | populate, 4 workers latency, steady | 14.1 µs | 9.34 µs | 6.17 µs | 0.66 | 0.44 |
    |  | populate, 4 workers latency, first | 24.0 µs | 9.33 µs | 5.91 µs | 0.63 | 0.25 |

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
