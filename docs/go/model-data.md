# Model your data

In Go, a data model is declared as structs with `hollow` struct tags, or as
schema text. This page gives the full mapping from Go types to Hollow schemas,
every tag option, the values the mapping refuses, and how struct changes
affect existing consumers. After it you can declare a data model and predict
the schemas the producer will publish.
{ .hn-lead }

The concepts behind it, types, schemas, references, primary keys and hash
keys, are explained in [Data model and schemas](../concepts/data-model.md).

## Structs map to object schemas

A struct maps to an object type named after the struct. Each exported field
becomes a field; the `hollow` tag sets the field's name (by default the Go
name with its first letter in lower case) and options after a comma.
[`write.StructSchemas`][write.StructSchemas] returns the schemas a struct maps
to, and [`schema.Schema`][schema.Schema]'s `String` method renders each in
Hollow's [schema language](../reference/schema-language.md). The examples on
this page print them with this helper:

```go
func printSchemas(w io.Writer, prototype any) error {
	schemas, err := write.StructSchemas(prototype)
	if err != nil {
		return err
	}
	for _, s := range schemas {
		fmt.Fprintln(w, s.String())
	}
	return nil
}
```

## Field types

Each Go type maps by default as the corresponding Java type does with Java's
`HollowObjectMapper`, so a Go struct and a Java class with the same fields map
to the same schema (the parity suite checks this, as `produce/object-mapper`):

<div class="hn-mapping" markdown>

| Java field type | Go field type | Hollow field (default) | Null |
| --- | --- | --- | --- |
| `int` | `int32` | `int` | never |
| `short`, `byte`, `char` | `int16`, `int8`, `uint16` | `int` | never |
| (none) | `uint8` | `int` | never |
| `long` | `int64` | `long` | never |
| (none) | `int`, `uint32`, `uint64`, `uint` | `long` | never |
| `boolean` | `bool` | `boolean` | never |
| `float`, `double` | `float32`, `float64` | `float`, `double` | never |
| `byte[]` | `[]byte` | `bytes` | nil |
| `String` | `string` | reference to `String { string value; }` | never |
| `String` | `*string` | reference to `String` | nil |
| `Integer`, `Long`, `Boolean`, ... | `*int32`, `*int64`, `*bool`, ... | reference to `Integer`, `Long`, `Boolean`, ... | nil |
| `Date` | `time.Time`, `*time.Time` | reference to `Date { long value; }` | nil pointer |
| an `enum` | a string type with a `HollowEnum` method | reference to `<Type> { string _name; }` | nil pointer |
| a class | a struct, a pointer to a struct | reference to the struct's type | nil pointer |
| `List`, `Set`, `Map` | a slice, a map | reference to a [collection type](#lists-sets-and-maps) | nil |

</div>

A referenced scalar becomes a record of a one-field *boxed* type named after
the Java type: `Integer` (for `int32` and `uint8`), `Long` (`int64`, `int`,
`uint32`, `uint64`, `uint`), `Short` (`int16`), `Byte` (`int8`), `Character`
(`uint16`), `Boolean`, `Float`, `Double` and `String`. `uintptr`, arrays,
channels, functions, interfaces and complex numbers are refused.

Two tag options choose the other placement, as `@HollowInline` does in Java:
`inline` stores a string, or the value a pointer points to, in the record (a
nil pointer is null), and `reference` makes a scalar a reference to its boxed
type.

```go
type Measurement struct {
	Count    int32   `hollow:"count"`
	Total    int64   `hollow:"total"`
	Ratio    float32 `hollow:"ratio"`
	Precise  float64 `hollow:"precise"`
	Valid    bool    `hollow:"valid"`
	Label    string  `hollow:"label"`             // a reference to String
	Code     string  `hollow:"code,inline"`       // stored in the record
	Payload  []byte  `hollow:"payload"`           // nil is null
	Optional *int32  `hollow:"optional"`          // a reference to Integer; nil is null
	Inlined  *int32  `hollow:"inlined,inline"`    // stored in the record; nil is null
	Counted  int32   `hollow:"counted,reference"` // a reference to Integer
}
```

```text title="Output"
String {
	string value;
}
Integer {
	int value;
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
	Integer optional;
	int inlined;
	Integer counted;
}
```

A field that is not a pointer is never null: a zero `int32` is stored as 0.
Use a pointer for a field that can be absent; the generated API's getters
report a null as `ok == false`.

### Values are stored unchanged or refused

Every Go integer kind maps to a field that holds all its values, so nothing
is truncated: `int`, which has 64 bits on most platforms, and `uint32` map to
`long`. Values that a field cannot hold make `AddStruct` (and `state.Add`)
return an error instead of storing something else:

* Hollow stores the minimum `int32` and `int64` values as null, as Java does.
  An `int32` field holding `math.MinInt32`, or an `int64` or `int` field
  holding `math.MinInt64`, is refused; use a nil pointer for null.
* A `uint64` or `uint` above `math.MaxInt64` does not fit in a `long` and is
  refused.
* A `time.Time` with a sub-millisecond part is refused, because a `Date`
  holds milliseconds; truncate it with `Truncate(time.Millisecond)`.

!!! differs "Differs from Java"
    Java's object mapper stores the minimum `int` and `long` values as null
    silently, where Go refuses them. It also stores null for NaN in `float`
    and `double` fields, and for `Short.MIN_VALUE`, `Byte.MIN_VALUE` and
    `'\u0000'`; Go stores a NaN `float32` or `float64` as NaN, and the
    minimum `int16`, `int8` and `uint16` values as themselves.

## Primary keys

The `key` option makes a field part of the type's
[primary key](../concepts/data-model.md#primary-keys). With several `key`
fields the key is compound, in field order, and a key field that references
another type expands to that type's key when it has a single field:

```go
type ShowRating struct {
	Show    Show   `hollow:"show,key"`
	Country string `hollow:"country,key"`
	Value   string `hollow:"value"`
}
```

```text title="Output"
ShowRating @PrimaryKey(show, country) {
	Show show;
	String country;
	String value;
}
```

Here the key field `show` expands to `show.id`, since `Show` has the single
key field `id`, and `country` to `country.value`, the only field of `String`
(see [Field paths](../concepts/indexes.md#field-paths)). A `HollowPrimaryKey`
method ([below](#enums-dates-keys-and-shards)) declares a key as explicit
field paths instead.

Keys are not enforced, and key fields must not be null: add a
`DuplicateDataDetectionValidator` and a `NullPrimaryKeyFieldValidator` to
reject states that break either rule ([Validate](validate.md#the-shipped-validators)).

## Inlined and referenced fields

Strings are [referenced by default](../concepts/data-model.md#inlined-and-referenced-values),
as in Java, and every string field of the data model then shares the one type
`String`. A field whose values repeat across many records, such as award
names, is worth its own type, which `type=` names:

```go
type Award struct {
	Name    string `hollow:"name,type=AwardName"`
	MovieID int64  `hollow:"movieId"`
	ActorID int64  `hollow:"actorId"`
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
as `Actor.ActorName` is in the model of the [Walkthrough](walkthrough.md).

## Type names

A type is named after its struct by default, and a collection after its
element types (`ListOfSeason`, `SetOfActor`, `MapOfStringToInteger`). Options
choose other names, as Java's `@HollowTypeName`, `@HollowCollectionTypeName`
and `@HollowMapTypeName` do:

* `type=Name` on a reference field names the referenced type (Java's
  `@HollowTypeName` on a field);
* `elemtype=Name` on a slice names its element type
  (`@HollowCollectionTypeName`);
* `keytype=Name` and `valuetype=Name` on a map name its key and value types
  (`@HollowMapTypeName`);
* a struct, or a scalar type, with a method `HollowTypeName() string` is
  named by it (`@HollowTypeName` on a class).

```go
type Show struct {
	ID       int64            `hollow:"id,key"`
	Category Category         `hollow:"category,type=Genre"`
	Tags     []string         `hollow:"tags,set,elemtype=Tag"`
	Ratings  map[string]int32 `hollow:"ratings,keytype=Region,valuetype=Rating"`
	Seasons  []Season         `hollow:"seasons"`
	Cache    []byte           `hollow:"-"` // not part of the data model
	notes    string           // unexported: not part of the data model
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

```go
// Studio is named by its HollowTypeName method rather than by its Go name.
type Studio struct {
	Name string `hollow:"name,inline"`
}

func (Studio) HollowTypeName() string { return "ProductionCompany" }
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
    Two different schemas must not share a name. `write.StructSchemas` and
    `InitializeDataModelFromStructs` map all the structs they are given
    together and return an error naming both Go types when two of them map
    to different schemas under one name. Different Go types that map to the
    same schema can share a name (an `int32` and a `uint8` are both
    `Integer`). Structs mapped separately, as `AddStruct` maps each record's
    type, are checked when their types are registered: adding a record of a
    conflicting type fails with "type ... is already registered with a
    different schema".

## Leaving fields out

Unexported fields and fields tagged `hollow:"-"` are not part of the data
model (Java's `transient` and `@HollowTransient`). In `Show` above, `Cache`
and `notes` are left out. The fields of an embedded struct are promoted into
the embedding struct, as `encoding/json` promotes them (and as Java maps the
fields a class inherits), unless the tag names the embedded field.

To group fields whose values vary together into a type of their own, which
[saves memory](../concepts/data-model.md#grouping-associated-fields), declare
them as a struct and reference it.

## Lists, sets and maps

A slice maps to a list type, or to a set type with the `set` option; a map to
a map type. A collection is named after the default names of its element
types (`ListOfSeason`, `SetOfString`, `MapOfStringToLong`) unless `type=`
names it. Scalars inside collections become records of the boxed types
above. A nil slice or map is a null reference; an empty one is an empty
collection. A list or set element, and a map key or value, cannot be null: a
pointer element maps as what it points to, and a nil one is refused.

### Hash keys

As with Java's object mapper, a set or map whose elements (keys) map to an
object type is hashed by default by that type's primary key or, for a type
with a single field that is not a reference (the boxed types, `Date`, enums),
by that field ([Hash keys](../concepts/data-model.md#hash-keys)). The `hash`
option declares another hash key, field paths joined with `+` (Java's
`@HollowHashKey`), and `hash=` declares none:

```go
type Credits struct {
	Cast   []Actor          `hollow:"cast,set"`                                    // hashed by Actor's primary key
	ByName []Actor          `hollow:"byName,set,type=ActorsByName,hash=actorName"` // hashed by name
	Roles  map[string]Actor `hollow:"roles"`                                       // keys hashed by String's value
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

A string type with a method `HollowEnum()` maps as a Java enum does: to a
reference to a type named after it, with the single field `_name`.
`time.Time` maps as Java's `Date`: to a reference to `Date`, which holds the
milliseconds since the epoch. Methods also declare what Java declares with
class annotations: `HollowPrimaryKey() []string` gives the primary key as
field paths (`@HollowPrimaryKey`, for a key that reaches into referenced
types or is not in field order), and `HollowNumShards() int` pins the type's
[shard count](../concepts/memory-and-sharding.md#type-sharding)
(`@HollowShardLargeType`; on a slice or map field the `shards=N` option pins
the collection type, as the annotation does on a Java collection field).

```go
// MaturityRating is an enum: its HollowEnum method makes it map as a Java
// enum does.
type MaturityRating string

func (MaturityRating) HollowEnum() {}

type Episode struct {
	ShowID  int64          `hollow:"showId"`
	Number  int32          `hollow:"number"`
	Rating  MaturityRating `hollow:"rating"`
	AirDate time.Time      `hollow:"airDate"`
}

// The primary key and the shard count, as Java's @HollowPrimaryKey and
// @HollowShardLargeType annotations declare them on a class.
func (Episode) HollowPrimaryKey() []string { return []string{"showId", "number"} }
func (Episode) HollowNumShards() int       { return 4 }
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

### Tag options

<div class="hn-mapping" markdown>

| Java | Go option | Applies to | Effect |
| --- | --- | --- | --- |
| `@HollowPrimaryKey` | `key` | any field | part of the primary key, in field order |
| `@HollowInline` | `inline` | strings, pointers to scalars | stored in the record |
| (a boxed field) | `reference` | scalars | a reference to the boxed type |
| `@HollowTypeName` | `type=Name` | referenced fields | names the referenced type |
| `Set<E>` | `set` | slices | a set instead of a list |
| `@HollowCollectionTypeName` | `elemtype=Name` | slices | names the element type |
| `@HollowMapTypeName` | `keytype=Name`, `valuetype=Name` | maps | name the key and value types |
| `@HollowHashKey` | `hash=a+b.c` | sets, maps | the hash key (`hash=` for none) |
| `@HollowShardLargeType` | `shards=N` | slices, maps | pins the collection type's shard count |
| `@HollowTransient` | `-` (as the whole tag) | any field | leaves the field out |

</div>

Any other option is an error, so that a misspelt option (`kye`) does not
silently change the data model.

## Schema text

A data model can also be declared in Hollow's
[schema language](../reference/schema-language.md), as Java's
`HollowSchemaParser` reads it. [`schema.ParseAll`][schema.ParseAll] parses a
document, and `InitializeDataModel` gives the schemas to a producer:

```go
const movieSchemaText = `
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
`

func newProducerFromSchemaText(publisher producer.Publisher) (*producer.Producer, error) {
	schemas, err := schema.ParseAll(movieSchemaText)
	if err != nil {
		return nil, err
	}
	p, err := producer.New(publisher)
	if err != nil {
		return nil, err
	}
	if err := p.InitializeDataModel(schemas...); err != nil {
		return nil, err
	}
	return p, nil
}
```

These are the schemas the `Movie` struct maps to (its string fields are
`inline`), so this producer accepts `Movie` records from `state.Add`. A
record whose struct maps to a different schema for a type the data model
declares is rejected. Schema text is also the input of
[`hollow-codegen`](read-data.md#generating-the-api), and a way to declare a
data model independently of the code that produces it.

[`schema.Parse`][schema.Parse] parses one schema, with the rules of Java's
`HollowSchemaParser`; `Schema.String` renders a schema the way Java's
`HollowSchema.toString` does, so the text round-trips between the two
implementations. Schemas can also be built in code with `schema.Object`,
`schema.List`, `schema.Set` and `schema.Map`, which validate what they build.
A data model that structs cannot express, such as a set hashed by a field
that is not its elements' primary key, is declared this way and populated
with the [low-level write API](add-records.md#the-low-level-write-api).

## Circular references

Hollow does not support circular references. The struct mapping refuses a
struct that references itself, directly or through other types, with an
error that shows the cycle, for example
`circular reference docsite.Node.Next -> docsite.Node`, as Java's object
mapper does.

## Changing a data model

Adding and removing structs, and adding and removing fields, are
[compatible changes](../concepts/evolution.md#compatible-changes): a
consumer whose generated API predates them ignores types and fields it does
not know, reads a removed field as null (`ok == false`), and sees a removed
type as having no records. Changing a field's Go type so that it maps to
another Hollow field type, or changing its `key` or `hash` options, is
[incompatible](../concepts/evolution.md#incompatible-changes).

Like Java, the producer refuses to restore a field whose Hollow type
changed under the same name (`write.ErrIncompatibleSchema`). This includes changing
the target of a reference with `type=`. Give the new field a new name.

Adding `elemtype=`, `keytype=` or `valuetype=` to an existing
collection can change its element, key or value type. If the collection
keeps its name, the default integrity check rejects that change or a
change to its hash key on the next cycle that publishes a version.
[Evolving a data model](../concepts/evolution.md) explains how to roll out
an incompatible change.
