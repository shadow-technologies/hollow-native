# Model your data

In Rust, a data model is declared as structs and enums with
`#[derive(Hollow)]`, or as schema text. This page gives the full mapping from
Rust types to Hollow schemas, every option of the derive, the values the
mapping refuses, and how changes to the types affect existing consumers.
After it you can declare a data model and predict the schemas the producer
will publish.
{ .hn-lead }

The concepts behind it, types, schemas, references, primary keys and hash
keys, are explained in [Data model and schemas](../concepts/data-model.md).
The derive is behind the crate's `derive` feature
([Install and first run](get-started.md#add-the-crate)).

## Structs map to object schemas

`#[derive(Hollow)]` maps a struct with named fields to an object type named
after the struct. Every field becomes a field of the type, whatever its
visibility, named in lower camel case (`release_year` is `releaseYear`,
Java's convention). A [`Model`][hollow_native::model::Model] describes a type
and every type it references, checking the whole model once; its schemas
are what a producer publishes, and each displays in Hollow's
[schema language](../reference/schema-language.md) as Java's
`HollowSchema.toString` writes it. The examples on this page print them with
this helper:

```rust
fn print_schemas<T: HollowType>(out: &mut impl Write) -> Result<(), Box<dyn Error>> {
    for schema in Model::<T>::new()?.schemas() {
        writeln!(out, "{schema}")?;
    }
    Ok(())
}
```

The derive sees one type at a time, and everything that needs another
type's definition (a collection's name, a default hash key, a key path) is
resolved when the model is described, so `Model::new` is where a mapping
that is not valid shows up, as a [`model::Error`][hollow_native::model::Error]
naming the field. What the derive can check alone, an unknown or misspelt
option, an option on a field it does not apply to, a field type that does
not map, is a compile error on the offending option or field.

## Field types

Each Rust type maps by default as the corresponding Java type does with Java's
`HollowObjectMapper`, so a Rust struct and a Java class with the same fields
map to the same schema (the parity suite checks this, as
`produce/object-mapper`):

<div class="hn-mapping" markdown>

| Java field type | Rust field type | Hollow field (default) | Null |
| --- | --- | --- | --- |
| `int` | `i32` | `int` | never |
| `short`, `byte`, `char` | `i16`, `i8`, `u16` | `int` | never |
| (none) | `u8` | `int` | never |
| `long` | `i64` | `long` | never |
| (none) | `u32`, `u64` | `long` | never |
| `boolean` | `bool` | `boolean` | never |
| `float`, `double` | `f32`, `f64` | `float`, `double` | never |
| `byte[]` | `Vec<u8>`, `Option<Vec<u8>>` | `bytes` | `None` |
| `String` | `String`, `Option<String>` | reference to `String { string value; }` | `None` |
| `Integer`, `Long` | `Option<i32>`, `Option<u8>`; `Option<i64>`, `Option<u32>`, `Option<u64>` | reference to `Integer { int value; }`, `Long { long value; }` | `None` |
| `Short`, `Byte`, `Character`, `Boolean`, `Float`, `Double` | `Option<i16>`, `Option<i8>`, `Option<u16>`, `Option<bool>`, `Option<f32>`, `Option<f64>` | reference to the boxed type | `None` |
| `Date` | `SystemTime` | reference to `Date { long value; }`, milliseconds since the epoch | `None` of an `Option` |
| an `enum` | a fieldless enum with `#[derive(Hollow)]` | reference to `<Type> { string _name; }` | `None` of an `Option` |
| a class | a struct with `#[derive(Hollow)]` | reference to the struct's type | `None` of an `Option` |
| `List`, `Set`, `Map` | `Vec`, `HashSet`, `BTreeSet`, `HashMap`, `BTreeMap`, `SetOf`, `MapOf` | reference to a [collection type](#lists-sets-and-maps) | `None` of an `Option` |
| | `Box<T>`, `Arc<T>` | as `T` | as `T` |

</div>

A referenced scalar is a record of a one-field *boxed* type named after the
Java type: `Integer`, `Long`, `Short`, `Byte`, `Character`, `Boolean`,
`Float`, `Double` and `String`. `usize` and `isize` (whose width depends on
the platform), `char` (Java's `char` is a UTF-16 code unit: use `u16`),
`&str`, tuples, arrays and `Rc` do not map, and a field of such a type does
not compile.

`#[hollow(inline)]` stores a `String`, an `Option<String>` or an `Option` of
a scalar in the record, as `@HollowInline` does in Java, null when `None`:

```rust
#[derive(Hollow)]
struct Measurement {
    count: i32,
    total: i64,
    ratio: f32,
    precise: f64,
    valid: bool,
    label: String, // a reference to String
    #[hollow(inline)]
    code: String, // stored in the record
    payload: Vec<u8>, // bytes, never null
    attachment: Option<Vec<u8>>, // bytes; None is null
    optional: Option<i32>, // a reference to Integer; None is null
    #[hollow(inline)]
    inlined: Option<i32>, // stored in the record; None is null
    taken: SystemTime, // a reference to Date
}
```

```text title="Output"
String {
	string value;
}
Integer {
	int value;
}
Date {
	long value;
}
Measurement {
	int count;
	long total;
	float ratio;
	double precise;
	boolean valid;
	String label;
	string code;
	bytes payload;
	bytes attachment;
	Integer optional;
	int inlined;
	Date taken;
}
```

A field that is not an `Option` is never null when written: a zero `i32` is
stored as 0. Use an `Option` for a field that can be absent. Every typed
read returns an `Option` all the same, since the data may come from another
producer, or from a data model with a field this one lacks
([Read data](read-data.md)).

A non-null scalar is always stored in the record: there is no option to make
an `i32` field a reference to `Integer` (Java's boxed `Integer` field, which
Go writes with the `reference` tag option). Use `Option<i32>`, which maps as
Java's `Integer`.

### Values are stored unchanged or refused

Every Rust integer type maps to a field that holds all its values, so
nothing is truncated: `u32` maps to `long`. Values that Hollow would read
back as something else make `writer.add` return
[`write::Error::Value`][hollow_native::write::Error::Value], naming the
field, instead of storing them:

* Hollow stores the minimum `int` and `long` values as null, as Java does:
  `i32::MIN` in any field, element, key or value stored as an `int`, and
  `i64::MIN` in one stored as a `long`, are refused; use `None` for null.
* A `u64` above `i64::MAX` does not fit in a `long` and is refused.
* A `SystemTime` with a part below the millisecond, or beyond `i64`
  milliseconds from the epoch, is refused, because a `Date` holds
  milliseconds.

```rust
let measurement = Measurement {
    count: i32::MIN, // Hollow reads it as null: refused
```

```text title="Output"
Measurement.count: i32::MIN is Hollow's null for an int and would read back as null; use an Option for null
```

!!! differs "Differs from Java"
    Java's object mapper stores the minimum `int` and `long` values as null
    silently, where Rust refuses them. It also stores null for NaN in `float`
    and `double` fields, and for `Short.MIN_VALUE`, `Byte.MIN_VALUE` and
    `'\u0000'`; Rust stores a NaN `f32` or `f64` as Java's canonical NaN, a
    value, and `i16::MIN`, `i8::MIN` and `0u16` as themselves.

## Primary keys

`#[hollow(key)]` makes a field part of the type's
[primary key](../concepts/data-model.md#primary-keys), as `@HollowPrimaryKey`
does in Java; with several `key` fields the key is compound, in field order.
A key made of `key` fields gets a key type checked at compile time: `i64`
for `Movie`, a tuple such as `(i64, &str)` for a compound key, which
[`PrimaryKeyIndex::find`][hollow_native::model::PrimaryKeyIndex::find] takes.
`key` therefore applies to fields that have a key form: scalars, strings,
bytes, enums and dates, and their `Option`s. A typed key is a tuple of at
most twelve fields: a thirteenth `key` field is a compile error, and a
longer key is declared with `primary_key` below.

A key that reaches into referenced types, is not in field order, or has
more than twelve fields, is declared on the struct as field paths, with
`primary_key`:

```rust
#[derive(Hollow)]
#[hollow(primary_key = "show, country")]
struct ShowRating {
    show: Show,
    country: String,
    value: String,
}
```

```text title="Output"
ShowRating @PrimaryKey(show, country) {
	Show show;
	String country;
	String value;
}
```

The path `show` expands to `show.id`, since `Show` has the single key field
`id`, and `country` to `country.value`, the only field of `String`
([Field paths](../concepts/indexes.md#field-paths)); the paths are checked
when the model is described. Indexes of such a key take keys typed at run
time ([Index and query](index-and-query.md)).

Keys are not enforced, and key fields must not be null: add a
`DuplicateDataDetectionValidator` and a `NullPrimaryKeyFieldValidator` to
reject states that break either rule ([Validate](validate.md#the-shipped-validators)).

## Inlined and referenced fields

Strings are [referenced by default](../concepts/data-model.md#inlined-and-referenced-values),
as in Java, and every string field of the data model then shares the one type
`String`. A field whose values repeat across many records, such as award
names, is worth its own type, which `type_name` names:

```rust
#[derive(Hollow)]
struct Award {
    #[hollow(type_name = "AwardName")]
    name: String,
    movie_id: i64,
    actor_id: i64,
}
```

```text title="Output"
AwardName {
	string value;
}
Award {
	AwardName name;
	long movieId;
	long actorId;
}
```

An actor's name, on the other hand, rarely repeats, so it is better inlined,
as `Actor::actor_name` is in the model of the [Walkthrough](walkthrough.md).

## Type names

A type is named after its struct or enum by default, and a collection after
its element types (`ListOfSeason`, `SetOfActor`, `MapOfStringToInteger`).
Options choose other names, as Java's `@HollowTypeName`,
`@HollowCollectionTypeName` and `@HollowMapTypeName` do:

* `type_name = "Name"` on a referenced field names the referenced type
  (Java's `@HollowTypeName` on a field);
* `element_type_name = "Name"` on a list or set names its element type
  (`@HollowCollectionTypeName`);
* `key_type_name = "Name"` and `value_type_name = "Name"` on a map name its
  key and value types (`@HollowMapTypeName`);
* `name = "Name"` on a struct or enum names its type (`@HollowTypeName` on a
  class), and `name = "field"` on a field names the field.

```rust
#[derive(Hollow)]
struct Show {
    #[hollow(key)]
    id: i64,
    #[hollow(type_name = "Genre")]
    category: Category,
    #[hollow(element_type_name = "Tag")]
    tags: BTreeSet<String>,
    #[hollow(key_type_name = "Region", value_type_name = "Rating")]
    ratings: BTreeMap<String, i32>,
    seasons: Vec<Season>,
    #[hollow(skip)]
    cache: Vec<u8>, // not part of the data model
}
```

```text title="Output"
String {
	string value;
}
Genre {
	String name;
}
Tag {
	string value;
}
SetOfString Set<Tag> @HashKey(value);
Region {
	string value;
}
Rating {
	int value;
}
MapOfStringToInteger Map<Region,Rating> @HashKey(value);
Season {
	int number;
	int episodes;
}
ListOfSeason List<Season>;
Show @PrimaryKey(id) {
	long id;
	Genre category;
	SetOfString tags;
	MapOfStringToInteger ratings;
	ListOfSeason seasons;
}
```

The collection keeps its default name, derived from the element types'
default names (`SetOfString`), while its elements become `Tag` records.

```rust
/// Named by its `name` option rather than by its Rust name.
#[derive(Hollow)]
#[hollow(name = "ProductionCompany")]
struct Studio {
    #[hollow(inline)]
    name: String,
}
```

```text title="Output"
ProductionCompany {
	string name;
}
```

Naming a type after what its values mean
([namespacing](../concepts/data-model.md#type-names-and-namespacing)) makes
references to it narrower and lets consumers [filter](consume.md#filtering)
it out.

!!! warning "Names must be unique"
    Two different schemas must not share a name. Describing a model whose
    types map two different schemas to one name fails with
    `model::Error::NameConflict`; two Rust types that map to the same schema
    may share it (`i32` and `u8` elements are both `Integer`). A type
    registered in a write state is checked against what is registered under
    its name: adding a value whose type maps to another schema fails with
    `write::Error::SchemaConflict`.

## Leaving fields out

`#[hollow(skip)]` leaves a field out of the data model (Java's `transient`
and `@HollowTransient`); reading a value back with `read_owned` fills it
with `Default::default()`. In `Show` above, `cache` is left out. As with
Java's mapper, which maps private fields, every field a struct declares is
mapped whatever its visibility (Go's mapping leaves unexported fields out).

### Visibility

The derive generates a handle, `ListingRef<'a>` for `Listing`, with a getter
per mapped field ([Read data](read-data.md#record-handles)). The handle has
the struct's visibility, and each getter its field's: a private field is
mapped and published like any other, but its getter is private to the
module that declares the struct, as the field is. Every mapped field's type
must be at least as visible as the struct, because the struct's
implementation of the model's traits names it; a less visible one fails
to compile with `error[E0446]` (a private type in a public interface),
reported on the derive.
Make the field's type as visible as the struct, or leave the field out
with `skip`:

```rust
/// A module that shares part of what it maps.
mod catalog {
    use hollow_native::Hollow;

    /// The handle, `ListingRef`, has the struct's visibility, and each
    /// getter its field's: `title()` is visible in the crate, `cost()` in
    /// this module only.
    #[derive(Hollow)]
    pub(crate) struct Listing {
        #[hollow(key)]
        pub(crate) id: i64,
        #[hollow(inline)]
        pub(crate) title: String,
        pub(crate) region: Region, // at least as visible as Listing
        cost: i64,
    }

    /// A field's type is at least as visible as the struct: `Region` is
    /// `pub(crate)` because `Listing` is.
    #[derive(Hollow)]
    pub(crate) struct Region {
        #[hollow(inline)]
        pub(crate) code: String,
    }

    impl Listing {
        pub(crate) fn new(id: i64, title: &str, region: &str, cost: i64) -> Listing {
            let code = region.to_owned();
            Listing {
                id,
                title: title.to_owned(),
                region: Region { code },
                cost,
            }
        }
    }

    /// What the module offers outside it for its private field.
    pub(crate) fn is_free(listing: ListingRef<'_>) -> bool {
        listing.cost() == Some(0)
    }
}
```

Code outside `catalog` reads `listing.title()` and `catalog::is_free(listing)`,
not `listing.cost()`. A consumer that needs every field, a tool for
example, reads private fields through the
[generic API](read-data.md#the-generic-api), which knows no visibility.

!!! differs "Differs from Java"
    Java's generated API makes every getter public. Here a getter is as
    visible as its field.

### Field names

A field may have any name, a Rust keyword written raw (`r#type` is `type`)
or the name of a method of a common trait (`clone`, `fmt`, `into`) included:
the getter reads the field. Three names are refused, because the handle has
methods of those names: `ordinal`, `located` and `read_owned`. Name the
Rust field otherwise and give it the Hollow name with `name`:
`#[hollow(name = "ordinal")] position: i32`.

To group fields whose values vary together into a type of their own, which
[saves memory](../concepts/data-model.md#grouping-associated-fields), declare
them as a struct and reference it.

## Lists, sets and maps

A `Vec<T>` maps to a list type, a `HashSet<T>` or `BTreeSet<T>` to a set
type, a `HashMap<K, V>` or `BTreeMap<K, V>` to a map type. A collection is
named after the default names of its element types (`ListOfSeason`,
`SetOfString`, `MapOfStringToLong`) unless `type_name` names it. Scalars
inside collections are records of the boxed types above (`Vec<i32>` is
`ListOfInteger List<Integer>`). An `Option` of a collection is null when
`None`; an empty collection is an empty collection. A list or set element,
and a map key or value, cannot be null: `Option` elements do not map, nor do
`u8` elements (`Vec<u8>` is `bytes`).

The same values always give the same blobs. A list is added in order, a
`BTreeSet` or `BTreeMap` in its order, and a `HashSet` or `HashMap` in the
order of its elements (keys) sorted by `Ord`, which their mapping therefore
requires: `Actor` derives `Ord` because `Movie` holds a `HashSet<Actor>`.
Element types without a total order, such as structs with float fields, go
in a [`SetOf<T>`][hollow_native::model::SetOf], a set added in the order of
its `Vec`, and map entries in a [`MapOf<K, V>`][hollow_native::model::MapOf].
A `SetOf` given an element twice stores it once.

```rust
/// A rating with a float, which has no total order: its sets are `SetOf`s.
#[derive(Hollow, Clone, PartialEq)]
struct Score {
    #[hollow(inline)]
    source: String,
    value: f64,
}

#[derive(Hollow)]
struct Review {
    scores: SetOf<Score>, // a set, added in the order of its Vec
    #[hollow(element(type_name = "ScoreSet", hash_key = ""))]
    history: Vec<SetOf<Score>>, // a list of sets hashed by ordinal
}
```

```text title="Output"
Score {
	string source;
	double value;
}
SetOfScore Set<Score>;
ScoreSet Set<Score>;
ListOfSetOfScore List<ScoreSet>;
Review {
	SetOfScore scores;
	ListOfSetOfScore history;
}
```

A collection nested in a collection is named, hashed and sharded by the
*part options* `element(...)`, `map_key(...)` and `map_value(...)`, which
take the options of the nested type: here the sets inside the list are
`ScoreSet`s. Java's annotations cannot shape a nested collection; schemas
can, and the [struct generator](read-data.md#structs-generated-from-schemas)
uses these options to express any of them.

!!! differs "Differs from Java"
    The order in which a set's or map's elements are added does not depend
    on hash table iteration: a `HashSet` and a `HashMap` are added sorted,
    where Java's mapper (and Go's) follows the iteration order of the hash
    table, which varies. The order is observable only in the ordinals the
    elements get, and their records are the same. A `SetOf` given equal
    elements stores them once.

### Hash keys

As with Java's object mapper, a set or map whose elements (keys) map to an
object type is hashed by default by that type's primary key or, for a type
with a single field that is not a reference (the boxed types, `Date`,
enums), by that field ([Hash keys](../concepts/data-model.md#hash-keys)).
`hash_key = "a, b.c"` declares another hash key (Java's `@HollowHashKey`),
and `hash_key = ""` none:

```rust
#[derive(Hollow)]
struct Credits {
    cast: HashSet<Actor>, // hashed by Actor's primary key
    #[hollow(type_name = "ActorsByName", hash_key = "actorName")]
    by_name: HashSet<Actor>, // hashed by name
    roles: BTreeMap<String, Actor>, // keys hashed by String's value
}
```

```text title="Output"
Actor @PrimaryKey(actorId) {
	long actorId;
	string actorName;
}
SetOfActor Set<Actor> @HashKey(actorId);
ActorsByName Set<Actor> @HashKey(actorName);
String {
	string value;
}
MapOfStringToActor Map<String,Actor> @HashKey(value);
Credits {
	SetOfActor cast;
	ActorsByName byName;
	MapOfStringToActor roles;
}
```

## Enums, dates, keys and shards

A fieldless enum with `#[derive(Hollow)]` maps as a Java enum does: to a
reference to a type named after it, with the single field `_name`, holding
the variant's name. Java's is the constant's name, so a model shared with
Java names its variants with `name`. The enum need not be `Copy` or
`Clone`; it is read back as
[`EnumRef`][hollow_native::model::EnumRef]`<'a, E>`, whose `get` gives the
variant ([Read data](read-data.md#record-handles)). `SystemTime` maps as Java's `Date`: to a
reference to `Date`, which holds the milliseconds since the epoch. On a
struct, `primary_key` gives the primary key as field paths, and `shards = N`
pins the type's [shard count](../concepts/memory-and-sharding.md#type-sharding)
(`@HollowShardLargeType`; on a collection field, `shards = N` pins the
collection type, as the annotation does on a Java collection field). `N` is
a positive power of two.

```rust
/// An enum: its type has the single field `_name`. A model shared with
/// Java names the variants as Java's constants are named.
#[derive(Hollow, Debug, PartialEq)]
enum MaturityRating {
    #[hollow(name = "G")]
    General,
    #[hollow(name = "PG")]
    ParentalGuidance,
    #[hollow(name = "R")]
    Restricted,
}

/// The primary key and the shard count, as Java's `@HollowPrimaryKey` and
/// `@HollowShardLargeType` annotations declare them on a class.
#[derive(Hollow)]
#[hollow(primary_key = "showId, number", shards = 4)]
struct Episode {
    show_id: i64,
    number: i32,
    rating: MaturityRating,
    air_date: SystemTime,
}
```

```text title="Output"
MaturityRating {
	string _name;
}
Date {
	long value;
}
Episode @PrimaryKey(showId, number) {
	long showId;
	int number;
	MaturityRating rating;
	Date airDate;
}
```

### The derive's options

On a struct:

<div class="hn-mapping" markdown>

| Java | Rust option | Effect |
| --- | --- | --- |
| `@HollowTypeName(name = "Name")` on the class | `name = "Name"` | names the type |
| `@HollowPrimaryKey(fields = {"a", "b.c"})` | `primary_key = "a, b.c"` | the primary key as field paths (not with `key` fields) |
| `@HollowShardLargeType(numShards = N)` | `shards = N` | pins the type's shard count |
| (none) | `handle = "Ident"` | names the generated handle type (default: the struct's name followed by `Ref`) |
| (none) | `crate = "path"` | the path of `hollow_native` in the expansion, for a crate renamed or re-exported |

</div>

On a field:

<div class="hn-mapping" markdown>

| Java | Rust option | Applies to | Effect |
| --- | --- | --- | --- |
| the Java field's name | `name = "field"` | any field | names the field |
| `@HollowPrimaryKey` | `key` | scalars, strings, bytes, enums, dates, and their `Option`s | part of the primary key, in field order |
| `@HollowInline` | `inline` | strings, `Option`s of scalars | stored in the record |
| `@HollowTypeName` | `type_name = "Name"` | referenced fields | names the referenced type |
| `@HollowCollectionTypeName` | `element_type_name = "Name"` | lists, sets | names the element type |
| `@HollowMapTypeName` | `key_type_name = "Name"`, `value_type_name = "Name"` | maps | name the key and value types |
| `@HollowHashKey` | `hash_key = "a, b.c"` | sets, maps | the hash key (`""` for none) |
| `@HollowShardLargeType` | `shards = N` | lists, sets, maps | pins the collection type's shard count |
| (none) | `element(...)`, `map_key(...)`, `map_value(...)` | collections of collections | the options of the nested type |
| `transient`, `@HollowTransient` | `skip` | any field | leaves the field out |

</div>

On an enum, `name` and `crate`, as on a struct; on a variant, `name`, the
`_name` it is written as. Field paths are one string with commas, or a list
of strings (`primary_key = ["a", "b.c"]`) for field names with commas or
spaces. Any other option, an option given twice, or an option on an item it
does not apply to is a compile error, so that a misspelt option does not
silently change the data model. The [`model`][hollow_native::model]
documentation has the grammar, with every error the derive reports.

## Schema text

A data model can also be declared in Hollow's
[schema language](../reference/schema-language.md), as Java's
`HollowSchemaParser` reads it. [`schema::parse_all`][hollow_native::schema::parse_all]
parses a document, and
[`initialize_data_model`][hollow_native::producer::Producer::initialize_data_model]
gives the schemas to a producer:

```rust
const MOVIE_SCHEMA_TEXT: &str = "
Movie @PrimaryKey(id) {
    long id;
    string title;
    int releaseYear;
    SetOfActor actors;
}

SetOfActor Set<Actor> @HashKey(actorId);

Actor @PrimaryKey(actorId) {
    long actorId;
    string actorName;
}
";

fn new_producer_from_schema_text(
    publisher: impl Publisher + 'static,
) -> Result<Producer, Box<dyn Error>> {
    let schemas = schema::parse_all(MOVIE_SCHEMA_TEXT)?;
    let mut producer = Producer::builder(publisher).build()?;
    producer.initialize_data_model(&schemas)?;
    Ok(producer)
}
```

These are the schemas the `Movie` struct maps to, so this producer accepts
`Movie` values from `writer.add`. A value whose type maps to a different
schema for a type the data model declares is refused. Schema text is also
the input of the [struct generator](read-data.md#structs-generated-from-schemas),
and a way to declare a data model independently of the code that produces it.

[`Schema::parse`][hollow_native::schema::Schema::parse] parses one schema,
with the rules of Java's `HollowSchemaParser`; a schema displays the way
Java's `HollowSchema.toString` writes it, so the text round-trips between
the implementations. Schemas can also be built in code with
`ObjectSchema::new`, `ListSchema::new`, `SetSchema::new` and
`MapSchema::new`, which refuse what Hollow cannot represent. A data model
that Rust types cannot express is declared this way and populated with the
[low-level write API](add-records.md#the-low-level-write-api).

## Circular references

Hollow does not support circular references. A derived struct that
references itself, directly or through other types
(`struct Node { next: Option<Box<Node>> }`), does not compile: its typed view
would contain itself, and the compiler reports an overflow evaluating the
type's `TypeView`. A hand-written implementation of the model's traits that
references itself is refused when the model is described, with
`model::Error::CircularReference` naming the cycle, as Java's object mapper
refuses one.

## Changing a data model

Adding and removing types, and adding and removing fields, are
[compatible changes](../concepts/evolution.md#compatible-changes). A
consumer following deltas keeps its loaded schema and skips new types and
fields. A removed field or type can still have old values until the
consumer loads a new snapshot. Changing a field's Rust type so that it maps
to another Hollow
field type, or changing its `key`, `primary_key` or `hash_key` options, is
[incompatible](../concepts/evolution.md#incompatible-changes).

Like Java, the producer refuses to restore a field whose Hollow type
changed under the same name (`write::Error::PriorState`). This includes changing
the target of a reference with `type_name`. Give the new field a new name.

Adding `element_type_name`, `key_type_name` or `value_type_name` to an existing
collection can change its element, key or value type. If the collection
keeps its name, the default integrity check rejects that change or a
change to its hash key on the next cycle that publishes a version.
[Evolving a data model](../concepts/evolution.md) explains how to roll out
an incompatible change.
