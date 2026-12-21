# Hollow for Rust

The Rust implementation of Hollow is a crate, `hollow-native`, that uses
nothing but the Rust standard library and contains no `unsafe` code. It
produces and consumes the same blobs as Java Hollow. This page gives its
status, its modules and their Java counterparts, and the pages of this
section. After it you know whether it covers what you need and where to
start.
{ .hn-lead }

New to Hollow? Read [What Hollow is](../concepts/index.md) first; the pages
of this section link to the concepts as they use them.

## Status

| | |
| --- | --- |
| Crate | `hollow-native`, with the optional derive macro crate `hollow-native-derive` |
| Release | <span class="hn-status" data-status="alpha">alpha</span> [crates.io](https://crates.io/crates/hollow-native) · [Version compatibility](../compatibility/versions.md). While the major version is 0, minor releases may change the API. Patch releases preserve it. |
| Requires | Rust 1.85 or later (edition 2024); no dependencies (the `derive` feature adds the macro crate, which uses `syn`, `quote` and `proc-macro2` at compile time) |
| Compatibility with the [Java reference](../compatibility/reference-baseline.md) | <span class="hn-status" data-status="parity">parity</span> The parity suite finds no difference; see [Status by area](../compatibility/status.md). |
| Performance against Java | [Measured performance](../compatibility/performance.md#rust). |

The crate covers the core of Java Hollow: the producer and the incremental
producer, the consumer, the read and write states, indexes, the object
mapper and a typed read API (derived from Rust types, or generated from
schema text), the validators Java ships, filters and checksums.
[Inspection tools](tools.md) compare states, keep recent versions and
print records. There are no command-line tools or dedicated traversal
API yet. Java's web UIs and format adapters are out of scope.
[Not ported](../compatibility/not-ported.md#rust) lists what is missing, and
each page here says what to use instead where a Java feature has no Rust
counterpart.

The API is its own design rather than a translation of Java's: a state is
an immutable value shared through `Arc`, a consumer publishes each version
as a *bundle* of the state and the values attached to it (indexes, typed
views), the object mapper and the typed read API come from
`#[derive(Hollow)]`, and every read returns an `Option` for Hollow's null.
[Migrate from Java](from-java.md) maps Java's API to it.

## Modules

<div class="hn-mapping" markdown>

| Java | Rust module | Role |
| --- | --- | --- |
| `HollowProducer` | [`producer`][hollow_native::producer] | Runs cycles; publishes and announces states. |
| Producer validators | [`producer::validation`][hollow_native::producer::validation] | The validators Java's producer ships. |
| `HollowConsumer` | [`consumer`][hollow_native::consumer] | Loads and follows published states; attaches indexes and views to each version. |
| `HollowObjectMapper`, the generated API, typed indexes | [`model`][hollow_native::model], `#[derive(Hollow)]` | Maps Rust types to Hollow types; typed handles and indexes. |
| `HollowAPIGenerator` | [`codegen`][hollow_native::codegen] | Generates Rust structs for the derive from schema text. |
| `HollowWriteStateEngine`, `HollowBlobWriter` | [`write`][hollow_native::write] | Builds states and writes blobs; incremental mutations; compaction. |
| `HollowReadStateEngine`, `HollowBlobReader`, `HollowChecksum`, `TypeFilter` | [`read`][hollow_native::read] | Loads blobs and reads records generically; filters; checksums; changes between states. |
| `HollowSchema`, `HollowSchemaParser` | [`schema`][hollow_native::schema] | Schemas and the schema language. |
| `HollowPrimaryKeyIndex`, `HollowHashIndex` | [`index`][hollow_native::index] | Indexes over any read state. |
| `HollowDiff` | [`diff`][hollow_native::diff] | Compare objects across independent states. |
| `HollowHistory` | [`history`][hollow_native::history] | Keep a bounded number of states and compare a type across versions. |
| `HollowRecordStringifier`, `HollowRecordJsonStringifier` | [`stringifier`][hollow_native::stringifier] | Print a record and its references. |
| Blob headers, compression, the filesystem layout | [`blob`][hollow_native::blob] | What producers and consumers share about blobs. |

</div>

The derive macro is behind the feature `derive`, off by default:
`hollow_native::Hollow` is the macro of the crate `hollow-native-derive`.
[API reference](api-reference.md) explains how to read the documentation of
each module.

## The pages of this section

| Page | After it you can |
| --- | --- |
| [Install and first run](get-started.md) | Add the crate and run a producer and a consumer in one program. |
| [Walkthrough](walkthrough.md) | Build the life of a data set step by step: model, publish, generate structs, consume, follow deltas, index, restore. |
| [Model your data](model-data.md) | Declare a data model as Rust types or schema text, and predict its schemas. |
| [Produce](produce.md) | Configure a producer, run cycles, restore, roll back and compact. |
| [Add records](add-records.md) | Get data into a cycle: Rust values, several threads, other formats, mutations, the low-level write API. |
| [Consume](consume.md) | Configure a consumer, attach indexes and views, follow refreshes, read consistently, filter types. |
| [Read data](read-data.md) | Read records through typed handles or the generic API. |
| [Index and query](index-and-query.md) | Look records up by key, by hash index, inside sets and maps, or by scanning. |
| [Validate](validate.md) | Stop a bad state from being announced. |
| [Run in production](production.md) | Connect producers and consumers to your storage, pin consumers, alert, size, and choose an allocator. |
| [Test](testing.md) | Test code that reads Hollow data. |
| [Tools](tools.md) | Inspect and check data from Rust. |
| [Use the state engines](state-engines.md) | Work with snapshots and deltas below the producer and consumer. |
| [Migrate from Java](from-java.md) | Translate Java Hollow code to Rust. |
| [API reference](api-reference.md) | Find the module and type behind each Hollow term. |

Every Rust sample in this section is code that `cargo test` compiles and
runs, in the crate `rust/hollow-docsite` of the repository, and every output
shown is what it printed ([About these docs](../project/about-these-docs.md#code-samples-are-tested)).
