# Hollow parity suite

This directory is the conformance suite for the native Hollow implementations
in this repository. It answers two questions about an implementation, with the
Java Hollow in `third_party/hollow-java` as the reference:

1. **Functional parity.** Can it consume everything Java produces, produce
   everything Java can consume, and hand a delta chain back and forth with
   Java, and does it see exactly the same data at every step?
2. **Resource parity.** On identical inputs, does it use no more memory, CPU
   and disk than Java, and answer no slower?

The suite is language-neutral. Each implementation supplies a small *driver*
executable that speaks the protocol below; the orchestrator runs the Java
driver and the driver under test over the same scenarios and compares what
they wrote. Go is the default implementation under test; any other plugs in
as an external driver binary, which is how the Rust implementation in
`rust/` runs (see [Adding an implementation](#adding-an-implementation)).

The documentation site summarizes what the suite establishes, for readers
who will not run it: [How compatibility is established](../docs/compatibility/index.md),
[Status by area](../docs/compatibility/status.md) and
[Measured performance](../docs/compatibility/performance.md). Update those
pages when a check, a known gap or a recorded measurement changes.

```
parity/
  java/            Java reference driver (plain javac build, no dependencies)
  scenarios/       hand-written edge scenarios (generated ones are built in code)
  known-gaps/      acknowledged differences, one file per implementation
  build/           build outputs and reports (not committed)
go/parity/         orchestrator: scenario generation, checks, reports (go test)
go/parity/godriver Go driver
go/cmd/hollow-parity   Go driver as a standalone binary
rust/hollow-parity     Rust driver (cargo build --release -p hollow-parity)
```

## Running

Requirements: a JDK (11+) on `PATH` and the submodule
(`git submodule update --init --recursive`). All commands run from `go/`.

| Goal | Command |
|---|---|
| Functional parity, Go vs Java | `go test ./parity -run TestParity` |
| ... treating acknowledged gaps as failures | `go test ./parity -run TestParity -parity.strict` |
| ... one scenario or check | `go test ./parity -run 'TestParity/collections/consume/delta-chain'` |
| ... keeping blobs and dumps for inspection | add `-parity.workdir /some/dir` |
| ... more random data models | add `-parity.random 50 -parity.seed 7` |
| Validate the suite itself (Java vs Java) | `go test ./parity -run TestParity -parity.impl=java` |
| Go vs Java on Netflix's public fake-data chain (170 MB snapshots, ~100 deltas), by digest | `tools/java-fixtures/download-fakedata.sh DIR`, then `HOLLOW_FAKEDATA_DIR=DIR go test ./parity -run TestPublicFakeData -v` |
| Performance, Go vs Java | `go test ./parity -run TestPerformance -parity.perf -parity.perf.records 40000 -v` |
| ... with Go as a second, informational baseline | add `-parity.perf.baseline go` |
| [Sustained consumer refresh](#sustained-consumer-refresh), Go vs Java | `go test ./parity -run '^TestRefreshPerformance$' -parity.refresh -parity.perf.java=-Xmx1500m -count=1 -timeout 15m -v` |

Without a JDK the functional suite skips; CI sets
`HOLLOW_PARITY_REQUIRE_JAVA=1` to make that a failure instead.

### Another implementation

`-parity.impl` chooses the implementation under test, for the functional
suite, the performance comparison and the fake-data test alike: `go` (the
default, the in-tree Go driver), or `name=command ...` for an external
driver binary, run once per command. The name, lower-case, names the
implementation's files: `known-gaps/<name>.txt`, `known-gaps/<name>-perf.txt`
and the reports. For Rust, build the driver once, from `rust/`, with
`cargo build --release -p hollow-parity`, then from `go/`:

| Goal | Command |
|---|---|
| Functional parity, Rust vs Java | `go test ./parity -run TestParity -parity.impl "rust=$PWD/../rust/target/release/hollow-parity"` |
| Performance, Rust vs Java and vs Go | `go test ./parity -run TestPerformance -parity.perf -parity.impl "rust=$PWD/../rust/target/release/hollow-parity" -parity.impl.toolchain "$(rustc --version)" -parity.perf.baseline go -v` |
| Rust vs Java on the public fake-data chain | `HOLLOW_FAKEDATA_DIR=DIR go test ./parity -run TestPublicFakeData -parity.impl "rust=$PWD/../rust/target/release/hollow-parity" -v` |
| Go and Rust against the same Java digests at every public snapshot and the chain end | `HOLLOW_FAKEDATA_DIR=DIR go test ./parity -run TestPublicFakeData -parity.fakedata.also "rust=$PWD/../rust/target/release/hollow-parity" -count=1 -timeout 30m -v` |

`-parity.impl=java`, the functional suite's self-check, is refused by the
performance comparison and the fake-data test, which compare an
implementation with Java. The suite bounds each driver command
(two minutes): an external driver still running then is killed, with every
process it started (on Unix, its process group), and the check reports the
hang. Interrupting the run (Ctrl-C) or terminating it kills the external
driver it is running in the same way, before the run ends: a driver in a
group of its own would not receive the interrupt.

Reports are written to `parity/build/report/`: `<impl>.md` / `<impl>.json`
(the functional matrix with an example difference per check, `go.md` for
Go) and `perf-<impl>.md` / `perf-<impl>.json`.

## Functional checks

Every scenario is produced once by Java and once by the implementation. The
checks then fall into three groups.

| Check | Asserts |
|---|---|
| `consume/snapshots` | Every Java snapshot loads to the same state. |
| `consume/delta-chain`, `consume/reverse-chain` | Applying Java's deltas / reverse deltas gives the same state at every version. |
| `consume/round-trip` | Forward, backward and forward again over the chain stays in step. |
| `consume/checksum` | The state checksum equals `HollowChecksum`, for loaded and delta-applied states. |
| `consume/refresh` | The consumer API reaches each requested version, taking the same snapshot/delta transitions as `HollowConsumer`. |
| `consume/filter` | Type and field filters select the same data, on load and across deltas. |
| `consume/query` | Primary-key and hash indexes return the same ordinals, on a loaded and a delta-applied state. |
| `consume/hash-key-lookup` | Looking a key up inside sets and maps by their hash key (`findElement`, `findEntry`) finds the same elements and entries. |
| `consume/generated-api` | Records read through the generated typed API are the records Java sees, on load and across deltas. |
| `consume/reject-foreign-delta` | A delta that does not originate from the current state is refused. |
| `consume/reject-corrupt` | Truncated and corrupt blobs are refused. |
| `produce/published-blobs` | The same snapshots, deltas and reverse deltas are published for each cycle. |
| `produce/snapshots-readable` | Java loads every produced snapshot and sees what the implementation itself sees. |
| `produce/snapshots-equivalent` | Each produced snapshot holds exactly the records Java's snapshot holds. |
| `produce/shard-counts` | Each produced snapshot splits every type into as many shards as Java's does (shard size bounds a consumer's delta memory). |
| `produce/delta-chain`, `produce/reverse-chain` | Produced deltas, applied by Java, land on each produced snapshot (Hollow's integrity invariant) and on the right data. |
| `produce/incremental` | The incremental producer, fed each cycle as mutations, publishes what Java's incremental producer publishes. |
| `produce/collection-schema` | After restore, each producer continues a chain across a compatible object change. It rejects changes to a shared collection's element, key or value type or hash key during the integrity check. Runs once under `collection-evolution`. |
| `mixed/impl-continues-reference` | The implementation restores a Java-produced state and continues the chain; both sides can follow it. |
| `mixed/reference-continues-impl` | Java restores an implementation-produced state and continues the chain; both sides can follow it. |
| `produce/object-mapper` | One fixed data model, defined as annotated Java classes and as the implementation's native types, publishes through the two object mappers the same blobs, and Java reads from both stores the same schemas and records at every version (from snapshots and through deltas) and the same shard counts. It runs once per suite run, reported under the scenario `object-mapper`. |

Scenarios (`go/parity/cases.go`) cover: every field type with nulls and
boundary values; references and shared sub-records; lists, sets and maps with
and without hash keys, nested and empty; explicit sharding; wide records;
append-only, remove-only, heavy-churn, empty and unchanged cycles; randomly
generated data models (`-parity.random`); producer-chosen shard counts and
type resharding; a data model that grows or shrinks half way through the
chain; and the hand-written edge cases in
`scenarios/` (duplicate records, null sentinels, types that stay empty). Record
insertion order is shuffled every cycle, because a producer must not depend on
it.

### Known gaps are a ratchet

`known-gaps/<impl>.txt` lists every acknowledged difference with its root
cause. The suite fails when a check differs from Java without being listed,
and also when everything an entry covers passes (the entry must be deleted).
An implementation has functional parity when its file is empty.

```
# <scenario>/<check> glob        reason
*/consume/refresh                consumer has no update planning ...
# "!" carves an exception out of a later, broader entry: these must pass.
!primitives-plain/consume/delta-chain
*/consume/delta-chain            delta-applied records are overlaid ...
```

## Performance checks

`TestPerformance` generates one dataset, has Java produce the blobs, and runs
each workload for both implementations in fresh processes (and for the
baseline, when there is one; see [Baseline](#baseline)):

| Workload | Measures |
|---|---|
| `load-snapshot` | Reading a snapshot from disk into a queryable state. |
| `apply-deltas` | Applying the forward delta chain to a loaded state. |
| `read-all` | Reading every field of every record. |
| `primary-key-index` | Building a primary key index; looking up every key and as many misses. |
| `hash-index` | Building a hash index on a low-cardinality field; querying it once per record. |
| `produce` | Populating a write state and serializing a snapshot, then a delta and reverse delta. |
| `populate-concurrent` | Populating a write state from one thread, then from four at once (each adds a contiguous share of the records). |

For each it reports latency per operation (first iteration, and steady state),
retained heap after GC, index memory, blob sizes on disk, and the process's
peak RSS, CPU time and wall time, as a ratio to Java. Lower is better; a ratio
above `1 + tolerance` is marked worse.

How the comparison is kept honest:

- **Same inputs.** Read workloads consume blobs Java produced, so a producer
  defect in the implementation cannot skew them.
- **Same work.** Each fresh process must match Java's digest, operation
  counts and number of timings for each reference phase. The write workloads
  check record counts. The functional suite checks record contents.
- **Fresh processes.** Process metrics include runtime startup and JIT
  warm-up, which is what a deployment pays. "First" versus "steady" separates
  the JVM's cold and warmed-up latency.
- **Interleaved runs.** Within a workload the processes alternate between
  the implementations run by run (Java, the implementation, the baseline,
  Java, ...), so load on the machine that drifts during the run affects
  them alike.
- **Peak RSS** is read from the kernel's high-water mark by the process
  itself, because on Linux a child's exit rusage is floored at its parent's
  RSS.
- **Input is not the library.** The `produce` workload has to parse a large
  JSON dataset first, which dwarfs the write state in both drivers. It
  therefore reports retained heap as growth over the loaded input and omits
  whole-process figures, which would measure the drivers' JSON handling (and,
  for RSS, each runtime's GC pacing against that input) rather than the
  implementations.

Run it on a quiet machine, with a dataset large enough to matter
(`-parity.perf.records`), and treat single-digit-percent differences as noise.
It needs memory: the dataset is generated in the test process and each
workload runs a JVM and a driver process. As a guide, 40,000 records peaks
around 2 GB; cap the JVM with `-parity.perf.java "-Xmx1500m"` on small
machines and do not run it next to other tests.
`-parity.perf.enforce` turns worse-than-Java metrics into failures unless
listed in `known-gaps/<impl>-perf.txt` (`<workload>/<metric-with-dashes>`).

### Baseline

`-parity.perf.baseline` names a second implementation, `go` or
`name=command ...` like `-parity.impl` (with
`-parity.perf.baseline.toolchain` for an external driver's toolchain), that
runs every workload too, on the same inputs and in the same run. It answers
"is the implementation faster than the other native one?" without a second
run on a machine whose load has changed in between. The report then shows,
per metric, Java, the implementation, the baseline, the ratio to Java and
the ratio to the baseline (`vs <baseline>`), marks metrics worse than the
baseline beyond the tolerance, and checks that the baseline computed Java's
digest. The baseline is informational: `-parity.perf.enforce` and
`-parity.perf.record` judge the implementation against Java only. The JSON
report carries the baseline in fields that are absent without one
(`baseline`, `baselineRatio`, `worseThanBaseline`, `baselineError`,
`baselineResultsMatch`).

Each run writes its report to `parity/build/report/perf-<impl>.md` and
`perf-<impl>.json`, which are not committed. Every report states its
conditions: the date, the machine (OS, architecture, CPUs and, on Linux, the
CPU model and memory), the data set (records, versions, snapshot and blob
sizes), the options, the implementation's toolchain (for an external
driver, what `-parity.impl.toolchain` says), the JVM, the Java Hollow
reference version and commit, and the commit of this repository, flagged
when `go/`, `parity/` or the implementation's own directory (`rust/` for
`rust`) had uncommitted changes.

### Recorded runs

The documentation shows a recorded run, not a hand-copied one.
`-parity.perf.record` also writes the run's JSON report to
`docs/compatibility/performance/<impl>.json` (Go's is `go.json`), and is
refused if a workload failed or the results differ from the reference's. The
tables of the [Measured performance](../docs/compatibility/performance.md)
page are generated from that file, and `go test ./internal/docsite` fails
while the page and the file disagree.

Refresh it **at each release, on the release machine**, after the release
commit, with nothing else running. From `go/`:

```bash
go test ./parity -run TestPerformance -parity.perf -parity.perf.records=40000 -parity.perf.runs=3 -parity.perf.iterations=5 -parity.perf.java="-Xmx1500m" -parity.perf.record -count=1 -timeout 15m
go test ./internal/docsite -run TestDocsPerformancePage -update
```

then commit `docs/compatibility/performance/go.json` and
`docs/compatibility/performance.md` together. Raise `-parity.perf.records`
(and the JVM's `-Xmx`) as far as the release machine allows; the page states
the size the numbers were measured at. Between releases, record a run only
when a change is meant to move the numbers, and say so in the commit. A
second implementation records its own file in the same directory (the same
command with its `-parity.impl` and `-parity.impl.toolchain` writes
`docs/compatibility/performance/<impl>.json`) and adds its entry to
`perfImpls` in `go/internal/docsite/performance_test.go`, with
`perf:<impl>` markers on the page.

### Sustained consumer refresh

`TestRefreshPerformance` measures a long-lived consumer following a changing
catalog. Each process loads one snapshot, applies 20 untimed deltas and
measures the next 120, one refresh per version. Java generates the blobs
once, writing one cycle at a time. By default the catalog holds 20,000
movies with shared tags. Each cycle replaces about 1% of the IDs and
revises about 5% of the continuing titles. Each driver runs in three fresh
processes, rotating which driver goes first in each round.

To include all three drivers, build `hollow-parity` in release mode first,
then run from `go/` on a quiet machine.

```bash
go test ./parity -run '^TestRefreshPerformance$' -parity.refresh -count=1 -timeout 30m -v \
  -parity.impl "rust=$PWD/../rust/target/release/hollow-parity" \
  -parity.impl.toolchain "$(rustc --version)" -parity.perf.baseline go \
  -parity.perf.java=-Xmx1500m -parity.perf.records=40000 -parity.perf.runs=3 \
  -parity.refresh.warmup=50 -parity.refresh.steps=1000
```

- On a dedicated host with ample memory, increase `-parity.perf.records`
  (for example to 250000), JVM heap and timeout together. Check free disk
  for the whole chain. Never run other benchmarks alongside this one.
- To replay an existing immutable store, add
  `-parity.refresh.blobs=/absolute/path/to/store`. The harness starts at
  its earliest snapshot and follows forward deltas. Use one delta per
  source version. The harness rejects ambiguous Java filename prefixes
  such as `delta-1-2` alongside `delta-10-11`. Set
  `-parity.refresh.steps=0` to measure all deltas after warm-up and lower
  `-parity.refresh.warmup` for short chains. No blobs are written there.
  Keep reports from private stores private too, as they contain versions,
  digests and machine details.
- For a CI smoke test, use 500 records, two warm-up deltas, twelve measured
  deltas and one run. This checks the protocol and results only. Keep the
  existing `TestPerformance` gate and recorded reports separate.

The timer includes filesystem retrieval, planning, applying the update,
publishing state and transition listeners. It excludes process startup,
the initial snapshot, warm-up, validation and the final scan. Every
driver must reach each requested version in one transition and agree on
the final `read-all` digest. The digest is a workload check. Use the
functional suite for detailed state comparisons.

`parity/build/report/refresh-<impl>.md` shows nearest-rank p50, p95 and
p99 per process. Its JSON companion keeps the environment, version list,
raw nanoseconds in version order, final digest and allocation totals.
Inspect multiple runs and use plenty of samples for tails. With fewer
than 100 samples, p99 is simply the maximum.

Allocation averages cover the entire measured batch including listener
and driver work. Use them to track changes **within one runtime**.

| Runtime | Counter scope |
|---|---|
| Go | Process-wide heap bytes and allocations from `runtime.MemStats.TotalAlloc` and `Mallocs`. |
| Java | Approximate bytes allocated on the calling thread from `ThreadMXBean`, when enabled. |
| Rust | Successful allocations and reallocations on the calling thread from the driver's existing counting allocator. |

Thread counters exclude worker activity. A dash means unavailable.
These counters measure allocation activity separately from retained heap
and peak RSS in `TestPerformance`.

## Driver protocol

A driver is an executable accepting these commands. Flags are `--name value`;
everything else is positional. Exit status 0 means the command ran.

### `produce --scenario FILE --out DIR [--from-cycle I] [--to-cycle J] [--restore-version V] [--incremental true]`

Run cycles `[I, J)` of the scenario through the implementation's producer and
publish into `DIR` with Hollow's filesystem layout: `snapshot-<v>`,
`delta-<from>-<to>`, `reversedelta-<from>-<to>`. With `--restore-version`, first
restore the producer from `DIR/snapshot-<V>`.

With `--incremental true`, use the incremental producer instead: for each
cycle, delete by primary key every top-level record of the previous cycle
that is gone, and add-or-modify every record that is new or changed (two
records are the same when their JSON is equal ignoring key order and null
members). Top-level types must have a primary key made of their own scalar
fields; where several records share a key, the last one wins.

A scenario is JSON:

```json
{
  "name": "example",
  "schema": "Movie @PrimaryKey(id) { long id; String title; }\nString { string value; }",
  "numShards": {"Movie": 4},
  "cycles": [{"version": 1, "recordsFile": "cycle-1.jsonl"}, {"version": 2, "records": [...]}]
}
```

Optional producer settings: `numShards` pins the shard count of individual
types; `targetMaxTypeShardSize` (bytes) lets the producer choose shard counts
itself; `typeResharding: true` additionally lets it change a type's shard
count between cycles (Hollow's `withTypeResharding`).

A cycle may carry its own `"schema"`: the data model in effect from that
cycle on, modelling a producer redeployed with a changed model. A producer has
one data model, so a `produce` command must not span such a change; the suite
produces each stretch separately, restoring between them, and a driver uses
the model in effect at its first cycle.

`schema` is Hollow's schema DSL. Each cycle lists **every** top-level record
of that state, inline or one per line in `recordsFile`, as
`{"type": "Movie", "data": {...}}`. `data` is typed by the schema:

| Schema | JSON |
|---|---|
| object | object; an absent or `null` field is null; a reference nests the referenced record |
| `int`, `long` | integer |
| `float`, `double` | number, or `"NaN"`, `"Infinity"`, `"-Infinity"` |
| `boolean`, `string` | `true`/`false`, string |
| `bytes` | hex string |
| list, set | array of element records |
| map | array of `[key, value]` pairs |

### `produce-mapped --out DIR`

Publish a fixed data model through the implementation's object mapper (Java's
`HollowObjectMapper`, Go's struct mapping) into `DIR`, with Hollow's
filesystem layout, versions 1, 2, 3, 4, a snapshot every cycle. Nothing is read
from a scenario: the model and the data are defined in the driver's code, as
an application defines them, in
`java/src/com/shadow/hollow/parity/Mapped.java` (annotated classes) and
`go/parity/godriver/mapped.go` (structs). Another implementation translates
that model to its own native types, choosing its mapping's options so that
the schemas match Java's.

The model exercises every mapping decision: each primitive and boxed scalar
(`int`, `short`, `byte`, `char`, `long`, `boolean`, `float`, `double`;
`Integer`, `Short`, `Byte`, `Character`, `Long`, `Boolean`, `Float`, `Double`),
referenced and `@HollowInline` strings and boxed values, `byte[]`, an enum, a
`Date`, a nested object several records share, a list, sets and maps with
default and explicit (`@HollowHashKey`) hash keys, renamed types
(`@HollowTypeName` on a class and on fields, `@HollowCollectionTypeName`,
`@HollowMapTypeName`), single and compound primary keys (one over a field
path), shard counts pinned on a class and on a collection field
(`@HollowShardLargeType`), `transient` and `@HollowTransient` fields, and
nulls.

Movie `i` (from 1 to 17) is part of cycle `c` when `i >= c`,
`i <= 9 + 2c` and `i % 7 != c`, so every cycle adds and removes records; its
revision `r` counts the cycles `k` in `2..c` with `(7i + k) % 5 == 0`, and
every field is a fixed formula of `i` and `r` (see the two files), so records
change between cycles too.

### `dump --blobs DIR --out DIR [--filter FILE] [--mode ordinal|logical|both] [--api generated] STEP...`

Apply the steps in order to one consumer-side session, writing after step *i*:
`step-<i>.ordinal.dump`, `step-<i>.checksum.dump` and `step-<i>.logical.dump`.
If a step fails, write `step-<i>.error` (free text) and stop.

With `--api generated`, generate the implementation's typed API for the
state's data model and produce the ordinal dump by reading every record and
field through the generated accessors (records, typed references, typed
collection and map-entry access) instead of the generic API. The output
format is unchanged, so it is compared against the reference's ordinal dump.
The Java driver ignores this flag: Java's generated API delegates to the same
accessors its generic dump already uses.

| Step | Meaning |
|---|---|
| `snapshot:<v>` | Load `snapshot-<v>` into a fresh state (blob reader API). |
| `delta:<from>-<to>`, `reversedelta:<from>-<to>` | Apply that blob to the state. |
| `refresh:<v>` | Move to version `v` through the consumer API, with its own update planning. |

`--filter` is `{"rules": [{"op": ..., "type": ..., "field": ...}]}`, applied in
order, with `op` one of `includeAll`, `excludeAll`, `include`,
`includeRecursive`, `exclude`, `excludeRecursive` (Hollow's `TypeFilter`
builder).

Dumps are ASCII and must be byte-identical across drivers.

**Ordinal dump**: what a consumer observes, ordinals included.

```
#hollow-parity-dump v1 ordinal
version <v>                       (refresh steps only)
transitions snapshot:1,delta:2    (refresh steps only: blobs applied by this step)
tag "<name>" "<value>"            (blob header tags, sorted by name)
type <name> <OBJECT|LIST|SET|MAP> count=<populated> max=<highest ordinal or -1> shards=<n>
schema <canonical schema>
<ordinal>\t<record>               (ascending ordinal)
```

- Types are sorted by name. Canonical schema:
  `OBJECT Movie pk(id) {id:LONG,title:REFERENCE(String)}`, `LIST L<E>`,
  `SET S<E> hk(a,b)`, `MAP M<K,V> hk(a)`.
- Object record: fields in schema order, tab-separated. Null is `~`; int/long
  are decimal; boolean `true`/`false`; float is `f` + 8 hex digits of the raw
  bits, double `d` + 16; bytes `x` + hex; a reference is `@<ordinal>`; a string
  is double-quoted with `"` and `\` backslash-escaped and every character
  outside printable ASCII written as `\uXXXX` UTF-16 code units (lower-case
  hex).
- List `[1,2,3]`; set `{3,1,2}` and map `{k:v,k:v}` in the implementation's
  iteration order (Hollow's is bucket order, and it is observable).

**Checksum dump**: `#hollow-parity-dump v1 checksum` then `checksum <int>`,
the `HollowChecksum` of the state.

**Logical dump**: the data independent of ordinal assignment, for comparing
states produced by different implementations.

```
#hollow-parity-dump v1 logical
type <name> <KIND> count=<populated>
schema <canonical schema>
<rendering>                       (sorted bytewise)
```

A rendering inlines references: object `(v1,v2,...)`, list `[r,r]`, set
`{r,r}` with elements sorted, map `{k=v,...}` with entries sorted, scalars as
above, a reference to a filtered-out type as `?<Type>`. Every populated record
of every type is listed, so duplicate and unreferenced records show up.

### `query --blobs DIR --queries FILE --out FILE [--filter FILE] STEP...`

Apply the steps, then answer index queries against the final state.
`{"queries": [{"kind": "primaryKey", "type": T, "fields": [...], "keys": [[...]]},
{"kind": "hash", "type": T, "select": "", "match": [...], "keys": [[...]]}]}`.
Two further kinds look a key up by a collection type's hash key, in every
populated record of that type: `{"kind": "setFind", "type": SetType, "keys":
[[...]]}` (Hollow's `findElement`) and `{"kind": "mapFind", "type": MapType,
"keys": [[...]]}` (`findEntry`). Output:

```
#hollow-parity-query v1
query <n> <kind> <type> <fields,comma-separated>      (no fields for setFind/mapFind)
duplicates <true|false>           (primaryKey only)
<key tuple as JSON array> -> <ordinal or -1>          (primaryKey)
<key tuple as JSON array> -> [<ordinals ascending>]   (hash)
<key tuple as JSON array> -> [<set ordinal>:<element ordinal>,...]          (setFind, sets that hold the key)
<key tuple as JSON array> -> [<map ordinal>:<key ordinal>=<value ordinal>,...]  (mapFind, maps that hold the key)
```

### `bench --workload W --out FILE [--iterations N] ...`

Run one workload (table above) and write
`{"workload", "phases": {name: {"ops", "ns": [per iteration]}}, "counters",
"heapBytes", "peakRssBytes", "digest"}`. Inputs: `--blobs DIR --snapshot V`
(read workloads), `--deltas A-B,B-C` (`apply-deltas`), `--type T --field F`
(index workloads), `--scenario FILE` (`produce`, `populate-concurrent`, which
also takes `--workers N` and reports as its digest the number of distinct
records the state holds, the same however the adds interleave). For
`produce`, start the digest at zero and after each snapshot cycle and each
delta cycle of every iteration, outside the timed interval, fold
`d = d*31 + n` with 64-bit wrapping, where `n` is the total number of distinct
populated records across all types in the current write state.
Index workloads load a fresh
state for every iteration so no build reuses earlier work.

The `read-all` digest starts at 0 and, for types by name and populated ordinals
ascending, folds `d = d*31 + v` (64-bit wrapping) per value: null is 7; int,
long and reference ordinals are the value; boolean is 1 or 2; float/double the
raw bits; string `1000 +` its code point count; bytes `1000 +` its length. A
list folds its size then each element; a set folds its size then the sum of
its elements; a map its size then the sum of `key*31 + value`. Index workloads
fold each lookup result the same way (missing is -1 for primary key, 7 for
hash; a hash hit folds the match count then the sum of ordinals).

### `refresh --blobs DIR --versions FILE --warmup N --out FILE`

Read one decimal version per line. The first is a snapshot and each
subsequent version must be reached by exactly one forward delta through
the same consumer. Skip timing the first N deltas. Write JSON with
`ns` (one positive duration per remaining delta), `version` (the final
version), `digest` (unsigned decimal string from the final `read-all`
scan) and the applicable totals `processAllocatedBytes`,
`processAllocations`, `threadAllocatedBytes` or `threadAllocations`.
Java reports -1 if its thread byte counter is unavailable.

The Java driver also provides
`refresh-chain --out DIR --records M --steps N`. It creates a new store
with a snapshot at version 10000000000 and N forward deltas, including
warm-up. Equal-width version numbers avoid the Java prefix ambiguity.

### Serve mode (optional)

`serve` reads one command per stdin line as a JSON string array and answers
each with `{"ok":true}` or `{"ok":false,"error":"..."}` on stdout. The Java
driver uses it to avoid paying JVM startup per command.

## Adding an implementation

The Rust implementation is wired in this way; another follows the same
steps under its own name.

1. Write a driver for the protocol, mapping each command onto the public API
   the way an application would use it. Do not work around library defects in
   the driver; the suite should see them. A command the driver cannot do yet
   exits non-zero, and the checks that need it fail.
2. Run it: `go test ./parity -run TestParity -parity.impl 'rust=/path/to/driver'`.
   The implementation's name (`rust`) picks `known-gaps/rust.txt` and names
   the report.
3. Record what differs in `known-gaps/rust.txt`, with root causes, and burn it
   down. While a driver is a stub, every check is listed, one line per check
   (`*/consume/snapshots ...`), so that entries can be deleted one by one as
   they start to pass; the ratchet makes the suite fail until they are.
4. Measure it: `TestPerformance` and `TestPublicFakeData` take the same
   `-parity.impl` (see [Another implementation](#another-implementation)),
   with `known-gaps/rust-perf.txt` for `-parity.perf.enforce`. The
   implementation's sources live in a directory named after it (`rust/`),
   which the performance report's uncommitted-changes flag covers.
5. Continuous integration: `tools/ci/changed-areas.sh` gives the
   implementation's directory an area of its own, and `.github/workflows/ci.yml`
   builds and tests it, and runs the functional suite with its driver, when
   that directory or the shared parity suite changes. The license check
   (`go/internal/licensecheck`) covers its sources.

## Upstream behaviour worth knowing

Found while validating the suite against Java itself:

- `HollowProducer.restore` followed by a cycle fails Java's own integrity
  check when the restored state holds NaN floats or doubles. The mixed-chain
  checks therefore run a control (Java continuing its own chain) and report
  "not applicable" where the reference cannot do it.
- The write-side hash-key hasher cannot skip a null `string`/`bytes` field
  declared before the key field of a hash-keyed set or map element
  (`HollowWriteStateEnginePrimaryKeyHasher`), so the generator keeps those
  fields non-null.
- `Integer.MIN_VALUE` and `Long.MIN_VALUE` are the null sentinels: writing
  them stores null.
