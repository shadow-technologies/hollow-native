# Data model and schemas

A Hollow data set is made of *types*, each described by a *schema*. This
page explains the four kinds of schema, the field types, references and
inlined values, primary keys and hash keys, and the modeling choices that
keep a data set small in memory. After it you can design a data model and
read one written in Hollow's schema language.
{ .hn-lead }

## Types, schemas and records

A *type* is all the records of a data set that share a *schema*. A *record*
is one value of a type. There are four kinds of schema:

* An **object** schema has a fixed list of named, typed fields, like a struct
  or a class.
* A **list** schema is an ordered collection of references to records of one
  element type.
* A **set** schema is an unordered collection of distinct references to
  records of one element type.
* A **map** schema is an unordered collection of key/value pairs of
  references, to records of a key type and a value type.

The *data model* is the set of schemas. The producer publishes it with every
state, so a consumer always knows the schemas of the data it loads, whatever
code it was built with.

The examples on this site use a small catalog of movies and actors. In
Hollow's [schema language](../reference/schema-language.md) it reads:

```text title="movie.hollow"
Actor @PrimaryKey(actorId) {
	long actorId;
	string actorName;
}

SetOfActor Set<Actor> @HashKey(actorId);

Movie @PrimaryKey(id) {
	long id;
	string title;
	int releaseYear;
	SetOfActor actors;
}
```

`Movie` and `Actor` are object types; `SetOfActor` is a set type whose
elements are `Actor` records. Each implementation can declare a data model in
its own language (Go structs, for example) and render it as this text.

## Fields

An object field has one of eight types. Seven hold a value in the record
itself; the field is then *inlined*:

| Field type | Holds |
| --- | --- |
| `int` | a 32-bit signed integer |
| `long` | a 64-bit signed integer |
| `float`, `double` | a 32-bit or 64-bit floating-point number |
| `boolean` | true or false |
| `string` | a sequence of characters |
| `bytes` | a sequence of bytes |
| a type name | a *reference*: the [ordinal](records-and-ordinals.md#ordinals) of a record of that type |

Any field can be null. Hollow represents a null `int` or `long` with the
minimum value of the type, so those minimum values cannot be stored as
values.

## Inlined and referenced values

A referenced value lives in a record of its own type, which the field
references. Hollow stores identical records once
([deduplication](records-and-ordinals.md#deduplication)), so referencing
pays off when many records share a value, and costs memory when they do not,
because each record then needs both the referenced value and the reference.

By convention, which Java's object mapper established and every
implementation here follows, a string is referenced by default: it becomes a
record of the type `String { string value; }`, which every string field of
the data model then shares. A field whose values rarely repeat, such as a
title or a name, is better inlined. A field whose values repeat across many
records, such as award names ("Best Supporting Actress"), is worth a type of
its own (see [Type names](#type-names-and-namespacing)).

The same convention gives the other scalar values a *boxed* type with a
single field `value` when they are referenced: `Integer`, `Long`, `Short`,
`Byte`, `Character`, `Boolean`, `Float`, `Double`. A date is a reference to
`Date { long value; }`, the milliseconds since the epoch, and an enum value is
a reference to a type named after the enum with the single field
`string _name`. Following these conventions makes a data model readable by
code written for Java's object mapper.

## Primary keys

A *primary key* is the set of fields that identify a record of an object
type, declared in its schema (`@PrimaryKey(id)`). A primary key:

* gives the type a typed index in the generated API;
* lets an [incremental producer](producers-and-consumers.md#incremental-production)
  address records by key;
* makes sets and maps of the type hashed by it, by default.

A key can be *compound*, with several fields, and its fields are
[field paths](indexes.md#field-paths) that can reach into referenced types
(`show.id`).

!!! warning "Keys are not enforced"
    The producer does not check that keys are unique: two different records
    with the same key are both published, and a lookup returns one of them.
    A [validator](validation.md#the-validators) can reject such states.

!!! warning "Key fields must not be null"
    A record whose key field is null, or whose key path crosses a null
    reference, cannot be looked up, and an index over a key that crosses a
    null reference cannot be built. A validator can reject such states too.

## Lists, sets and maps

A collection record holds references only. A list, set or map of strings is
a collection of references to `String` records, and so on for every scalar.
A collection element, map key or map value cannot be null. A null reference
to a collection is a different thing from an empty collection: the field is
null in the first case, and references a collection with no elements in the
second.

### Hash keys

A set or map type can declare a *hash key*: the fields of its elements (for
a map, of its keys) by which they are hashed (`@HashKey(actorId)`). Each set
then works like a small primary key index over its elements, and an element
can be found by those fields in constant time
([Hash keys](indexes.md#hash-keys)). By the object mapper's convention, a
set or map whose elements are records of a type with a primary key is hashed
by that key, and one whose elements are of a type with a single field that
is not a reference (the boxed types, `Date`, enums) by that field.

## Type names and namespacing

A type is usually named after the class or struct it comes from, and a
collection after its element types (`ListOfSeason`, `SetOfActor`,
`MapOfStringToInteger`). Two different schemas must not share a name.

Naming a referenced type after what its values mean, instead of sharing the
general `String` type, is called *namespacing*. It pays off twice:

* A reference takes as many bits as the highest ordinal of the type it
  references needs, so a type that holds only award names makes award
  references narrower than a type shared by every string in the model.
* A consumer can [filter](filtering.md) out a namespaced type it does not
  need, which it cannot do with a type other fields share.

## Grouping associated fields

Deduplication works on whole records, so fields whose values vary together
are worth grouping into a type of their own. If many movies share the same
maturity rating and advisories, a `MaturityRating` type with both fields,
referenced from `Movie`, stores each combination once, and each movie needs a
single reference to it instead of two fields.

## Modeling for memory

A consumer keeps every record of an object type in a fixed number of bits.
An `int`, `long` or reference field takes as many bits as its largest value
(or highest ordinal) in the type needs; a `float` 32 bits, a `double` 64 and
a `boolean` 2; `string` and `bytes` fields store their bytes in a separate
array per field and an offset in the record. Two consequences for modeling:

* A single outlier value widens a field for every record. Avoid very large
  or negative sentinel values in `int` and `long` fields.
* `float` and `double` fields are comparatively expensive; prefer an integer
  in fixed units where the domain allows it.

The [In-memory layout](../reference/in-memory-layout.md) describes the
encoding in full.

## Circular references

Hollow does not support circular references: a type must not reference
itself, directly or through other types. Model a tree or a graph with
identifiers (a parent id field) instead of references.

## Changing a data model

A data model can gain and lose types and fields without breaking existing
consumers; other changes need a new delta chain or a second producer.
[Evolving a data model](evolution.md) explains which is which.

!!! go "In Go"
    [Model your data](../go/model-data.md) declares a data model as Go
    structs with `hollow` struct tags, or as schema text, and shows the
    schemas each struct maps to.

!!! rust "In Rust"
    [Model your data](../rust/model-data.md) declares a data model as Rust
    types with `#[derive(Hollow)]`, or as schema text, and shows the schemas
    each type maps to.
