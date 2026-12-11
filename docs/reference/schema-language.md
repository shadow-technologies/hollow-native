# Schema language

Hollow has a small text language for data models, the one Java's
`HollowSchemaParser` reads and `HollowSchema.toString` writes. Every
implementation here parses and renders it with the same rules, so schema
text round-trips between them. This page is its reference. After it you can
read and write a data model as text, the input of the code generators.
{ .hn-lead }

## A document

A document is a sequence of schema declarations, in any order; a type can be
referenced before it is declared. This is the movie model of the examples:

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

## Declarations

| Kind | Syntax |
| --- | --- |
| Object | `Name @PrimaryKey(path, ...) { type field; ... }` |
| List | `Name List<Element>;` |
| Set | `Name Set<Element> @HashKey(path, ...);` |
| Map | `Name Map<Key, Value> @HashKey(path, ...);` |

* `@PrimaryKey` and `@HashKey` are optional. Their arguments are
  [field paths](../concepts/indexes.md#field-paths), separated by commas.
* In an object, the field types `int`, `long`, `float`, `double`, `boolean`,
  `string` and `bytes` are written in lower case and are stored in the record;
  any other type name is a reference to a record of that type.
* The element, key and value of a collection are always type names: a set of
  strings is a set of references to a type such as `String { string value; }`.

## Conventional types

Java's object mapper, the Go struct mapping and the Rust derive use a few types by
convention, so that data models written from either side agree:

```text
String {
	string value;
}
Integer {
	int value;
}
Date {
	long value;
}
MaturityRating {
	string _name;
}
```

`String`, `Integer`, `Long`, `Short`, `Byte`, `Character`, `Boolean`, `Float`
and `Double` box a referenced scalar; `Date` holds milliseconds since the
epoch; an enum (`MaturityRating` here) has the single field `_name`.
Collections are named after their element types by default: `ListOfSeason`,
`SetOfActor`, `MapOfStringToInteger`.

## Binary encoding

Inside a blob, schemas are not stored as text but in a binary encoding
([Blob format](blob-format.md#schema-encoding)). The text form is for people
and code generators.

!!! go "In Go"
    [`schema.ParseAll`][schema.ParseAll] parses a document and
    [`schema.Schema`][schema.Schema]'s `String` method renders one schema;
    [Model your data](../go/model-data.md#schema-text) declares a producer's
    data model from text.

!!! rust "In Rust"
    [`schema::parse_all`][hollow_native::schema::parse_all] parses a
    document, and a [`Schema`][hollow_native::schema::Schema] displays as the
    language writes it; [Model your data](../rust/model-data.md#schema-text)
    declares a producer's data model from text.
