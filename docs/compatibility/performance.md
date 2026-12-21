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

The recorded run ([`go.json`](https://github.com/shadow-technologies/hollow-native/blob/main/docs/compatibility/performance/go.json)) was measured on 21 December 2026, at commit `e0f8dee41b1a` of this repository, with go1.23.4, OpenJDK 11.0.31 and Java Hollow 7.17.1-2-gb1410e64a, on linux/amd64 with 4 CPUs (AMD EPYC) and 7.75 GiB of memory.
Its data set is small: 40,000 top-level records in 4 versions (a 6.89 MiB snapshot, 30.7 MiB of blobs in all). Each workload ran in 7 fresh processes per implementation, with 5 iterations in each; figures are medians, and latencies are steady state unless noted. The ratio is Go divided by Java; lower is better.

All 48 metrics the comparison reports were at or below Java's; these are the main ones:

<div class="hn-perf" markdown>

| Workload | Metric | Java | Go | Go/Java |
| --- | --- | ---: | ---: | ---: |
| Load a snapshot | latency | 16.4 ms | 3.22 ms | 0.20 |
|  | retained heap | 8.54 MiB | 7.07 MiB | 0.83 |
|  | process peak RSS | 80.8 MiB | 20.4 MiB | 0.25 |
| Apply a delta | latency per delta | 12.9 ms | 3.63 ms | 0.28 |
|  | retained heap | 11.6 MiB | 6.95 MiB | 0.60 |
| Read every field of every record | latency per value | 24.6 ns | 12.1 ns | 0.49 |
| Primary key index | build | 1.75 ms | 869 µs | 0.50 |
|  | lookup | 116 ns | 31.8 ns | 0.27 |
|  | index memory | 130 KiB | 120 KiB | 0.93 |
| Hash index | build | 11.9 ms | 1.63 ms | 0.14 |
|  | lookup | 1.97 µs | 1.15 µs | 0.58 |
|  | index memory | 130 KiB | 81.4 KiB | 0.63 |
| Produce a snapshot cycle | latency per record | 17.4 µs | 13.5 µs | 0.78 |
| Produce a delta cycle | latency per record | 16.3 µs | 14.6 µs | 0.90 |
|  | write state retained heap | 27.9 MiB | 22.5 MiB | 0.81 |
| Blobs produced | snapshot size | 6.48 MiB | 6.47 MiB | 1.00 |
|  | delta size | 598 KiB | 598 KiB | 1.00 |
|  | reverse delta size | 606 KiB | 606 KiB | 1.00 |
| Populate from one thread | latency per record | 17.2 µs | 12.5 µs | 0.73 |
| Populate from four threads | latency per record | 7.15 µs | 5.82 µs | 0.81 |

</div>

The ratios within 0.15 of 1 (primary key index, index memory; produce a delta cycle, latency per record) may not hold at production scale: re-measure them there before relying on them.

??? note "All 48 metrics of the run"

    <div class="hn-perf" markdown>

    | Workload | Metric | Java | Go | Go/Java |
    | --- | --- | ---: | ---: | ---: |
    | Load a snapshot | load latency, steady | 16.4 ms | 3.22 ms | 0.20 |
    |  | load latency, first | 92.5 ms | 4.50 ms | 0.05 |
    |  | retained heap | 8.54 MiB | 7.07 MiB | 0.83 |
    |  | process peak RSS | 80.8 MiB | 20.4 MiB | 0.25 |
    |  | process CPU time | 694 ms | 47.7 ms | 0.07 |
    |  | process wall time | 378 ms | 42.9 ms | 0.11 |
    | Apply deltas | apply latency, steady | 12.9 ms | 3.63 ms | 0.28 |
    |  | apply latency, first | 32.8 ms | 4.92 ms | 0.15 |
    |  | retained heap | 11.6 MiB | 6.95 MiB | 0.60 |
    |  | process peak RSS | 103 MiB | 33.5 MiB | 0.32 |
    |  | process CPU time | 1.43 s | 173 ms | 0.12 |
    |  | process wall time | 607 ms | 95.1 ms | 0.16 |
    | Read every field | scan latency, steady | 24.6 ns | 12.1 ns | 0.49 |
    |  | scan latency, first | 78.8 ns | 13.4 ns | 0.17 |
    |  | retained heap | 8.54 MiB | 7.07 MiB | 0.83 |
    |  | process peak RSS | 95.9 MiB | 20.8 MiB | 0.22 |
    |  | process CPU time | 1.07 s | 118 ms | 0.11 |
    |  | process wall time | 490 ms | 112 ms | 0.23 |
    | Primary key index | build latency, steady | 1.75 ms | 869 µs | 0.50 |
    |  | build latency, first | 13.6 ms | 849 µs | 0.06 |
    |  | lookup latency, steady | 116 ns | 31.8 ns | 0.27 |
    |  | lookup latency, first | 238 ns | 29.7 ns | 0.12 |
    |  | retained heap | 8.69 MiB | 7.19 MiB | 0.83 |
    |  | index heap | 130 KiB | 120 KiB | 0.93 |
    |  | process peak RSS | 98.2 MiB | 22.2 MiB | 0.23 |
    |  | process CPU time | 679 ms | 55.2 ms | 0.08 |
    |  | process wall time | 329 ms | 47.4 ms | 0.14 |
    | Hash index | build latency, steady | 11.9 ms | 1.63 ms | 0.14 |
    |  | build latency, first | 36.9 ms | 1.59 ms | 0.04 |
    |  | lookup latency, steady | 1.97 µs | 1.15 µs | 0.58 |
    |  | lookup latency, first | 2.40 µs | 1.16 µs | 0.48 |
    |  | retained heap | 8.71 MiB | 7.15 MiB | 0.82 |
    |  | index heap | 130 KiB | 81.4 KiB | 0.63 |
    |  | process peak RSS | 132 MiB | 21.6 MiB | 0.16 |
    |  | process CPU time | 1.64 s | 279 ms | 0.17 |
    |  | process wall time | 779 ms | 271 ms | 0.35 |
    | Produce | delta-cycle latency, steady | 16.3 µs | 14.6 µs | 0.90 |
    |  | delta-cycle latency, first | 20.7 µs | 14.2 µs | 0.68 |
    |  | snapshot-cycle latency, steady | 17.4 µs | 13.5 µs | 0.78 |
    |  | snapshot-cycle latency, first | 29.3 µs | 13.7 µs | 0.47 |
    |  | retained heap | 27.9 MiB | 22.5 MiB | 0.81 |
    |  | delta size on disk | 598 KiB | 598 KiB | 1.00 |
    |  | reverse delta size on disk | 606 KiB | 606 KiB | 1.00 |
    |  | snapshot size on disk | 6.48 MiB | 6.47 MiB | 1.00 |
    | Populate concurrently | populate, 1 worker latency, steady | 17.2 µs | 12.5 µs | 0.73 |
    |  | populate, 1 worker latency, first | 20.4 µs | 12.6 µs | 0.61 |
    |  | populate, 4 workers latency, steady | 7.15 µs | 5.82 µs | 0.81 |
    |  | populate, 4 workers latency, first | 12.9 µs | 6.25 µs | 0.48 |

    </div>

<!-- perf:go:end -->

## Rust

The tables below come from the last recorded Rust run. It compares Rust
with Java and Go on the same inputs.

<!-- perf:rust:begin -->
<!-- Generated from docs/compatibility/performance/rust.json by go test ./internal/docsite -run TestDocsPerformancePage -update; edit that file's run, not this section. -->

The recorded run ([`rust.json`](https://github.com/shadow-technologies/hollow-native/blob/main/docs/compatibility/performance/rust.json)) was measured on 21 December 2026, at commit `bbb9dd4dc136` of this repository, with rustc 1.100.1 (20ddd0171 2026-11-25), OpenJDK 11.0.31 and Java Hollow 7.17.1-2-gb1410e64a, on linux/amd64 with 4 CPUs (AMD EPYC) and 7.75 GiB of memory.
Its data set is small: 40,000 top-level records in 4 versions (a 6.89 MiB snapshot, 30.7 MiB of blobs in all). Each workload ran in 3 fresh processes per implementation, with 5 iterations in each; figures are medians, and latencies are steady state unless noted. The ratio is Rust divided by Java; lower is better.

Go ran every workload in the same run, on the same inputs, as an informational baseline (built with go1.23.4); the tables show its figures and Rust divided by Go. Of the 48 metrics compared with Go, 1 was above Go's by more than the 10% tolerance (apply deltas, apply latency, first, 1.32).

All 48 metrics the comparison reports were at or below Java's; these are the main ones:

<div class="hn-perf" markdown>

| Workload | Metric | Java | Go | Rust | Rust/Go | Rust/Java |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Load a snapshot | latency | 19.8 ms | 3.53 ms | 3.77 ms | 1.07 | 0.19 |
|  | retained heap | 8.54 MiB | 7.07 MiB | 6.88 MiB | 0.97 | 0.81 |
|  | process peak RSS | 81.5 MiB | 21.3 MiB | 10.9 MiB | 0.51 | 0.13 |
| Apply a delta | latency per delta | 11.8 ms | 3.30 ms | 3.43 ms | 1.04 | 0.29 |
|  | retained heap | 11.6 MiB | 6.95 MiB | 6.76 MiB | 0.97 | 0.58 |
| Read every field of every record | latency per value | 22.7 ns | 12.2 ns | 5.07 ns | 0.41 | 0.22 |
| Primary key index | build | 1.78 ms | 831 µs | 648 µs | 0.78 | 0.36 |
|  | lookup | 140 ns | 36.7 ns | 25.4 ns | 0.69 | 0.18 |
|  | index memory | 130 KiB | 120 KiB | 120 KiB | 1.00 | 0.93 |
| Hash index | build | 9.07 ms | 1.56 ms | 979 µs | 0.63 | 0.11 |
|  | lookup | 2.31 µs | 1.16 µs | 193 ns | 0.17 | 0.08 |
|  | index memory | 130 KiB | 81.5 KiB | 79.6 KiB | 0.98 | 0.61 |
| Produce a snapshot cycle | latency per record | 20.6 µs | 16.8 µs | 9.14 µs | 0.54 | 0.44 |
| Produce a delta cycle | latency per record | 19.6 µs | 16.8 µs | 10.8 µs | 0.64 | 0.55 |
|  | write state retained heap | 27.9 MiB | 22.5 MiB | 12.9 MiB | 0.57 | 0.46 |
| Blobs produced | snapshot size | 6.48 MiB | 6.47 MiB | 6.47 MiB | 1.00 | 1.00 |
|  | delta size | 598 KiB | 598 KiB | 598 KiB | 1.00 | 1.00 |
|  | reverse delta size | 606 KiB | 606 KiB | 606 KiB | 1.00 | 1.00 |
| Populate from one thread | latency per record | 19.8 µs | 15.4 µs | 8.33 µs | 0.54 | 0.42 |
| Populate from four threads | latency per record | 8.90 µs | 6.59 µs | 4.05 µs | 0.62 | 0.46 |

</div>

The ratios within 0.15 of 1 (primary key index, index memory) may not hold at production scale: re-measure them there before relying on them.

??? note "All 48 metrics of the run"

    <div class="hn-perf" markdown>

    | Workload | Metric | Java | Go | Rust | Rust/Go | Rust/Java |
    | --- | --- | ---: | ---: | ---: | ---: | ---: |
    | Load a snapshot | load latency, steady | 19.8 ms | 3.53 ms | 3.77 ms | 1.07 | 0.19 |
    |  | load latency, first | 91.5 ms | 4.80 ms | 4.60 ms | 0.96 | 0.05 |
    |  | retained heap | 8.54 MiB | 7.07 MiB | 6.88 MiB | 0.97 | 0.81 |
    |  | process peak RSS | 81.5 MiB | 21.3 MiB | 10.9 MiB | 0.51 | 0.13 |
    |  | process CPU time | 836 ms | 53.5 ms | 29.5 ms | 0.55 | 0.04 |
    |  | process wall time | 433 ms | 48.4 ms | 29.9 ms | 0.62 | 0.07 |
    | Apply deltas | apply latency, steady | 11.8 ms | 3.30 ms | 3.43 ms | 1.04 | 0.29 |
    |  | apply latency, first | 35.1 ms | 4.55 ms | 6.00 ms | 1.32 | 0.17 |
    |  | retained heap | 11.6 MiB | 6.95 MiB | 6.76 MiB | 0.97 | 0.58 |
    |  | process peak RSS | 111 MiB | 34.7 MiB | 23.1 MiB | 0.67 | 0.21 |
    |  | process CPU time | 1.42 s | 170 ms | 138 ms | 0.81 | 0.10 |
    |  | process wall time | 585 ms | 91.8 ms | 83.4 ms | 0.91 | 0.14 |
    | Read every field | scan latency, steady | 22.7 ns | 12.2 ns | 5.07 ns | 0.41 | 0.22 |
    |  | scan latency, first | 79.3 ns | 13.4 ns | 5.14 ns | 0.38 | 0.06 |
    |  | retained heap | 8.54 MiB | 7.07 MiB | 6.88 MiB | 0.97 | 0.81 |
    |  | process peak RSS | 101 MiB | 21.0 MiB | 10.9 MiB | 0.52 | 0.11 |
    |  | process CPU time | 1.12 s | 120 ms | 47.5 ms | 0.40 | 0.04 |
    |  | process wall time | 530 ms | 115 ms | 47.8 ms | 0.42 | 0.09 |
    | Primary key index | build latency, steady | 1.78 ms | 831 µs | 648 µs | 0.78 | 0.36 |
    |  | build latency, first | 16.4 ms | 1.26 ms | 740 µs | 0.59 | 0.05 |
    |  | lookup latency, steady | 140 ns | 36.7 ns | 25.4 ns | 0.69 | 0.18 |
    |  | lookup latency, first | 269 ns | 41.4 ns | 22.4 ns | 0.54 | 0.08 |
    |  | retained heap | 8.69 MiB | 7.19 MiB | 7.00 MiB | 0.97 | 0.81 |
    |  | index heap | 130 KiB | 120 KiB | 120 KiB | 1.00 | 0.93 |
    |  | process peak RSS | 98.8 MiB | 21.6 MiB | 11.5 MiB | 0.53 | 0.12 |
    |  | process CPU time | 776 ms | 64.0 ms | 42.5 ms | 0.66 | 0.05 |
    |  | process wall time | 357 ms | 55.2 ms | 42.7 ms | 0.77 | 0.12 |
    | Hash index | build latency, steady | 9.07 ms | 1.56 ms | 979 µs | 0.63 | 0.11 |
    |  | build latency, first | 40.9 ms | 1.89 ms | 1.13 ms | 0.60 | 0.03 |
    |  | lookup latency, steady | 2.31 µs | 1.16 µs | 193 ns | 0.17 | 0.08 |
    |  | lookup latency, first | 2.78 µs | 1.24 µs | 207 ns | 0.17 | 0.07 |
    |  | retained heap | 8.71 MiB | 7.15 MiB | 6.96 MiB | 0.97 | 0.80 |
    |  | index heap | 130 KiB | 81.5 KiB | 79.6 KiB | 0.98 | 0.61 |
    |  | process peak RSS | 133 MiB | 22.3 MiB | 11.6 MiB | 0.52 | 0.09 |
    |  | process CPU time | 1.62 s | 280 ms | 75.0 ms | 0.27 | 0.05 |
    |  | process wall time | 861 ms | 271 ms | 75.3 ms | 0.28 | 0.09 |
    | Produce | delta-cycle latency, steady | 19.6 µs | 16.8 µs | 10.8 µs | 0.64 | 0.55 |
    |  | delta-cycle latency, first | 25.0 µs | 17.8 µs | 13.0 µs | 0.73 | 0.52 |
    |  | snapshot-cycle latency, steady | 20.6 µs | 16.8 µs | 9.14 µs | 0.54 | 0.44 |
    |  | snapshot-cycle latency, first | 37.9 µs | 17.1 µs | 8.01 µs | 0.47 | 0.21 |
    |  | retained heap | 27.9 MiB | 22.5 MiB | 12.9 MiB | 0.57 | 0.46 |
    |  | delta size on disk | 598 KiB | 598 KiB | 598 KiB | 1.00 | 1.00 |
    |  | reverse delta size on disk | 606 KiB | 606 KiB | 606 KiB | 1.00 | 1.00 |
    |  | snapshot size on disk | 6.48 MiB | 6.47 MiB | 6.47 MiB | 1.00 | 1.00 |
    | Populate concurrently | populate, 1 worker latency, steady | 19.8 µs | 15.4 µs | 8.33 µs | 0.54 | 0.42 |
    |  | populate, 1 worker latency, first | 27.2 µs | 13.7 µs | 8.67 µs | 0.63 | 0.32 |
    |  | populate, 4 workers latency, steady | 8.90 µs | 6.59 µs | 4.05 µs | 0.62 | 0.46 |
    |  | populate, 4 workers latency, first | 14.7 µs | 6.61 µs | 4.69 µs | 0.71 | 0.32 |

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
