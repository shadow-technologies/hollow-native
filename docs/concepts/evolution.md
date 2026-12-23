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

A consumer applying deltas keeps the schema of its loaded snapshot.
It skips new types and fields. If a delta omits a field, retained records
keep its old value. For added records the missing field reads as null,
except that `FLOAT` and `DOUBLE` read as a present NaN, as in Java.
A type omitted entirely from a delta keeps its previous records.

Load a new snapshot to adopt the current schema. To retire a type while
consumers still follow deltas, first publish the type with no records.
That removes its records from those consumers before you drop the type.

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

Java, Go and Rust refuse to restore an object field whose type changed
under the same name. This includes changing the target of a reference.

A change to an existing list, set or map can pass restore. On the first
cycle that publishes a new version, the default integrity check compares
the collection schemas in the previous state and the new snapshot. It
rejects changes to the element, key or value type, and to a set or map's
hash key, including the order of its fields. This applies even to empty
collections. Disabling the check leaves consumers exposed to incompatible
deltas.

If all consumers can read the new model, start a new delta chain without
restoring. Consumers then need a [double snapshot](memory-and-sharding.md#double-snapshots).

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
