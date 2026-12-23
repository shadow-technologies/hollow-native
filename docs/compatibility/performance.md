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

The recorded run ([`go.json`](https://github.com/shadow-technologies/hollow-native/blob/main/docs/compatibility/performance/go.json)) was measured on 23 December 2026, at commit `0c86b9c036cd` of this repository, with go1.23.4, OpenJDK 11.0.31 and Java Hollow 7.17.1-2-gb1410e64a, on linux/amd64 with 8 CPUs (AMD EPYC 9355P 32-Core Processor) and 15.6 GiB of memory.
Its data set is small: 40,000 top-level records in 4 versions (a 6.89 MiB snapshot, 30.7 MiB of blobs in all). Each workload ran in 3 fresh processes per implementation, with 5 iterations in each; figures are medians, and latencies are steady state unless noted. The ratio is Go divided by Java; lower is better.

All 48 metrics the comparison reports were at or below Java's; these are the main ones:

<div class="hn-perf" markdown>

| Workload | Metric | Java | Go | Go/Java |
| --- | --- | ---: | ---: | ---: |
| Load a snapshot | latency | 16.7 ms | 3.64 ms | 0.22 |
|  | retained heap | 8.54 MiB | 7.12 MiB | 0.83 |
|  | process peak RSS | 81.8 MiB | 21.4 MiB | 0.26 |
| Apply a delta | latency per delta | 13.7 ms | 4.11 ms | 0.30 |
|  | retained heap | 11.6 MiB | 7.01 MiB | 0.61 |
| Read every field of every record | latency per value | 34.4 ns | 15.8 ns | 0.46 |
| Primary key index | build | 2.21 ms | 928 µs | 0.42 |
|  | lookup | 76.2 ns | 42.3 ns | 0.55 |
|  | index memory | 130 KiB | 120 KiB | 0.93 |
| Hash index | build | 17.4 ms | 1.91 ms | 0.11 |
|  | lookup | 2.10 µs | 1.60 µs | 0.76 |
|  | index memory | 130 KiB | 86.4 KiB | 0.66 |
| Produce a snapshot cycle | latency per record | 20.6 µs | 16.3 µs | 0.79 |
| Produce a delta cycle | latency per record | 19.3 µs | 17.1 µs | 0.88 |
|  | write state retained heap | 27.9 MiB | 22.5 MiB | 0.81 |
| Blobs produced | snapshot size | 6.48 MiB | 6.47 MiB | 1.00 |
|  | delta size | 598 KiB | 598 KiB | 1.00 |
|  | reverse delta size | 606 KiB | 606 KiB | 1.00 |
| Populate from one thread | latency per record | 17.7 µs | 12.8 µs | 0.73 |
| Populate from four threads | latency per record | 9.12 µs | 6.76 µs | 0.74 |

</div>

The ratios within 0.15 of 1 (primary key index, index memory; produce a delta cycle, latency per record) may not hold at production scale: re-measure them there before relying on them.

??? note "All 48 metrics of the run"

    <div class="hn-perf" markdown>

    | Workload | Metric | Java | Go | Go/Java |
    | --- | --- | ---: | ---: | ---: |
    | Load a snapshot | load latency, steady | 16.7 ms | 3.64 ms | 0.22 |
    |  | load latency, first | 93.6 ms | 5.11 ms | 0.05 |
    |  | retained heap | 8.54 MiB | 7.12 MiB | 0.83 |
    |  | process peak RSS | 81.8 MiB | 21.4 MiB | 0.26 |
    |  | process CPU time | 878 ms | 50.0 ms | 0.06 |
    |  | process wall time | 387 ms | 42.6 ms | 0.11 |
    | Apply deltas | apply latency, steady | 13.7 ms | 4.11 ms | 0.30 |
    |  | apply latency, first | 38.6 ms | 6.13 ms | 0.16 |
    |  | retained heap | 11.6 MiB | 7.01 MiB | 0.61 |
    |  | process peak RSS | 113 MiB | 37.1 MiB | 0.33 |
    |  | process CPU time | 1.71 s | 216 ms | 0.13 |
    |  | process wall time | 646 ms | 119 ms | 0.18 |
    | Read every field | scan latency, steady | 34.4 ns | 15.8 ns | 0.46 |
    |  | scan latency, first | 62.8 ns | 16.9 ns | 0.27 |
    |  | retained heap | 8.54 MiB | 7.11 MiB | 0.83 |
    |  | process peak RSS | 125 MiB | 21.1 MiB | 0.17 |
    |  | process CPU time | 1.39 s | 143 ms | 0.10 |
    |  | process wall time | 600 ms | 135 ms | 0.22 |
    | Primary key index | build latency, steady | 2.21 ms | 928 µs | 0.42 |
    |  | build latency, first | 15.1 ms | 985 µs | 0.07 |
    |  | lookup latency, steady | 76.2 ns | 42.3 ns | 0.55 |
    |  | lookup latency, first | 194 ns | 46.0 ns | 0.24 |
    |  | retained heap | 8.69 MiB | 7.24 MiB | 0.83 |
    |  | index heap | 130 KiB | 120 KiB | 0.93 |
    |  | process peak RSS | 102 MiB | 22.6 MiB | 0.22 |
    |  | process CPU time | 770 ms | 64.1 ms | 0.08 |
    |  | process wall time | 356 ms | 54.4 ms | 0.15 |
    | Hash index | build latency, steady | 17.4 ms | 1.91 ms | 0.11 |
    |  | build latency, first | 47.7 ms | 2.10 ms | 0.04 |
    |  | lookup latency, steady | 2.10 µs | 1.60 µs | 0.76 |
    |  | lookup latency, first | 2.55 µs | 1.29 µs | 0.51 |
    |  | retained heap | 8.71 MiB | 7.20 MiB | 0.83 |
    |  | index heap | 130 KiB | 86.4 KiB | 0.66 |
    |  | process peak RSS | 128 MiB | 22.9 MiB | 0.18 |
    |  | process CPU time | 1.87 s | 343 ms | 0.18 |
    |  | process wall time | 925 ms | 332 ms | 0.36 |
    | Produce | delta-cycle latency, steady | 19.3 µs | 17.1 µs | 0.88 |
    |  | delta-cycle latency, first | 28.5 µs | 18.4 µs | 0.65 |
    |  | snapshot-cycle latency, steady | 20.6 µs | 16.3 µs | 0.79 |
    |  | snapshot-cycle latency, first | 37.9 µs | 17.4 µs | 0.46 |
    |  | retained heap | 27.9 MiB | 22.5 MiB | 0.81 |
    |  | delta size on disk | 598 KiB | 598 KiB | 1.00 |
    |  | reverse delta size on disk | 606 KiB | 606 KiB | 1.00 |
    |  | snapshot size on disk | 6.48 MiB | 6.47 MiB | 1.00 |
    | Populate concurrently | populate, 1 worker latency, steady | 17.7 µs | 12.8 µs | 0.73 |
    |  | populate, 1 worker latency, first | 22.0 µs | 13.0 µs | 0.59 |
    |  | populate, 4 workers latency, steady | 9.12 µs | 6.76 µs | 0.74 |
    |  | populate, 4 workers latency, first | 14.4 µs | 6.33 µs | 0.44 |

    </div>

<!-- perf:go:end -->

## Rust

The tables below come from the last recorded Rust run. It compares Rust
with Java and Go on the same inputs.

<!-- perf:rust:begin -->
<!-- Generated from docs/compatibility/performance/rust.json by go test ./internal/docsite -run TestDocsPerformancePage -update; edit that file's run, not this section. -->

The recorded run ([`rust.json`](https://github.com/shadow-technologies/hollow-native/blob/main/docs/compatibility/performance/rust.json)) was measured on 23 December 2026, at commit `0c86b9c036cd` of this repository, with rustc 1.100.1 (20ddd0171 2026-11-25), OpenJDK 11.0.31 and Java Hollow 7.17.1-2-gb1410e64a, on linux/amd64 with 8 CPUs (AMD EPYC 9355P 32-Core Processor) and 15.6 GiB of memory.
Its data set is small: 40,000 top-level records in 4 versions (a 6.89 MiB snapshot, 30.7 MiB of blobs in all). Each workload ran in 3 fresh processes per implementation, with 5 iterations in each; figures are medians, and latencies are steady state unless noted. The ratio is Rust divided by Java; lower is better.

Go ran every workload in the same run, on the same inputs, as an informational baseline (built with go1.23.4); the tables show its figures and Rust divided by Go. None of the 48 metrics compared with Go was above Go's by more than the 10% tolerance.

All 48 metrics the comparison reports were at or below Java's; these are the main ones:

<div class="hn-perf" markdown>

| Workload | Metric | Java | Go | Rust | Rust/Go | Rust/Java |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Load a snapshot | latency | 17.9 ms | 3.67 ms | 3.17 ms | 0.86 | 0.18 |
|  | retained heap | 8.54 MiB | 7.12 MiB | 6.88 MiB | 0.97 | 0.81 |
|  | process peak RSS | 81.7 MiB | 20.7 MiB | 10.8 MiB | 0.52 | 0.13 |
| Apply a delta | latency per delta | 13.8 ms | 3.26 ms | 3.35 ms | 1.03 | 0.24 |
|  | retained heap | 11.6 MiB | 7.02 MiB | 6.76 MiB | 0.96 | 0.58 |
| Read every field of every record | latency per value | 28.3 ns | 16.8 ns | 6.62 ns | 0.39 | 0.23 |
| Primary key index | build | 2.15 ms | 845 µs | 745 µs | 0.88 | 0.35 |
|  | lookup | 83.5 ns | 36.5 ns | 28.7 ns | 0.79 | 0.34 |
|  | index memory | 130 KiB | 120 KiB | 120 KiB | 1.00 | 0.93 |
| Hash index | build | 14.6 ms | 1.58 ms | 1.12 ms | 0.71 | 0.08 |
|  | lookup | 1.71 µs | 1.17 µs | 166 ns | 0.14 | 0.10 |
|  | index memory | 130 KiB | 81.4 KiB | 79.6 KiB | 0.98 | 0.61 |
| Produce a snapshot cycle | latency per record | 19.8 µs | 14.5 µs | 9.55 µs | 0.66 | 0.48 |
| Produce a delta cycle | latency per record | 18.9 µs | 16.7 µs | 11.5 µs | 0.69 | 0.61 |
|  | write state retained heap | 27.9 MiB | 22.5 MiB | 12.9 MiB | 0.57 | 0.46 |
| Blobs produced | snapshot size | 6.48 MiB | 6.47 MiB | 6.47 MiB | 1.00 | 1.00 |
|  | delta size | 598 KiB | 598 KiB | 598 KiB | 1.00 | 1.00 |
|  | reverse delta size | 606 KiB | 606 KiB | 606 KiB | 1.00 | 1.00 |
| Populate from one thread | latency per record | 18.9 µs | 15.3 µs | 9.05 µs | 0.59 | 0.48 |
| Populate from four threads | latency per record | 8.51 µs | 7.20 µs | 5.31 µs | 0.74 | 0.62 |

</div>

The ratios within 0.15 of 1 (primary key index, index memory) may not hold at production scale: re-measure them there before relying on them.

??? note "All 48 metrics of the run"

    <div class="hn-perf" markdown>

    | Workload | Metric | Java | Go | Rust | Rust/Go | Rust/Java |
    | --- | --- | ---: | ---: | ---: | ---: | ---: |
    | Load a snapshot | load latency, steady | 17.9 ms | 3.67 ms | 3.17 ms | 0.86 | 0.18 |
    |  | load latency, first | 97.2 ms | 5.25 ms | 3.63 ms | 0.69 | 0.04 |
    |  | retained heap | 8.54 MiB | 7.12 MiB | 6.88 MiB | 0.97 | 0.81 |
    |  | process peak RSS | 81.7 MiB | 20.7 MiB | 10.8 MiB | 0.52 | 0.13 |
    |  | process CPU time | 944 ms | 59.8 ms | 30.9 ms | 0.52 | 0.03 |
    |  | process wall time | 402 ms | 52.8 ms | 31.2 ms | 0.59 | 0.08 |
    | Apply deltas | apply latency, steady | 13.8 ms | 3.26 ms | 3.35 ms | 1.03 | 0.24 |
    |  | apply latency, first | 39.0 ms | 4.99 ms | 4.67 ms | 0.94 | 0.12 |
    |  | retained heap | 11.6 MiB | 7.02 MiB | 6.76 MiB | 0.96 | 0.58 |
    |  | process peak RSS | 113 MiB | 37.5 MiB | 22.9 MiB | 0.61 | 0.20 |
    |  | process CPU time | 1.96 s | 217 ms | 131 ms | 0.60 | 0.07 |
    |  | process wall time | 739 ms | 106 ms | 78.1 ms | 0.74 | 0.11 |
    | Read every field | scan latency, steady | 28.3 ns | 16.8 ns | 6.62 ns | 0.39 | 0.23 |
    |  | scan latency, first | 87.0 ns | 16.8 ns | 6.93 ns | 0.41 | 0.08 |
    |  | retained heap | 8.54 MiB | 7.11 MiB | 6.88 MiB | 0.97 | 0.81 |
    |  | process peak RSS | 125 MiB | 21.0 MiB | 10.8 MiB | 0.51 | 0.09 |
    |  | process CPU time | 1.34 s | 149 ms | 61.2 ms | 0.41 | 0.05 |
    |  | process wall time | 572 ms | 142 ms | 61.4 ms | 0.43 | 0.11 |
    | Primary key index | build latency, steady | 2.15 ms | 845 µs | 745 µs | 0.88 | 0.35 |
    |  | build latency, first | 16.5 ms | 1.02 ms | 748 µs | 0.74 | 0.05 |
    |  | lookup latency, steady | 83.5 ns | 36.5 ns | 28.7 ns | 0.79 | 0.34 |
    |  | lookup latency, first | 189 ns | 44.6 ns | 30.0 ns | 0.67 | 0.16 |
    |  | retained heap | 8.69 MiB | 7.24 MiB | 7.00 MiB | 0.97 | 0.81 |
    |  | index heap | 130 KiB | 120 KiB | 120 KiB | 1.00 | 0.93 |
    |  | process peak RSS | 101 MiB | 22.4 MiB | 11.5 MiB | 0.51 | 0.11 |
    |  | process CPU time | 775 ms | 58.5 ms | 37.2 ms | 0.64 | 0.05 |
    |  | process wall time | 365 ms | 49.7 ms | 37.4 ms | 0.75 | 0.10 |
    | Hash index | build latency, steady | 14.6 ms | 1.58 ms | 1.12 ms | 0.71 | 0.08 |
    |  | build latency, first | 40.3 ms | 1.66 ms | 1.26 ms | 0.76 | 0.03 |
    |  | lookup latency, steady | 1.71 µs | 1.17 µs | 166 ns | 0.14 | 0.10 |
    |  | lookup latency, first | 2.68 µs | 1.24 µs | 181 ns | 0.15 | 0.07 |
    |  | retained heap | 8.71 MiB | 7.20 MiB | 6.96 MiB | 0.97 | 0.80 |
    |  | index heap | 130 KiB | 81.4 KiB | 79.6 KiB | 0.98 | 0.61 |
    |  | process peak RSS | 131 MiB | 22.0 MiB | 11.5 MiB | 0.52 | 0.09 |
    |  | process CPU time | 1.71 s | 295 ms | 57.9 ms | 0.20 | 0.03 |
    |  | process wall time | 766 ms | 282 ms | 60.3 ms | 0.21 | 0.08 |
    | Produce | delta-cycle latency, steady | 18.9 µs | 16.7 µs | 11.5 µs | 0.69 | 0.61 |
    |  | delta-cycle latency, first | 25.6 µs | 17.2 µs | 11.3 µs | 0.65 | 0.44 |
    |  | snapshot-cycle latency, steady | 19.8 µs | 14.5 µs | 9.55 µs | 0.66 | 0.48 |
    |  | snapshot-cycle latency, first | 30.5 µs | 15.8 µs | 8.58 µs | 0.54 | 0.28 |
    |  | retained heap | 27.9 MiB | 22.5 MiB | 12.9 MiB | 0.57 | 0.46 |
    |  | delta size on disk | 598 KiB | 598 KiB | 598 KiB | 1.00 | 1.00 |
    |  | reverse delta size on disk | 606 KiB | 606 KiB | 606 KiB | 1.00 | 1.00 |
    |  | snapshot size on disk | 6.48 MiB | 6.47 MiB | 6.47 MiB | 1.00 | 1.00 |
    | Populate concurrently | populate, 1 worker latency, steady | 18.9 µs | 15.3 µs | 9.05 µs | 0.59 | 0.48 |
    |  | populate, 1 worker latency, first | 22.0 µs | 15.2 µs | 9.14 µs | 0.60 | 0.41 |
    |  | populate, 4 workers latency, steady | 8.51 µs | 7.20 µs | 5.31 µs | 0.74 | 0.62 |
    |  | populate, 4 workers latency, first | 16.4 µs | 11.0 µs | 4.61 µs | 0.42 | 0.28 |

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
* **Variance.** Parallel writes varied between runs on the same machine.
  During Go v0.1.2 verification, four workers took 11.2 µs per record in
  Go and 8.45 µs in Java with three fresh processes per implementation.
  Repeating the full comparison with seven processes on the same commit
  gave 5.82 µs in Go and 7.15 µs in Java. These medians cannot predict
  which implementation will be faster under contention on your host.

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
