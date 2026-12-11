# Records, ordinals and deduplication

Inside a state, every record is identified by an *ordinal*, a small integer
that indexes, lower-level APIs and the blob format all use. This page
explains how ordinals are assigned and reused, how identical records are
stored once, and what compaction does. After it you can read the output of
indexes and tools that return ordinals, and reason about what a delta
contains.
{ .hn-lead }

## Ordinals

Each record of a state has an *ordinal*, an integer that identifies it within
its type and locates its data. Ordinals are assigned by the producer and lie
between 0 and a little more than the number of records of the type.
Lower-level APIs use ordinals as handles to records, references hold the
ordinal of the referenced record, and indexes return ordinals.

* A record that exists, unchanged, in two adjacent states keeps its ordinal.
* A changed record is a different record: the delta removes the old one and
  adds the new one, usually under another ordinal. Records are never
  modified in place.
* A type's *populated ordinals* are those that hold a record in a state.

For example, three movies added in one cycle get the ordinals 0, 1 and 2. If
the next cycle removes the third movie and adds two others, the delta removes
ordinal 2 and adds ordinals 3 and 4:

```text
state 1:  0 The Matrix   1 Beasts of No Nation   2 Pulp Fiction
state 2:  0 The Matrix   1 Beasts of No Nation   ·            3 Goodfellas   4 Inception
```

Ordinal 2 is not reused in the cycle that removed its record, so that no
ordinal is removed and added by the same delta.

## Holes

The ordinals of removed records become *holes*. Later cycles reuse holes for
new records, so a type's highest ordinal stays close to its record count when
records come and go steadily.

A type that lost many records at once can keep many holes for a long time,
and its fixed-length data stays as large as its highest ordinal requires. A
*compaction cycle* publishes the same data with records moved from the
highest ordinals into the holes. Every moved record, and every record that
references one, is removed and added again, so compacting a large type at
once makes a large delta; a producer can spread compaction over several
cycles by capping the delta size of each.

## Deduplication

Hollow stores identical records once. Two records of a type with the same
field values are one record with one ordinal, and everything that references
either references that one. This holds whether the duplicates come from one
value or from many: if an actor appears in two movies, the state holds one
`Actor` record, referenced by both movies' sets of actors.

Deduplication is what makes [namespacing and grouping](data-model.md#type-names-and-namespacing)
effective, and why a producer can add the same value many times without
growing the state.

## Comparing the ordinals of two states

The ordinals a type holds in a state form a bit set. Comparing the populated
ordinals of two adjacent states finds what a cycle removed and added: an
ordinal populated before and not after was removed, and one populated after
and not before was added. Validators and listeners of a producer cycle can
see both states, and consumers can do the same between two versions they
hold. Between states of different delta chains, ordinals are unrelated;
compare records by primary key instead.

## Reading a removed record

Readers that are in the middle of reading a state when a consumer moves on
must keep seeing consistent data. Implementations solve this differently:

* Java's consumer updates its state in place. A record a delta removed stays
  readable at its ordinal until the next delta (a *ghost record*), and Java
  offers *object longevity* to keep old data reachable for longer.
* The Go and Rust consumers never change a state they have handed out. A delta builds new
  states for the types it changes, and a reader that holds the previous state
  keeps reading it, with the removed record still in it. There are no ghost
  records: in the new state, a removed ordinal reads as absent.

!!! go "In Go"
    [Use the state engines](../go/state-engines.md#ordinals) prints a type's
    populated ordinals across a delta; [Produce](../go/produce.md#compacting-data)
    runs a compaction cycle; [Use the state engines](../go/state-engines.md#comparing-populated-ordinals)
    compares the populated ordinals of two states in a validator.

!!! rust "In Rust"
    [Use the state engines](../rust/state-engines.md#ordinals) prints a
    type's populated ordinals across a delta; [Produce](../rust/produce.md#compacting-data)
    runs a compaction cycle; [Use the state engines](../rust/state-engines.md#comparing-populated-ordinals)
    finds the records a cycle removed, in a validator.
