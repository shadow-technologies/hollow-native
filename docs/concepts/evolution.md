# Evolving a data model

A data model changes over time, and consumers built against an older version
of it keep running while the producer moves on. This page lists the changes
existing consumers survive, the ones they do not, and how to roll out an
incompatible change. After it you can plan a schema change without breaking
consumers.
{ .hn-lead }

## Compatible changes

These changes keep existing consumers working:

* adding a type;
* removing a type;
* adding a field to an object type;
* removing a field from an object type.

A consumer whose generated API predates a change keeps working: it ignores
types and fields it does not know, reads a removed field as null, and sees a
removed type as having no records. Whether that is acceptable is a question
about your data, not about Hollow: a field that consumers need should not
simply disappear.

A producer can continue its delta chain across these changes. Declare the new
data model before [restoring](producers-and-consumers.md#restoring-at-startup),
so that the producer carries each restored type over to its new schema. The
parity suite checks that Java and each implementation continue each other's
chains across a data model change.

## Incompatible changes

These changes are not compatible:

* changing a field's type;
* changing a type's primary key or hash key;
* changing the element, key or value type of an existing collection type.

Java's producer refuses to continue a delta chain across a change of a
collection's element types (its integrity check fails). The Go and Rust producers do
not refuse it, but the parity suite does not cover the case, so treat it as
incompatible: let the producer start a new delta chain by not restoring,
which costs consumers a [double snapshot](memory-and-sharding.md#double-snapshots).

## Rolling out an incompatible change

For a change existing consumers cannot read, run a second producer with the
new data model in its own [namespace](blob-store.md#namespaces), move
consumers over to it as they are upgraded, and retire the old producer when
none is left.

!!! go "In Go"
    [Model your data](../go/model-data.md#changing-a-data-model) shows which
    struct changes are which, including the tag options that rename a
    collection's element types.

!!! rust "In Rust"
    [Model your data](../rust/model-data.md#changing-a-data-model) shows which
    changes to Rust types are which, including the options that rename a
    collection's element types.
