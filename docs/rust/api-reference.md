# API reference

The API reference of the Rust implementation is its crate documentation,
written with rustdoc. This page explains how to read it, lists every module
with its role, and maps each Hollow term to the Rust type that represents
it. After it you can find the documentation of any item these pages mention.
{ .hn-lead }

## Reading the crate documentation

From the crate's first release on, its documentation is on docs.rs, at
`https://docs.rs/hollow-native`; API links on this site, such as
[`ReadState`][hollow_native::read::ReadState], point there. Until then, and
for any version you have checked out, build it from the `rust` directory of
a clone, with the derive macro included, and open it in a browser:

```bash
cargo doc -p hollow-native --features derive --no-deps --open
```

In a project that depends on the crate, `cargo doc --open` documents it
with the project's other dependencies. The crate page gives a map of the
modules with their Java counterparts and a first example; each module's
page opens with the Hollow concepts it implements, its threading and errors,
and a "Coming from Java" table; every public item is documented, and the
examples in the documentation run as tests. The derive's attributes are
documented with the [`model`][hollow_native::model] module, and the macro
itself is [`hollow_native::Hollow`][hollow_native::Hollow]. The crate's
`examples` directory (`rust/hollow-native/examples`) holds complete
programs: `cargo run --example derive_movie --features derive -- DIR`.

## Modules

<div class="hn-mapping" markdown>

| Java | Rust module | Role |
| --- | --- | --- |
| `HollowProducer` | [`producer`][hollow_native::producer] | Producer cycles, the incremental producer, publishers, announcers, stagers, listeners, metrics. |
| `com.netflix.hollow.api.producer.validation` | [`producer::validation`][hollow_native::producer::validation] | The validator trait, its results, and the validators Java's producer ships. |
| `HollowConsumer` | [`consumer`][hollow_native::consumer] | The consumer, bundles and attachments, blob retrievers, announcement watchers, the follower, refresh listeners. |
| `HollowObjectMapper`, `HollowAPI`, typed indexes | [`model`][hollow_native::model] | The typed layer the derive implements: models, views, handles, typed indexes, `SetOf` and `MapOf`. |
| `HollowAPIGenerator` | [`codegen`][hollow_native::codegen] | Rust structs for the derive, generated from schemas at build time. |
| `HollowWriteStateEngine`, `HollowBlobWriter`, `HollowObjectWriteRecord` | [`write`][hollow_native::write] | Write states, writers and record builders, mutations, compaction, blob writing. |
| `HollowReadStateEngine`, `HollowBlobReader`, `TypeFilter`, `HollowChecksum` | [`read`][hollow_native::read] | Read states, blob reading and delta application, the generic API, hash key lookups, filters, checksums, changes between states. |
| `HollowSchema`, `HollowSchemaParser` | [`schema`][hollow_native::schema] | Schemas, the schema language and their binary form. |
| `HollowPrimaryKeyIndex`, `HollowHashIndex` | [`index`][hollow_native::index] | Indexes over any read state. |
| `HollowDiff` | [`diff`][hollow_native::diff] | Compare objects across independent states. |
| `HollowHistory` | [`history`][hollow_native::history] | Keep a bounded number of states and compare a type across versions. |
| `HollowRecordStringifier`, `HollowRecordJsonStringifier` | [`stringifier`][hollow_native::stringifier] | Print a record and its references. |
| `HollowBlobHeader`, `BlobCompressor`, the filesystem layout | [`blob`][hollow_native::blob] | Blob identities and headers, decoding errors, compression, the announcement file, header tags. |

</div>

The crates `hollow-native-derive` (the macro, re-exported by the `derive`
feature) and the unpublished `hollow-parity` (the parity suite's driver)
and `hollow-docsite` (the samples of this site) complete the workspace;
applications depend on `hollow-native` alone.

## Hollow terms and their Rust types

The [Glossary](../reference/glossary.md) defines each term; this table gives
the Rust type or function behind it.

| Term | Rust |
| --- | --- |
| Announcement watcher | [`consumer::AnnouncementWatcher`][hollow_native::consumer::AnnouncementWatcher] |
| Announcer | [`producer::Announcer`][hollow_native::producer::Announcer] |
| Attachment (no Java term) | [`consumer::Attachment`][hollow_native::consumer::Attachment], [`consumer::Attach`][hollow_native::consumer::Attach]; a typed index's is a [`model::AttachIndex`][hollow_native::model::AttachIndex] |
| Blob | [`blob::Blob`][hollow_native::blob::Blob] (its identity), [`producer::StagedBlob`][hollow_native::producer::StagedBlob] (its bytes, published) |
| Blob retriever | [`consumer::BlobRetriever`][hollow_native::consumer::BlobRetriever] |
| Bundle (no Java term) | [`consumer::Bundle`][hollow_native::consumer::Bundle] |
| Consumer | [`consumer::Consumer`][hollow_native::consumer::Consumer] |
| Cycle | [`Producer::run_cycle`][hollow_native::producer::Producer::run_cycle], [`producer::Cycle`][hollow_native::producer::Cycle] |
| Data model | `&[`[`Schema`][hollow_native::schema::Schema]`]`, from [`Model::schemas`][hollow_native::model::Model::schemas] or [`schema::parse_all`][hollow_native::schema::parse_all] |
| Double snapshot | [`consumer::DoubleSnapshotConfig`][hollow_native::consumer::DoubleSnapshotConfig] |
| Filter | [`read::TypeFilter`][hollow_native::read::TypeFilter] |
| Flat record | internal; [`write::Mutations`][hollow_native::write::Mutations] carries them |
| Generated API | the handles `#[derive(Hollow)]` generates, read through a [`model::View`][hollow_native::model::View]; [`codegen`][hollow_native::codegen] generates the structs from schemas |
| Hash index | [`index::HashIndex`][hollow_native::index::HashIndex], [`model::HashIndex`][hollow_native::model::HashIndex] |
| Hash key | [`SetRecord::find`][hollow_native::read::SetRecord::find], [`MapRecord::find`][hollow_native::read::MapRecord::find], `SetRef::find`, `MapRef::find` |
| Header tags | [`blob::header_tags`][hollow_native::blob::header_tags], `ReadState::header_tags` |
| Incremental producer | [`producer::IncrementalProducer`][hollow_native::producer::IncrementalProducer] |
| Metrics | [`producer::Metrics`][hollow_native::producer::Metrics], [`consumer::Metrics`][hollow_native::consumer::Metrics] |
| Ordinal | [`read::Ordinal`][hollow_native::read::Ordinal] (`u32`); populated ordinals are an [`OrdinalSet`][hollow_native::read::OrdinalSet] |
| Primary key index | [`index::UniqueKeyIndex::primary_key`][hollow_native::index::UniqueKeyIndex::primary_key], [`model::PrimaryKeyIndex`][hollow_native::model::PrimaryKeyIndex] |
| Producer | [`producer::Producer`][hollow_native::producer::Producer] |
| Publisher | [`producer::Publisher`][hollow_native::producer::Publisher] |
| Read state engine | [`read::ReadState`][hollow_native::read::ReadState] |
| Refresh listener | [`consumer::RefreshListener`][hollow_native::consumer::RefreshListener] |
| Schema | [`schema::Schema`][hollow_native::schema::Schema] |
| Unique key index | [`index::UniqueKeyIndex`][hollow_native::index::UniqueKeyIndex], [`model::UniqueIndex`][hollow_native::model::UniqueIndex] |
| Validator | [`producer::validation::Validator`][hollow_native::producer::validation::Validator] |
| Version hold | an `Arc<`[`Bundle`][hollow_native::consumer::Bundle]`>` kept |
| Write state engine | [`write::WriteState`][hollow_native::write::WriteState] |
