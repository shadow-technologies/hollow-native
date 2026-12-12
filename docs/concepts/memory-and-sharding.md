# Memory, sharding and double snapshots

A consumer holds the whole data set in memory, and for short periods more
than that. This page explains where the extra memory goes when a consumer
applies a delta or loads a second snapshot, how *sharding* bounds it, and
what keeps old states alive. After it you can estimate a consumer's memory
needs and configure a producer to keep them low.
{ .hn-lead }

## What a consumer holds

A consumer holds one state: every type, encoded as described in the
[In-memory layout](../reference/in-memory-layout.md). Beyond that:

* **While applying a delta**, it builds the new state of each type the delta
  changes while still serving the old one, so for a moment it holds two
  copies of that type (or of one [shard](#type-sharding) of it).
* **During a double snapshot**, it holds two copies of the whole data set.
* **While a reader holds an old state**, every type that changed since then
  exists twice. In Go, a state stays in memory as long as anything references
  it (see [Consistent reads](producers-and-consumers.md#consistent-reads)).

Indexes add a table of ordinals per indexed type; they do not copy key
values.

## Double snapshots

A consumer that holds a state and cannot reach the requested version through
deltas loads a snapshot of it instead, a *double snapshot*. It keeps serving
the old state until the new one is loaded, so for a while it holds two copies
of the data set. For a large data set, that is the dominant memory cost of
running Hollow.

A double snapshot happens when:

* a producer started without [restoring](producers-and-consumers.md#restoring-at-startup)
  the last announced state, which breaks the delta chain;
* a delta is missing from the blob store;
* the delta path is longer than the consumer allows;
* a previous refresh failed;
* or, if the consumer is configured for it, the schema changed.

Avoid them by always restoring the producer at startup, and by keeping deltas
available for as long as consumers may need them. A producer listener that
reports the start of a new delta chain gives warning that one is coming.
Consumers can refuse double snapshots altogether, at the price of being left
behind on a broken chain (see
[Producers and consumers](producers-and-consumers.md#double-snapshots)).

Java has a tool, `HollowStateDeltaPatcher`, to produce a delta between two
states of a chain after the fact, when one was lost. It is not ported.

## Type sharding

Splitting a large type into *shards*, each updated on its own, bounds the
extra memory of applying a delta by the size of a shard instead of the size
of the type.

The producer chooses each type's shard count from a target shard size, 16 MiB
by default (Java, Go and Rust): the smallest power of two that keeps every shard
under the target, chosen when the type is first written. A count can also be
fixed per type, in the data model or when the type is registered.

Within a delta chain a type keeps its shard count, and a restored producer
takes the counts of the state it restores, unless *resharding* is enabled
(experimental, in Java, Go and Rust): each cycle may then double or halve a type's
shard count to keep its shards near the target. Consumers of such a chain
must support resharded deltas, which the Go and Rust implementations and
the Java version they are compared with ([Reference baseline](../compatibility/reference-baseline.md))
do.

## Keeping the delta small

A delta holds every record that was removed or added. Each changed record is
both, and so is every record that references a changed record, since its
reference changes. To keep deltas small:

* reference a frequently changing value from as few records as possible;
* group fields that change together into one type
  ([Grouping associated fields](data-model.md#grouping-associated-fields));
* spread a [compaction](records-and-ordinals.md#holes) over several cycles.

!!! go "In Go"
    [Run in production](../go/production.md#capacity) covers the producer
    options for shard sizes and the consumer's double snapshot settings;
    [Model your data](../go/model-data.md#enums-dates-keys-and-shards) pins a
    type's shard count in a struct.

!!! rust "In Rust"
    [Run in production](../rust/production.md#capacity) covers the producer
    options for shard sizes, the consumer's double snapshot settings and
    the memory allocator; [Model your data](../rust/model-data.md#enums-dates-keys-and-shards)
    pins a type's shard count with `#[hollow(shards = N)]`.
