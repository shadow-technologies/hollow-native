# How compatibility is established

Every implementation in this repository reads and writes the same blobs as
Java Hollow. That is not a claim made by reading code; it is what a test
suite, the *parity suite*, measures on every change. This page explains what
the suite runs, what it compares, how a difference is handled, and what it
does not cover. After it you know what "parity" means on the other pages of
this section, and how much weight to give it.
{ .hn-lead }

## Summary by implementation

| Implementation | Functional parity | Performance against Java | Details |
| --- | --- | --- | --- |
| Go | <span class="hn-status" data-status="parity">parity</span> no open difference | at or below Java on every measured metric | [Status by area](status.md), [Measured performance](performance.md) |
| Rust | <span class="hn-status" data-status="parity">parity</span> no open difference (not yet released) | at or below Java on every metric of the provisional recorded run | [Status by area](status.md#rust), [Measured performance](performance.md#rust) |

## The reference

The reference is Java Hollow 7.17.0, included in this repository as the git
submodule `third_party/hollow-java` at a pinned commit
([Reference baseline](reference-baseline.md)). Every fixture and comparison
uses that version; upgrading it means regenerating the fixtures and updating
these pages in the same change. [Version compatibility](versions.md) shows
which Java Hollow release each release of an implementation was verified
against.

## What the suite runs

The suite is language-neutral. Each implementation supplies a small *driver*
program that can produce blobs from a scenario, read blobs and dump what it
sees, run index queries, and run benchmarks. The orchestrator runs the Java
driver and the driver under test over the same scenarios and compares what
they wrote. The scenarios cover:

* every field type, with nulls and boundary values;
* references, lists, sets and maps, with and without hash keys;
* sharded types, producer-chosen shard counts and resharding between cycles;
* a data model that grows or shrinks half way through a delta chain;
* incremental cycles;
* hand-written edge cases (duplicate records, null sentinels, types that stay
  empty);
* randomly generated data models.

Record insertion order is shuffled every cycle, because a producer must not
depend on it.

## What it compares

For every scenario and every version of every chain, the suite checks that:

* the implementation loads everything Java produces, through snapshots, deltas
  and reverse deltas, and sees the same records;
* Java loads everything the implementation produces and sees what the
  implementation sees;
* both publish the same blobs for the same cycles, with the same shard counts;
* each can restore a state the other produced and continue its delta chain;
* indexes, hash key lookups, checksums, filters, consumer refresh plans and
  the generated API give the same answers;
* both refuse a delta from another state, and corrupt or truncated blobs;
* a data model defined as annotated Java classes and as the implementation's
  native types publishes the same schemas, data and blobs through the two
  object mappers.

The [Status by area](status.md) page names the check behind each area. The
[parity suite's README](https://github.com/shadow-technologies/hollow-native/blob/main/parity/README.md)
lists every check, the driver protocol, and how to run the suite.

## Differences are a ratchet

Any difference fails the suite unless it is listed, with its root cause, in
the implementation's known-gaps file
([`parity/known-gaps/go.txt`](https://github.com/shadow-technologies/hollow-native/blob/main/parity/known-gaps/go.txt)
for Go, `rust.txt` for Rust). The suite also fails when every check an entry
covers passes, so the entry must then be deleted. An implementation has
functional parity when its file is empty, which Go's and Rust's are.

The suite checks itself too: run with Java as the implementation under test,
it must find no difference, or a check rather than an implementation is
wrong.

Behaviour that differs from Java on purpose is not a gap: it is a choice,
documented on [Deliberate differences](differences.md), in areas the suite
does not compare or in error handling that Java leaves to exceptions.

## Performance

The same suite runs each workload, loading, applying deltas, reading,
indexing and producing, in fresh processes of each implementation on
identical inputs, and compares memory, CPU, disk and latency.
[Measured performance](performance.md) gives the results and how to read
them.

## What the suite does not cover

* Tools that are not on a request path: the diff, history, stringifier and
  traversal tools, and the code generation process itself. They are tested
  in each implementation only.
* Strings holding unpaired UTF-16 surrogates, which the scenario format
  cannot represent.
* Blob compression, which the scenarios do not use.
* Features not ported ([Not ported](not-ported.md)).

## Running it

From the `go` directory, with a JDK and the submodule initialized:

```bash
go test ./parity -run TestParity
```

For Rust, build the driver once from the `rust` directory
(`cargo build --release -p hollow-parity`), then name it from `go`:

```bash
go test ./parity -run TestParity -parity.impl "rust=$PWD/../rust/target/release/hollow-parity"
```

Without a JDK or the submodule, the suite skips. Continuous integration runs
it on every change with `HOLLOW_PARITY_REQUIRE_JAVA=1`, which turns a skip
into a failure. The live matrix is written to `parity/build/report/go.md`
(`rust.md` for Rust).
Netflix's public fake data set, a chain Java published with snapshots of
about 170 MB and about a hundred deltas, can be compared too
([Test](../go/testing.md#the-public-fake-data-set) in Go,
[Test](../rust/testing.md#the-public-fake-data-set) in Rust).
