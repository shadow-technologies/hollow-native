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
* **Same work.** Every workload folds what it read into a digest; if the two
  digests differ, the report says so.
* **Fresh processes.** Process metrics include runtime start-up and JIT
  warm-up, which is what a deployment pays.

The method is described in full in the
[parity suite's README](https://github.com/shadow-technologies/hollow-native/blob/main/parity/README.md#performance-checks).
Any metric worse than Java's must be listed in the implementation's
performance known-gaps file
([`parity/known-gaps/go-perf.txt`](https://github.com/shadow-technologies/hollow-native/blob/main/parity/known-gaps/go-perf.txt)
for Go), which is empty.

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
  latencies, process start-up, CPU time and peak RSS favour Go further.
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

The report is written to `parity/build/report/perf-go.md` and `perf-go.json`,
which are not committed. `-parity.perf.enforce` turns worse-than-Java metrics
into failures unless they are listed in the known-gaps file. Continuous
integration runs the comparison at 20,000 records for information only,
since shared runners are too noisy to gate on.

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
./...` fails while the two disagree. Commit both. Use as many records as the
release machine can hold; the parity suite's README gives the memory each
size needs.
