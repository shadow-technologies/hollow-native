# Indexes and queries

Most consumers look records up by key rather than iterate over a whole type.
This page explains the kinds of index Hollow offers, the *field paths* every
index uses to name the fields it keys on, lookups inside sets and maps by
their hash key, scans for occasional queries, and how an index stays current
as the consumer moves on. After it you can choose the right index for a
lookup and write its field paths.
{ .hn-lead }

## Kinds of index

| Index | Key | Returns | Use it when |
| --- | --- | --- | --- |
| Primary key index | The type's [primary key](data-model.md#primary-keys) | At most one record | Looking records up by their identity. |
| Unique key index | Any field paths | At most one record | Each key value identifies one record, even if the data model does not declare it as the primary key. |
| Hash index | One or more field paths | Every matching record, in ordinal order | A key matches many records: movies by actor name. |
| Hash key lookup | A set's or map's [hash key](data-model.md#hash-keys) | The element (or entry) with that key | Finding an element inside one set or map. |
| Scan | A field and a value | Every matching record | Occasional queries no index covers. |

All indexes hold [ordinals](records-and-ordinals.md#ordinals) and read key
values from the data set itself, so they are small. A key of several field
paths is *compound*; a lookup gives a value for each, in order.

!!! warning "One record per key"
    A primary or unique key should identify exactly one record. The producer
    does not enforce this: two different records with the same key are both
    published, and a lookup returns one of them. A
    [validator](validation.md#the-validators) can reject such a state before
    it is announced, and a unique key index can report the keys that are
    duplicated.

### Selecting another type

A hash index *queries* one type and can *select* another: the actors of the
movies with a given title, for example, are selected by the path
`actors.element` from movies matched on `title`. The selected records are of
the type the select path leads to.

## Field paths

A *field path* names a value by the fields that lead to it from the indexed
type, separated by dots: `title`, `actors.element.actorName`. The rules
differ between the two families of index.

**Primary keys, unique keys and hash keys** follow references between object
types only, not through lists, sets or maps. A path that ends at a reference
is expanded when the referenced type has a single field, or a primary key of
a single field: with the conventional `String { string value; }` type, the
paths `title` and `title.value` are the same. A path that ends in `!` stops
at the reference instead, and the key is the referenced record's ordinal.

**Hash indexes** may pass through any type. A list or set is traversed with
`element`, a map with `key` or `value`. Paths are never expanded: a path that
ends at a reference matches the referenced ordinal. Match paths under the
same collection element are matched together (both on one actor); paths under
different collections are matched independently.

Data produced by Java's object mapper may hold enums, which it writes as a
type with the single string field `_name`: the path to an enum field
`country` is `country._name`.

## Hash keys

A set or map type with a *hash key* places its elements (for a map, its
keys) by the hash of those fields, so each set works like a small primary key
index over its elements. The rules for a hash key's field paths are those of
a primary key, starting from the element type (for a map, the key type). If
several elements of one set have the same hash key, a lookup returns one of
them. Sets and maps iterate in this bucket order, in Java, Go and Rust.

## Scanning

Every index answers in constant time but must be built first, in time
proportional to the size of the type. For occasional queries, such as a
debugging tool or an admin page, a *scan* can be simpler: it compares one
field of every record of a type (or a field of a given name in every type)
with a value. A scan reads every record it covers, so its cost grows with the
data set; keep an index for anything that runs per request.

## Nulls

A null `int` or `long` field is indexed under the value Hollow reads it as,
the minimum value of the type. A key field that is null, or a key path that
crosses a null reference, makes the record impossible to find by that key.

!!! differs "Differs from Java"
    Where Java throws on a lookup with the wrong number of values, a value of
    a type the field cannot take, or a null for most field types, the Go and
    Rust indexes find nothing. Each duplicate key is reported once, with the
    number of records that share it.

## Indexes that follow a consumer

An index is built over one state. A consumer moves to new states, so an
index used by a service must either be rebuilt or follow the consumer:

* A unique key index can apply each delta's removed and added records to a
  copy of its table, and rebuild itself after a snapshot or when a delta
  changes too much of the type.
* A hash index rebuilds itself after every transition.
* An update that fails leaves the index as it was.

Lookups during an update see the index before or after it, never a mix. An
index that follows a consumer answers from whichever state it holds at the
time of the lookup, so read what it returns through that same state, never
through a state taken separately, which a refresh may have moved on.

!!! differs "Differs from Java"
    In Java, an index follows the consumer only when asked to, and the
    lower-level indexes need extra code to survive a double snapshot. In Go,
    an index created over a generated API's binding to a consumer follows it
    through deltas and snapshots alike, and delta updates of unique key
    indexes are on by default.

!!! go "In Go"
    [Index and query](../go/index-and-query.md) creates typed indexes over a
    generated API, generic indexes over any state, hash key lookups and
    scans; `hollow-query` runs the same lookups from the command line
    ([Tools](../go/tools.md#hollow-query)).

!!! rust "In Rust"
    [Index and query](../rust/index-and-query.md) attaches typed indexes to
    a consumer, and covers the generic indexes over any state, hash key
    lookups and scans.
