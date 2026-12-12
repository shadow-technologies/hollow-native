# Glossary

The Hollow terms this site uses, each with the page that explains it. The
terms are the same in every implementation; the API reference gives the
type behind each, [in Go](../go/api-reference.md#hollow-terms-and-their-go-types)
and [in Rust](../rust/api-reference.md#hollow-terms-and-their-rust-types).
{ .hn-lead }

## Adjacent states

Two states connected by a single delta.

## Announce

To make a published version known to consumers, after its blobs are
published and it has passed validation. A producer announces through an
*announcer*; consumers learn of it through an *announcement watcher*. See
[Blob store and announcements](../concepts/blob-store.md#announcing-a-version).

## Announcement watcher

The consumer-side component that reports the announced version and triggers
a refresh when it changes.

## Blob

A file a producer publishes and a consumer reads: a snapshot, a delta, a
reverse delta, or a header. See
[States, snapshots and deltas](../concepts/states-and-deltas.md#blobs).

## Blob retriever

The consumer-side component that finds blobs in the blob store and reads
them.

## Blob store

Where a producer publishes blobs and consumers retrieve them: a directory, an
object store, any storage that can hold named files. See
[Blob store and announcements](../concepts/blob-store.md).

## Boxed type

A type with a single field that holds a referenced scalar value, such as
`String { string value; }` or `Integer { int value; }`. See
[Data model and schemas](../concepts/data-model.md#inlined-and-referenced-values).

## Broken delta chain

A state that cannot be reached by deltas from the state before it, typically
because a producer started without restoring. Consumers that hold a state
then need a double snapshot to reach it.

## Compaction

A producer cycle that moves records from the highest ordinals of a type into
its holes, without changing the data. See
[Records, ordinals and deduplication](../concepts/records-and-ordinals.md#holes).

## Consumer

A process, or a component of one, that holds a data set in memory and keeps
it current with the producer's announcements. See
[Producers and consumers](../concepts/producers-and-consumers.md#the-consumer).

## Cycle

One run of the producer: it adds the complete data set (or, for an
incremental producer, the changes), and if the data changed, publishes,
checks, validates and announces a new state. See
[The producer cycle](../concepts/producers-and-consumers.md#the-producer-cycle).

## Data model

The schemas of a data set's types.

## Data state

The complete data set at one point in time, identified by a version. Also
called a *state*.

## Deduplication

Storing identical records once. Two records of a type with the same field
values are one record, and everything that references either references
that one.

## Delta

A blob that takes a consumer from one state to the next: the ordinals of the
records to remove, and the records to add. *Delta* usually means a forward
delta, from an earlier state to a later one.

## Delta chain

A sequence of states, each connected to the next by a delta.

## Double snapshot

Loading a snapshot into a consumer that already holds a state, because no
delta path reaches the requested version. The consumer holds both copies
until the new one is loaded. See
[Memory, sharding and double snapshots](../concepts/memory-and-sharding.md#double-snapshots).

## Field

A named, typed value of an object record. Its type is `int`, `long`,
`float`, `double`, `boolean`, `string`, `bytes`, or a reference to another
type.

## Field path

The fields that lead from a type to a value, separated by dots, such as
`actors.element.actorName`. Indexes and keys name their fields with field
paths. See [Field paths](../concepts/indexes.md#field-paths).

## Filter

Rules that make a consumer skip types, or the types a field leads to, when it
loads data. See [Filtering](../concepts/filtering.md).

## Generated API

Code generated from a data model, with a type per Hollow type and a method
per field, through which application code reads records.

## Ghost record

In Java, a record a delta removed that stays readable at its ordinal until
the next delta. The Go and Rust implementations have none. See
[Reading a removed record](../concepts/records-and-ordinals.md#reading-a-removed-record).

## Hash index

An index that finds every record matching a key, on fields that may pass
through collections. See [Indexes and queries](../concepts/indexes.md).

## Hash key

The fields by which the elements of a set, or the keys of a map, are
hashed, so that an element can be found by those fields in constant time.
Declared per set or map type. See [Hash keys](../concepts/indexes.md#hash-keys).

## Header

A blob holding the schemas and metadata of a state, without records.

## Hole

An ordinal that holds no record, because the record that had it was
removed. Later cycles reuse holes for new records; a compaction cycle fills
them deliberately.

## Incremental producer

A producer that is given the records that changed, keyed by primary key,
instead of the complete data set. See
[Incremental production](../concepts/producers-and-consumers.md#incremental-production).

## Inline

Said of a field whose value is stored in the record itself, as opposed to a
reference to a record of another type.

## Integrity check

The producer's check, before validation, that the delta it published leads
from the previous state to the new snapshot, and the reverse delta back. See
[Validation](../concepts/validation.md#the-integrity-check).

## Known gaps

The file, one per implementation, that lists every acknowledged difference
from Java with its root cause. See
[How compatibility is established](../compatibility/index.md#differences-are-a-ratchet).

## Namespace

1. For blobs: a separate area of a blob store and announcement mechanism,
   so that several data sets or environments can share the infrastructure.
   See [Namespaces](../concepts/blob-store.md#namespaces).
2. For types: giving a referenced type a name that reflects what its values
   mean, so that it holds only those values. See
   [Type names and namespacing](../concepts/data-model.md#type-names-and-namespacing).

## Object longevity

Java's mechanism for keeping old data readable after a delta, for objects
held across a refresh. Not needed in Go and Rust, whose states are immutable.

## Ordinal

The integer that identifies a record within its type in a state, and
locates its data. Ordinals are assigned by the producer, are reused after
the record that had one is removed, and range from 0 to slightly more than
the number of records of the type. See
[Ordinals](../concepts/records-and-ordinals.md#ordinals).

## Parity suite

The test suite that runs an implementation and Java Hollow over the same
scenarios and compares what each produces and reads. See
[How compatibility is established](../compatibility/index.md).

## Pinning

Making consumers go to a chosen version instead of the announced one,
usually to move them back from a bad state. See
[Pinning](../concepts/blob-store.md#pinning).

## Populated ordinals

The ordinals of a type that hold a record in a state.

## Primary key

The fields that identify a record of an object type, declared in its schema.
Hollow does not enforce their uniqueness; a validator can. See
[Primary keys](../concepts/data-model.md#primary-keys).

## Primary key index, unique key index

Indexes that find the one record with a key: the type's primary key, or any
other field paths. See [Indexes and queries](../concepts/indexes.md).

## Producer

The single process that reads the data set from its source of truth and
publishes its states. See
[Producers and consumers](../concepts/producers-and-consumers.md).

## Publish

To write a cycle's blobs to the blob store, through a *publisher*.

## Read state engine

The consumer-side holder of a state, which loads snapshots and applies
deltas.

## Record

One value of a type: an object with fields, or a list, set or map of
references.

## Reference

A field, or a collection element, key or value, that holds the ordinal of a
record of another type.

## Refresh

A consumer's move to a new version, along an update plan.

## Resharding

Changing a type's shard count within a delta chain; experimental in Java, Go
and Rust. See [Type sharding](../concepts/memory-and-sharding.md#type-sharding).

## Restore

Giving a new producer the last announced state before its first cycle, so
that the cycle publishes a delta from it instead of starting a new delta
chain. See [Restoring at startup](../concepts/producers-and-consumers.md#restoring-at-startup).

## Reverse delta

A delta from a later state to an earlier one, used to move consumers back,
for example when pinning.

## Schema

The description of a type: its kind (object, list, set or map), name, and
its fields or element types, with an optional primary key or hash key. See
[Data model and schemas](../concepts/data-model.md) and the
[Schema language](schema-language.md).

## Shard

One of the parts a large type is split into, each updated independently, so
that applying a delta needs extra memory for one shard rather than the whole
type. See [Type sharding](../concepts/memory-and-sharding.md#type-sharding).

## Snapshot

A blob holding a complete state, which a consumer loads to start, or to
recover from a broken delta chain.

## State engine

The object that holds a data set and moves it between states: a write state
engine on the producer, a read state engine on consumers.

## Type

All the records of a data set that share a schema.

## Update plan

The snapshot, deltas or reverse deltas a consumer applies to reach a
version. See [How a consumer chooses its blobs](../concepts/states-and-deltas.md#how-a-consumer-chooses-its-blobs).

## Validator

A check a producer runs on each new state before announcing it. See
[Validation](../concepts/validation.md).

## Version

The number that identifies a state. Versions increase from one state to the
next; the default version minter uses the time of the cycle.

## Version hold

A consumer's hold on a version, which keeps it readable by number. See
[Version holds](../concepts/producers-and-consumers.md#version-holds).

## Write state engine

The producer-side holder of the state being produced and the previous one,
which writes snapshots, deltas and reverse deltas.
