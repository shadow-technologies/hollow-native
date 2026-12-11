# Filtering

Not every consumer needs every type. A *filter* makes a consumer skip types,
or the types a field leads to, when it loads snapshots and applies deltas,
which saves memory and start-up time. This page explains the rules filters
follow and their one surprising consequence. After it you can write a filter
for a consumer that needs part of a data model.
{ .hn-lead }

## Rules

A filter is a list of rules, each of which includes or excludes:

* a **type**;
* a **type and everything it references**, recursively;
* a **field** of a type: the types the field leads to are left out;
* a **field and everything it leads to**, recursively.

The rules apply in the order they are given, and for each type the last rule
that matches decides. These are the rules of Java's `TypeFilter`, which the
Go and Rust implementations follow, on snapshots and across deltas alike;
the parity suite checks that each selects the same data as Java.

For example, a consumer that reads only movies, not their actors, excludes
the field `Movie.actors` recursively; the types `SetOfActor` and `Actor` are
then not loaded, and the consumer holds the single type `Movie`.

## Excluded fields stay in the schema

Excluding a field of a type that is still loaded does not remove the field.
In the example, `Movie` keeps its `actors` reference, and only the referenced
types are gone: read through a generated API, the reference is set but leads
to an empty set.

!!! warning "Do not read filtered data"
    Code that runs on a filtered consumer must not read the data it filtered
    out, since it cannot tell "filtered out" from "empty".

## Namespacing makes filtering possible

A filter can only leave out a whole type. A type that several fields share,
such as the general `String` type, cannot be left out for one of them. Giving
a field a [type of its own](data-model.md#type-names-and-namespacing) makes
it filterable.

!!! go "In Go"
    [Consume](../go/consume.md#filtering) builds a filter and applies it to a
    consumer, and shows the excluded field reading as an empty set.

!!! rust "In Rust"
    [Consume](../rust/consume.md#filtering) builds a `TypeFilter`, gives it
    to a consumer's read options, and shows the excluded field reading as an
    empty set.
