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

## Go

| Area | Difference from Java | Documented in |
| --- | --- | --- |
| Read states | Immutable: a delta builds new states for the types it changes, and a state once handed out never changes. There are no ghost records, no refresh lock, and no object longevity configuration. | [Records, ordinals and deduplication](../concepts/records-and-ordinals.md#reading-a-removed-record), [Consume](../go/consume.md#consistent-reads) |
| Producer | When the publisher can remove blobs, a failed cycle's blobs are withdrawn (unless announcing failed). Java leaves them in the store. | [Produce](../go/produce.md#rolling-back) |
| Producer | `Restore` fails when the blob store does not reach the requested version; Java restores the nearest version below it. | [Produce](../go/produce.md#restoring-at-startup) |
| Incremental producer | New records are added in the order their keys were first changed, so ordinals do not depend on scheduling. | [Produce](../go/produce.md#the-incremental-producer) |
| Consumer | A consumer with no state loads its first snapshot even when double snapshots are disallowed; Java's stays empty. | [Consume](../go/consume.md#double-snapshots) |
| Consumer | A delta from version N must be named for exactly N in the filesystem layout; Java's prefix match lets `delta-1` match `delta-10-11`. When several deltas start at one version, the retriever takes the one that leads furthest towards the requested version; Java's takes whichever the directory lists first. | [Blob store and announcements](../concepts/blob-store.md#several-deltas-from-one-version) |
| Consumer | A version hold can hold only the current version, a version already held, or one it refreshes to, and keeps the old copy of each type changed since. Java also keeps the versions passed through, as removed records. | [Consume](../go/consume.md#version-holds) |
| Indexes | A `nil` or mistyped key finds nothing rather than throwing. Each duplicate key is reported once, with its true count. Delta updates of unique key indexes are on by default. Indexes that follow a consumer also follow double snapshots. | [Indexes and queries](../concepts/indexes.md#nulls), [Index and query](../go/index-and-query.md#keeping-an-index-up-to-date) |
| Generated API | Getters return `(value, ok)` and have no `get` prefix by default; one API value reads one immutable version, and a binding hands out the current one. | [Read data](../go/read-data.md#the-generated-api) |
| Struct mapping | The minimum `int32` and `int64` values are refused, where Java's object mapper stores them as null silently. A NaN `float32` or `float64` is stored as NaN, and the minimum `int16`, `int8` and `uint16` values as themselves, where Java's mapper stores null. | [Model your data](../go/model-data.md#values-are-stored-unchanged-or-refused) |

Field filters behave as in Java, including one surprising rule: excluding a
field of a type that stays loaded does not remove the field
([Filtering](../concepts/filtering.md#excluded-fields-stay-in-the-schema)).
That is not a difference.

## Rust

The Rust implementation is [planned](../rust/index.md).
