# Status by area

This page gives the compatibility status of each implementation with Java
Hollow, area by area, with the parity suite checks behind each status. After
it you know which parts of an implementation you can rely on to behave as
Java does, and which are not compared.
{ .hn-lead }

[How compatibility is established](index.md) explains the suite. The status
values:

* <span class="hn-status" data-status="parity">parity</span> the suite's checks
  for the area pass in every scenario.
* <span class="hn-status" data-status="gap">gap</span> an acknowledged
  difference, listed with its root cause in the implementation's known-gaps
  file.
* <span class="hn-status" data-status="not-covered">not covered</span> the suite
  does not test the area, so nothing is claimed.

The live matrix is `parity/build/report/go.md` after `go test ./parity`, and
`parity/build/report/rust.md` after a run with the Rust driver
(`-parity.impl "rust=..."`, see the [parity suite's README](https://github.com/shadow-technologies/hollow-native/blob/main/parity/README.md)).

## Go

There are no gaps: [`parity/known-gaps/go.txt`](https://github.com/shadow-technologies/hollow-native/blob/main/parity/known-gaps/go.txt)
lists none, and the suite fails on any difference that is not listed there.

### Consuming Java-produced data

| Area | Status | Checks |
| --- | --- | --- |
| Loading snapshots (objects, lists, sets, maps; sharded; every field type, nulls and boundary values) | <span class="hn-status" data-status="parity">parity</span> | `consume/snapshots` |
| Applying deltas and reverse deltas, including resharded types and data model changes mid-chain | <span class="hn-status" data-status="parity">parity</span> | `consume/delta-chain`, `consume/reverse-chain`, `consume/round-trip` |
| Refusing a delta from another state, and truncated or corrupt blobs | <span class="hn-status" data-status="parity">parity</span> | `consume/reject-foreign-delta`, `consume/reject-corrupt` |
| Checksums (`HollowChecksum`) | <span class="hn-status" data-status="parity">parity</span> | `consume/checksum` |
| Consumer refresh: the same snapshot, delta and reverse-delta transitions as `HollowConsumer` | <span class="hn-status" data-status="parity">parity</span> | `consume/refresh` |
| Type and field filters, on load and across deltas | <span class="hn-status" data-status="parity">parity</span> | `consume/filter` |
| Primary key, unique key and hash indexes, on loaded and delta-applied states | <span class="hn-status" data-status="parity">parity</span> | `consume/query` |
| Lookup by hash key inside sets and maps (`findElement`, `findEntry`) | <span class="hn-status" data-status="parity">parity</span> | `consume/hash-key-lookup` |
| Generated typed API: every record and field read through generated accessors | <span class="hn-status" data-status="parity">parity</span> | `consume/generated-api` |

### Producing data for Java

| Area | Status | Checks |
| --- | --- | --- |
| Snapshots Java can load, holding exactly the records Java's hold (deduplicated) | <span class="hn-status" data-status="parity">parity</span> | `produce/snapshots-readable`, `produce/snapshots-equivalent` |
| Deltas and reverse deltas that satisfy Hollow's delta/snapshot integrity under Java | <span class="hn-status" data-status="parity">parity</span> | `produce/delta-chain`, `produce/reverse-chain` |
| Which blobs each cycle publishes (nothing for an unchanged cycle) | <span class="hn-status" data-status="parity">parity</span> | `produce/published-blobs` |
| Shard counts: pinned, producer-chosen, and resharded between cycles | <span class="hn-status" data-status="parity">parity</span> | `produce/shard-counts` |
| Restoring and publishing after a compatible change or an incompatible collection change | <span class="hn-status" data-status="parity">parity</span> | `produce/collection-schema` |
| Incremental producer (mutations by primary key), including after a data model change | <span class="hn-status" data-status="parity">parity</span> | `produce/incremental` |
| Object mapper: Go structs and the equivalent annotated Java classes publish the same schemas, data and blobs | <span class="hn-status" data-status="parity">parity</span> | `produce/object-mapper` |
| Restore and continue: Go continues a Java chain, Java continues a Go chain, including across a data model change | <span class="hn-status" data-status="parity">parity</span> | `mixed/impl-continues-reference`, `mixed/reference-continues-impl` |

Java's stock validators (duplicate data detection, record count variance,
record count percent change, minimum record count, null primary key field,
object modification) are ported in `go/producer/validation` and checked line
by line against the output of Java's own validators, in Go's tests rather
than in the parity suite.

### Not covered by the suite

| Area | Status | Notes |
| --- | --- | --- |
| Diff, history, stringifier and traversal tools; the code generation process itself | <span class="hn-status" data-status="not-covered">not covered</span> | Tested in Go only. Not on a live request path, so not compared against Java. |
| Blob compression | <span class="hn-status" data-status="not-covered">not covered</span> | Producer and consumer compressors are tested in Go only. |
| Strings holding unpaired UTF-16 surrogates | <span class="hn-status" data-status="not-covered">not covered</span> | Not representable in the scenario format. |

Behaviour that differs on purpose is listed on
[Deliberate differences](differences.md), and Java features without a Go
counterpart on [Not ported](not-ported.md).

## Rust

There are no gaps: [`parity/known-gaps/rust.txt`](https://github.com/shadow-technologies/hollow-native/blob/main/parity/known-gaps/rust.txt)
lists none, and the suite fails on any difference that is not listed there.
The Rust implementation runs the same checks as Go through its driver,
`rust/hollow-parity`, which uses the crate's public API only, as an
application would; the suite passes in strict mode, randomly generated data
models included, and on Netflix's public fake-data chain
([Test](../rust/testing.md#the-public-fake-data-set)). The crate is not yet
released.

### Consuming Java-produced data

| Area | Status | Checks |
| --- | --- | --- |
| Loading snapshots (objects, lists, sets, maps; sharded; every field type, nulls and boundary values) | <span class="hn-status" data-status="parity">parity</span> | `consume/snapshots` |
| Applying deltas and reverse deltas, including resharded types and data model changes mid-chain | <span class="hn-status" data-status="parity">parity</span> | `consume/delta-chain`, `consume/reverse-chain`, `consume/round-trip` |
| Refusing a delta from another state, and truncated or corrupt blobs | <span class="hn-status" data-status="parity">parity</span> | `consume/reject-foreign-delta`, `consume/reject-corrupt` |
| Checksums (`HollowChecksum`) | <span class="hn-status" data-status="parity">parity</span> | `consume/checksum` |
| Consumer refresh: the same snapshot, delta and reverse-delta transitions as `HollowConsumer` | <span class="hn-status" data-status="parity">parity</span> | `consume/refresh` |
| Type and field filters, on load and across deltas | <span class="hn-status" data-status="parity">parity</span> | `consume/filter` |
| Primary key, unique key and hash indexes, on loaded and delta-applied states | <span class="hn-status" data-status="parity">parity</span> | `consume/query` |
| Lookup by hash key inside sets and maps (`findElement`, `findEntry`) | <span class="hn-status" data-status="parity">parity</span> | `consume/hash-key-lookup` |
| Typed API: every record and field read through structs generated from the schemas by `codegen` and the derive's handles | <span class="hn-status" data-status="parity">parity</span> | `consume/generated-api` |

### Producing data for Java

| Area | Status | Checks |
| --- | --- | --- |
| Snapshots Java can load, holding exactly the records Java's hold (deduplicated) | <span class="hn-status" data-status="parity">parity</span> | `produce/snapshots-readable`, `produce/snapshots-equivalent` |
| Deltas and reverse deltas that satisfy Hollow's delta/snapshot integrity under Java | <span class="hn-status" data-status="parity">parity</span> | `produce/delta-chain`, `produce/reverse-chain` |
| Which blobs each cycle publishes (nothing for an unchanged cycle) | <span class="hn-status" data-status="parity">parity</span> | `produce/published-blobs` |
| Shard counts: pinned, producer-chosen, and resharded between cycles | <span class="hn-status" data-status="parity">parity</span> | `produce/shard-counts` |
| Restoring and publishing after a compatible change or an incompatible collection change | <span class="hn-status" data-status="parity">parity</span> | `produce/collection-schema` |
| Incremental producer (mutations by primary key), including after a data model change | <span class="hn-status" data-status="parity">parity</span> | `produce/incremental` |
| Object mapper: Rust types with `#[derive(Hollow)]` and the equivalent annotated Java classes publish the same schemas, data and blobs | <span class="hn-status" data-status="parity">parity</span> | `produce/object-mapper` |
| Restore and continue: Rust continues a Java chain, Java continues a Rust chain, including across a data model change | <span class="hn-status" data-status="parity">parity</span> | `mixed/impl-continues-reference`, `mixed/reference-continues-impl` |

Java's stock validators are ported in `producer::validation` and checked
against the output of Java's own validators (names, messages and details)
in the crate's tests rather than in the parity suite.

### Not covered by the suite

| Area | Status | Notes |
| --- | --- | --- |
| Diff, history and stringification | <span class="hn-status" data-status="not-covered">not covered</span> | Rust tests cover these [inspection tools](../rust/tools.md). The suite does not compare their output with Java. |
| The struct generator (`codegen`) as a process | <span class="hn-status" data-status="not-covered">not covered</span> | Its output is what `consume/generated-api` reads; the generator itself is tested in Rust only, on the repository's data models and random ones. |
| Validators, listeners, metrics, compaction, the follower | <span class="hn-status" data-status="not-covered">not covered</span> | Tested in Rust only; the validators against Java's recorded output. |
| Blob compression | <span class="hn-status" data-status="not-covered">not covered</span> | The crate ships the `Compressor` trait and no codec; tested in Rust only. |
| Strings holding unpaired UTF-16 surrogates | <span class="hn-status" data-status="not-covered">not covered</span> | Not representable in the scenario format. |

Behaviour that differs on purpose is listed on
[Deliberate differences](differences.md#rust), and Java features without a
Rust counterpart on [Not ported](not-ported.md#rust).
