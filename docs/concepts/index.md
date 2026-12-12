# What Hollow is

Hollow is a format and a toolset for distributing a data set from one
*producer* to many *consumers*, each of which holds the whole data set in
memory and reads it without network calls. This page explains the problem it
solves, how it works in outline, and when it is the right tool. It applies to
every implementation; the language sections show the code.
{ .hn-lead }

Hollow was created at Netflix as a Java library. The implementations in this
repository read and write the same files as Java Hollow, so a producer in one
language can serve consumers in another (see [Compatibility](../compatibility/index.md)).

## The problem

Many services need read access to a data set that is too large or too hot
for a remote database call on every request, but nowhere near "big data": a
catalog, a configuration set, a pricing table, from kilobytes to gigabytes.
The usual answers each have a cost:

* **A remote store** adds latency and a dependency to every read.
* **A copy in each process**, serialized as JSON or similar, is fast to read
  but expensive to keep current: every update ships and parses the whole data
  set again, and holding it as objects takes far more memory than the data
  needs.

## How Hollow works

```text
                       publish blobs                    retrieve blobs
  source  ──▶  producer ─────────────▶  blob store  ◀───────────────── consumer
  of truth        │                                                   consumer
                  │      announce version                ▲            consumer
                  └──────────────────────▶ announcement ─┘ watch
```

1. A single **producer** reads the complete data set from its source of
   truth, once per *cycle*.
2. It encodes the data set as a *state*, compares it with the previous state,
   and **publishes** files called *blobs* to a *blob store*: a *snapshot*
   holding the complete state, and a *delta* holding only the changes since
   the previous state.
3. After checking the new state, it **announces** the state's *version*.
4. Each **consumer** notices the announcement, loads a snapshot once, and from
   then on applies deltas, so an update costs in proportion to what changed.
5. Application code reads the state in memory, through an API generated from
   the data model, and looks records up through indexes.

The pages of this section explain each step. They define every Hollow term on
first use; the [Glossary](../reference/glossary.md) collects them.

## What Hollow provides

* **A compact in-memory encoding.** A consumer keeps each type in a few
  bit-packed arrays: integers take only the bits their largest value needs,
  references take only the bits the referenced type's size needs, and
  identical records are stored once. Reading a field reads that encoding in
  place. See [Records, ordinals and deduplication](records-and-ordinals.md)
  and the [In-memory layout](../reference/in-memory-layout.md).
* **Deltas.** The producer computes the changes between consecutive states
  itself, from complete states; the source of truth does not need to report
  what changed. See [States, snapshots and deltas](states-and-deltas.md).
* **A typed API generated from the data model**, with indexes for lookups by
  key, so that application code reads records through methods rather than
  maps of fields. See [Data model and schemas](data-model.md) and
  [Indexes and queries](indexes.md).
* **Safety around publishing.** Every delta is checked against the snapshot
  it should lead to before it is announced, validators check each state
  before consumers see it, a failed cycle rolls the producer back, and
  consumers can be pinned to an earlier version. See
  [Producers and consumers](producers-and-consumers.md) and
  [Validation](validation.md).
* **Small infrastructure requirements.** Hollow needs a place to store files
  and a way to announce a version number; it does not run a server. See
  [Blob store and announcements](blob-store.md).

## When to use it

Hollow suits a data set that:

* fits in memory on each consumer (with room for a second copy of the types
  that change, see [Memory, sharding and double snapshots](memory-and-sharding.md));
* is read far more often than it changes;
* is produced from a single source of truth by one process at a time.

It is a poor fit when consumers need to write to the data, when each change
must reach consumers individually and immediately rather than in the next
cycle, or when the data set is too large for one machine's memory.

## Where to go next

* The concepts in order: [Data model and schemas](data-model.md), then the
  pages that follow it in this section.
* To see it running first, pick an implementation:

!!! go "In Go"
    [Install and first run](../go/get-started.md) runs a producer and a
    consumer in one program in a few minutes; the
    [Walkthrough](../go/walkthrough.md) then builds the same pieces step by
    step.

!!! rust "In Rust"
    [Install and first run](../rust/get-started.md) runs a producer and a
    consumer in one program; the [Walkthrough](../rust/walkthrough.md) then
    builds the same pieces step by step.

