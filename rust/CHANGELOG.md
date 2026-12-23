# Changelog

All notable changes to the Rust crates `hollow-native` and
`hollow-native-derive` are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the crates use
[semantic versioning](https://semver.org/spec/v2.0.0.html) with tags of the
form `rust/vX.Y.Z`. While the major version is 0, a minor release may change
the API; a patch release never does. The release policy is in
[RELEASING.md](https://github.com/shadow-technologies/hollow-native/blob/main/RELEASING.md).

## [Unreleased]

## [0.1.1] - 2026-12-23

This patch fixes consumer refresh and producer restore issues without
changing the public API. Requires Rust 1.85 or later. Verified against
[the pinned Java Hollow commit](https://github.com/Netflix/hollow/commit/b1410e64a0ff30031b4aa4961e31931cb852531e),
two commits after **Java Hollow 7.17.1**.

### Changed

Folding over hash index matches now reads up to four ordinals at a time.
Empty and single-match results take a shorter path.

### Fixed

- Serialize announcement lookups with refreshes and keep the loaded
  version when the watcher reports no announcement.
- Check up to 32 earlier snapshots when the nearest snapshot cannot
  reach a requested version. Count only successful states toward the
  snapshot interval and publish a snapshot on schema changes.
- Refuse producer restore after a delta skipped a new type or field.
- Keep default versions increasing within the process when the counter
  fills or the system clock moves backwards.
- Accept deltas with trailing unused ordinals after a record was added
  and removed within one cycle.
- Signal initial load as soon as a version is published, even if a
  success listener or metrics collector then panics.

## [0.1.0] - 2026-12-21

The first release of the Rust implementation of Hollow, a native port of
Netflix's Java Hollow: the crates `hollow-native` (the library) and
`hollow-native-derive` (`#[derive(Hollow)]`, released with it as a pair).
Producers and consumers written with them read and write the same blobs as
Java Hollow, and can be mixed with Java and Go ones.

Verified against **Java Hollow 7.17.1** and the
[pinned commit](https://github.com/Netflix/hollow/commit/b1410e64a0ff30031b4aa4961e31931cb852531e)
two commits later. The parity suite passes in
strict mode, with no known gap, consuming Java's data, producing data Java
consumes, and continuing each other's delta chains, through a driver that
uses the public API only. Requires Rust 1.85 or later (edition 2024). The
library uses nothing but the standard library and contains no `unsafe`
code; the optional feature `derive` adds the macro crate, which depends on
`syn`, `quote` and `proc-macro2` at compile time.

Java Hollow removed version holds in 7.17.1. Rust readers can still
retain a bundle and compare versions with `ReadState::changes_since`.

### Added

- **Producer** (`producer`, Java's `HollowProducer`): cycles that populate,
  publish, check integrity, validate and announce a state, rolling back to
  the last announced state when a stage fails; snapshots, deltas and
  reverse deltas (a snapshot every state, or every few); restoring at
  startup from a published version or a state already loaded. Like Java,
  restore rejects a field whose type or reference target changed under the
  same name (`write::Error::PriorState`). Give the new field a new name.
  The producer also supports listeners
  for every stage and metrics; version minters; blob stagers (files or
  memory) and the compression hook; shard counts chosen from a target size,
  pinned per type, or resharded between cycles. The incremental producer
  (`HollowProducer.Incremental`) is fed changes keyed by primary key, and
  compaction cycles fill the ordinal holes removed records leave.
- **Collection evolution**. After restore, the default integrity check
  rejects a changed element, key or value type or hash key (including
  field order) with `producer::Error::IncompatibleCollection` on the first
  publishing cycle, even for empty collections.
- **Validators** (`producer::validation`): the validator trait and the six
  validators Java ships (duplicate data detection, null primary key fields,
  minimum record count, record count variance, record count percent
  change, object modification), with Java's names, messages and details.
- **Consumer** (`consumer`, Java's `HollowConsumer`): loads a state and
  follows it by deltas, planning refreshes as Java does (forward and
  reverse deltas, double snapshots), with cancellable refreshes and a
  `Follower` that polls the announcement on a thread of its own. Each
  version is published as an immutable `Bundle` of its state and the values
  attached to it (typed views, indexes kept up to date across deltas), so
  that a request reads one consistent version without a lock; a
  `BundleReader` serves hot paths on many threads. Refresh listeners,
  metrics, type and field filters, and announcement watchers and blob
  retrievers, including a filesystem retriever that keeps a local copy of
  a remote store (Java's local blob store).
- **Read state** (`read`, `HollowReadStateEngine`): loads snapshots and
  applies deltas on several threads, sharing every type and shard a delta
  did not change; reads records generically, without allocating; finds
  elements and entries of sets and maps by hash key; computes Java's
  checksums (over the schemas two states share, leaving out the types and
  fields Java refuses to compare); reports the records changed between two
  states of a chain.
  Truncated or corrupt blobs, deltas from another state, and max ordinals
  above a limit (`ReadOptions::max_ordinal`) are errors, never panics.
- **Write state** (`write`, `HollowWriteStateEngine` and
  `HollowBlobWriter`): builds states from any number of threads, through
  the object mapper or record builders for data models known only at run
  time; writes snapshots, deltas and reverse deltas byte for byte the size
  of Java's, streamed with a bounded look-ahead; mutations for the
  incremental producer; compaction.
- **Typed layer** (`model` and `#[derive(Hollow)]`; Java's
  `HollowObjectMapper` and generated API): a struct or fieldless enum maps
  to Hollow types with Java's object mapper rules, and every option of
  Java's annotations has a counterpart. Values are added depth first and
  deterministically, and read in place through typed handles that allocate
  nothing; typed primary key, unique key and hash indexes return handles
  and attach to a consumer (`consumer.attach(movies.primary_key_index())`);
  `read_owned` reads a value back.
- **Struct generator** (`codegen`, Java's `HollowAPIGenerator`): schemas to
  Rust structs annotated for the derive, from a build script, that map back
  to exactly those schemas, for any valid data model.
- **Indexes** (`index`): unique key (Java's `HollowPrimaryKeyIndex`) and
  hash indexes (`HollowHashIndex`) over any read state; a unique key index
  follows deltas incrementally, as Java's does.
- **Inspection**. Compare independent states by primary key or content
  with `diff::objects` and `history::diff_objects`, retain a bounded set
  of versions with `history::History` and print records as text or JSON
  with `stringifier::object` and `stringifier::object_json`.
- **Schemas** (`schema`): schemas valid by construction, the schema
  language parser and printer, and the binary schema encoding.
- **Blobs** (`blob`): blob identities and headers, header tags, decoding
  errors, the `Compressor` trait, and the filesystem layout's announcement
  file, written durably.
- **Documentation**: the API documentation of both crates, with the Java
  counterpart of each module and type, and a Rust section of the
  documentation site (https://github.com/shadow-technologies/hollow-native/blob/main/docs/rust/index.md): install and first run, a
  walkthrough, modelling, producing, consuming, reading, indexing,
  validating, running in production (with measured advice on the memory
  allocator), testing, tools, the state engines, and migrating from Java.
  Its code samples are compiled and run by `cargo test`.

### Deliberate differences from Java

None changes the blobs. The full list, with the reason for each, is on
[Deliberate differences](https://github.com/shadow-technologies/hollow-native/blob/main/docs/compatibility/differences.md#rust); the
ones a migration meets first:

- States are immutable and shared through `Arc`: no ghost records, refresh
  lock or object longevity; a refresh publishes one bundle, for the
  version it ends on, and an attachment that cannot be built for a version
  is an error for that version alone.
- A failed cycle's blobs are withdrawn (`Publisher::withdraw`), unless
  announcing failed; `restore` fails unless the store reaches the version
  exactly; restoring from a read state loaded with a type filter that left
  something out is refused (`FilteredState`), since its next delta would
  corrupt unfiltered consumers.
- Null is `Option`; a null or mistyped key finds nothing rather than
  throwing; the typed primary key index reads the model's key.
- The object mapper refuses values Hollow would read back as something
  else (`i32::MIN`, `i64::MIN`, ...) instead of storing null, and adds
  hash sets and maps in a deterministic order.
- An incremental producer needs its data model registered before its
  first cycle.

### Not ported

See [Not ported](https://github.com/shadow-technologies/hollow-native/blob/main/docs/compatibility/not-ported.md#rust)
for alternatives to the command-line tools, traversal and field-match
queries, the partitioned ordinal map, the single producer enforcer,
vetoable listeners, an async API and a compression codec. Rust's inspection
APIs omit Java's custom match paths, diff statistics, compact historical
storage and Java-specific formatting options. Java's web UIs and format
adapters are out of scope.

[Unreleased]: https://github.com/shadow-technologies/hollow-native/compare/rust/v0.1.1...HEAD
[0.1.1]: https://github.com/shadow-technologies/hollow-native/compare/rust/v0.1.0...rust/v0.1.1
[0.1.0]: https://github.com/shadow-technologies/hollow-native/releases/tag/rust/v0.1.0
