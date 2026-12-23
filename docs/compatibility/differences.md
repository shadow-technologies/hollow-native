# Deliberate differences

An implementation can read and write the same blobs as Java Hollow and still
behave differently around them: in error handling, in what a consumer keeps
in memory, in choices Java leaves to chance. This page lists every such
difference that is a choice rather than a gap, per implementation, with the
page that documents it. After it you know what to expect when you move code
from Java, or run Java and another implementation side by side.
{ .hn-lead }

None of these changes the blobs: data written by either side reads the same
on the other ([How compatibility is established](index.md)). On the
implementation's own pages, each difference is marked with a box like this:

!!! differs "Differs from Java"
    A short statement of the difference, where it applies.

## Safeguards shared by Go and Rust

* The [default version minters](../concepts/states-and-deltas.md#states-and-versions)
  advance the timestamp if the three-digit counter fills or the clock goes
  backwards. Java wraps its counter.
* When the newest eligible snapshot leads to a dead end, a consumer can
  check up to 32 older snapshots for a path to a specific version. Java
  plans from the nearest snapshot only.
* A successful state with a changed schema always gets a snapshot. See
  [Go snapshot scheduling](../go/produce.md#snapshots-between-deltas)
  and [Rust snapshot scheduling](../rust/produce.md#snapshots-between-deltas).
* A producer refuses to restore a state that skipped a type or field
  during a snapshot or delta. Java accepts partial states, which can
  cause consumers to disagree on the records at a given version.

## Go

| Area | Difference from Java | Documented in |
| --- | --- | --- |
| Read states | Immutable: a delta builds new states for the types it changes, and a state once handed out never changes. There are no ghost records, no refresh lock, and no object longevity configuration. | [Records, ordinals and deduplication](../concepts/records-and-ordinals.md#reading-a-removed-record), [Consume](../go/consume.md#consistent-reads) |
| Producer | When the publisher can remove blobs, a failed cycle's blobs are withdrawn (unless announcing failed). Java leaves them in the store. | [Produce](../go/produce.md#rolling-back) |
| Producer | `Restore` fails when the blob store does not reach the requested version; Java restores the nearest version below it. | [Produce](../go/produce.md#restoring-at-startup) |
| Incremental producer | New records are added in the order their keys were first changed, so ordinals do not depend on scheduling. | [Produce](../go/produce.md#the-incremental-producer) |
| Consumer | A consumer with no state loads its first snapshot even when double snapshots are disallowed; Java's stays empty. | [Consume](../go/consume.md#double-snapshots) |
| Consumer | A delta from version N must be named for exactly N in the filesystem layout; Java's prefix match lets `delta-1` match `delta-10-11`. When several deltas start at one version, the retriever takes the one that leads furthest towards the requested version; Java's takes whichever the directory lists first. | [Blob store and announcements](../concepts/blob-store.md#several-deltas-from-one-version) |
| Consumer | A version hold can hold only the current version, a version already held, or one it refreshes to, and keeps the old copy of each type changed since. Java removed version holds in 7.17.1. | [Consume](../go/consume.md#version-holds) |
| Indexes | A `nil` or mistyped key finds nothing rather than throwing. Each duplicate key is reported once, with its true count. Delta updates of unique key indexes are on by default. Indexes that follow a consumer also follow double snapshots. | [Indexes and queries](../concepts/indexes.md#nulls), [Index and query](../go/index-and-query.md#keeping-an-index-up-to-date) |
| Validators | The keys a failed null primary key check, or a failed incremental duplicate check, lists come in the iteration order of Java's `HashMap`, except where it cannot be reproduced: a bucket of nine keys or more in a table of 64 or more (a tree in Java), and keys with a `bytes` field, which Java hashes by identity. The set of keys listed may then differ when more than ten are found. | [Validate](../go/validate.md#the-shipped-validators) |
| Checksums | `checksum.ForEngineWithCommonSchemas` omits incompatible types and fields where Java throws. This includes changes to a type's kind, a collection's schema, a field's type or a reference's target. The producer's integrity check separately rejects changes to a shared collection's schema, as Java does. | [Tools](../go/tools.md#checksums) |
| Generated API | Getters return `(value, ok)` and have no `get` prefix by default; one API value reads one immutable version, and a binding hands out the current one. | [Read data](../go/read-data.md#the-generated-api) |
| Struct mapping | The minimum `int32` and `int64` values are refused, where Java's object mapper stores them as null silently. A NaN `float32` or `float64` is stored as NaN, and the minimum `int16`, `int8` and `uint16` values as themselves, where Java's mapper stores null. | [Model your data](../go/model-data.md#values-are-stored-unchanged-or-refused) |

Field filters behave as in Java, including one surprising rule: excluding a
field of a type that stays loaded does not remove the field
([Filtering](../concepts/filtering.md#excluded-fields-stay-in-the-schema)).
That is not a difference.

## Rust

| Area | Difference from Java | Documented in |
| --- | --- | --- |
| Read states | Immutable: a delta builds a new state, sharing the types and shards it did not change, and a state once handed out never changes. There are no ghost records, no refresh lock, and no object longevity configuration. A delta that fails to apply leaves nothing half applied. | [Records, ordinals and deduplication](../concepts/records-and-ordinals.md#reading-a-removed-record), [Use the state engines](../rust/state-engines.md#state-engines) |
| Consumer | Each refresh publishes one immutable bundle, for the version it ends on, with every attached index and view built for that version before readers see it: readers never see the versions in between, and attachments are built once per refresh rather than updated per delta. | [Consume](../rust/consume.md#refreshing) |
| Consumer | When building an attachment (an index, a view) fails for a version, the version is published anyway, and the error is that attachment's result for that version alone; the next version builds it from scratch. | [Consume](../rust/consume.md#attachments) |
| Consumer | A consumer with no state loads its first snapshot even when double snapshots are disallowed; Java's stays empty. | [Consume](../rust/consume.md#double-snapshots) |
| Consumer | The delta lookups of a retriever also receive the requested version, and choose among several deltas from one version the one that leads furthest towards it (`choose_delta`); a delta from version N must be named for exactly N in the filesystem layout. Java's takes whichever the directory lists first, with a prefix match. | [Run in production](../rust/production.md#the-retriever), [Blob store and announcements](../concepts/blob-store.md#several-deltas-from-one-version) |
| Consumer | Announcement watchers only answer; a `Follower` polls them. Java's watchers push to the consumers they serve. | [Run in production](../rust/production.md#the-announcement-watcher) |
| Consumer | Retaining a bundle keeps its version readable across refreshes. Java removed version holds in 7.17.1. | [Consume](../rust/consume.md#version-holds) |
| Producer | A failed cycle's blobs are withdrawn through `Publisher::withdraw` (unless announcing failed). Java leaves them in the store. | [Produce](../rust/produce.md#rolling-back) |
| Producer | `restore` fails when the blob store does not reach the requested version exactly; Java restores the nearest version below it. | [Produce](../rust/produce.md#restoring-at-startup) |
| Producer | A listener that panics propagates out of the cycle, leaving the producer consistent with what it published; Java logs a listener's exception and goes on. | [Produce](../rust/produce.md#listeners) |
| Incremental producer | Records are added in the order their keys were first changed, so ordinals do not depend on scheduling. The data model must be registered before the cycle that changes its types (`initialize_data_model_for`); Java's object mapper registers types as it meets them. | [Produce](../rust/produce.md#the-incremental-producer) |
| Validators | The keys a failed null primary key check, or a failed incremental duplicate check, lists come in the iteration order of Java's `HashMap`, except where it cannot be reproduced: a bucket of eight keys or more in a table of 64 or more (a tree in Java), and keys with a `bytes` field, which Java hashes by identity. The set of keys listed may then differ when more than ten are found. | [Validate](../rust/validate.md#the-shipped-validators) |
| Indexes | A null, mistyped or wrong-arity key finds nothing rather than throwing (`check_key` says why). Each duplicate key is reported once, with its count. Attached indexes follow every version, deltas and double snapshots alike. | [Indexes and queries](../concepts/indexes.md#nulls), [Index and query](../rust/index-and-query.md#nulls-and-mismatched-keys) |
| Typed indexes | A typed primary key index indexes the key the model declares, whatever key the data's schema declares, as Java's generated index fixes its field paths when it is generated. A state whose type lacks a key field of the model, or holds it with another type than the model's, is refused (`index::Error::InvalidFieldPath`), and an attached index is then missing from that version's bundle alone. Java's index throws when a key field is not found, and does not compare the field's type with the generated API's. | [Index and query](../rust/index-and-query.md#when-the-model-and-the-data-disagree) |
| Typed API | Getters return `Option` and have no `get` prefix; the typed API is derived from Rust types (or from structs generated from schemas) rather than generated as classes, and a handle cannot outlive the version it reads. Each getter has its field's visibility, so a private field's getter is private to its module; Java's generated getters are all public. | [Read data](../rust/read-data.md#the-typed-api), [Model your data](../rust/model-data.md#visibility) |
| Object mapper | `i32::MIN` and `i64::MIN`, a `u64` above `i64::MAX` and sub-millisecond times are refused, where Java's mapper stores the first two as null silently. A NaN `f32` or `f64` is stored as NaN, and `i16::MIN`, `i8::MIN` and `0u16` as themselves, where Java's mapper stores null. | [Model your data](../rust/model-data.md#values-are-stored-unchanged-or-refused) |
| Object mapper | A `HashSet` or `HashMap` is added in the order of its elements sorted by `Ord`, so the same values give the same blobs; Java's mapper follows hash table iteration order. A `SetOf` given equal elements stores them once. | [Model your data](../rust/model-data.md#lists-sets-and-maps) |
| Max ordinals | The read side refuses, as a decoding error, a type whose max ordinal is above a limit: by default the most records Java's ordinal maps hold (2^29 - 1, or 2^31 - 1 with the partitioned ordinal map's header tag), and `ReadOptions::max_ordinal` sets another, since a state's memory grows with its max ordinals. Java has no such setting. | [Run in production](../rust/production.md#other-settings) |
| Hash keys | A set or map hash key that does not resolve in the state read (a filter left out a field it reads) is left unbound, as one crossing a type left out is: lookups by key find nothing and `contains` scans. Java's reader throws when loading the snapshot. | [Index and query](../rust/index-and-query.md#hash-key-lookups) |
| Checksums | `checksum_with_common_schemas` omits incompatible types and fields where Java throws. This includes changes to a type's kind, a collection's schema, a field's type or a reference's target. The producer's integrity check separately rejects changes to a shared collection's schema, as Java does. | [Tools](../rust/tools.md#checksums) |

Records added through `Producer::write_state()` outside a cycle are
discarded when the next cycle starts, so that a version holds only what its
cycle added ([Running cycles](../rust/produce.md#running-cycles)). What
Java's producer does with such records could not be established, so this
is not listed as a difference.
