# Read data

A consumer holds a data set in Hollow's compact encoding, not as Rust
values. This page shows the two ways to read it: through the typed handles
`#[derive(Hollow)]` generates for a data model (from your own structs, or
from structs generated from schema text), and generically through the
module [`read`][hollow_native::read], which needs no types. After it you
know what the derive generates, what each call costs, how long a handle
stays valid, and when the generic API is the better choice.
{ .hn-lead }

Both read *records* of *types* as described in
[Data model and schemas](../concepts/data-model.md), and address records by
[ordinal](../concepts/records-and-ordinals.md#ordinals).

## The typed API

`#[derive(Hollow)]` on a struct generates, next to the mapping, its typed
read API. For the movie model:

<div class="hn-mapping" markdown>

| Java (generated `MovieAPI`) | Rust | What it is |
| --- | --- | --- |
| `MovieAPI`, `new MovieAPI(engine)` | `View<Movie>`, `Model::<Movie>::new()?.bind(&state)` | The typed API of one state |
| `withGeneratedAPIClass`, `getAPI()` | `consumer.attach(model)`, `bundle.get(&attachment)` | A view per version of a consumer |
| `Movie` (a `HollowObject`) | `MovieRef<'a>` | A record handle with a getter per field |
| `SetOfActor` (a `HollowSet`) | `SetRef<'a, Actor>` | A collection handle; `ListRef`, `MapRef` for lists and maps |
| `getMovie(ordinal)`, `getAllMovie()` | `view.get(ordinal)`, `view.all()` | A record by ordinal, every record |
| `getMovieTypeAPI()`, `MovieTypeAPI` | `View<Movie>` itself (`len`, `get`, `all`) | The type API |
| `Movie.uniqueIndex`, `MoviePrimaryKeyIndex` | `PrimaryKeyIndex<Movie>`, attached with `consumer.attach(movies.primary_key_index())` | The typed primary key index |
| `UniqueKeyIndex.from`, `HashIndex.from` | `UniqueIndex<Movie>`, `model::HashIndex<Movie>`, attached with `movies.unique_index(...)`, `movies.hash_index(...)` | Indexes over other fields ([Index and query](index-and-query.md)) |
| `HollowObjectMapper.readHollowRecord` | `movie.read_owned()` | The record as an owned `Movie` |

</div>

A [`Model`][hollow_native::model::Model] describes the type and every type
it references once, and is cheap to clone; `bind` resolves, for one
[`ReadState`][hollow_native::read::ReadState], each type's state and each
field's position once, and returns a [`View`][hollow_native::model::View].
Binding never fails: a type the state does not hold binds to nothing and
reads as having no records, a field it does not hold, or holds with
another type, reads as null, and a collection type it holds with other
element, key or value types reads as absent (its handles are empty), as
Java's generated API reads a missing type. A `SetOfActor` whose elements
are, in the data, another type than `Actor` is not read as actors.

!!! differs "Differs from Java"
    The typed API is derived from Rust types rather than generated as
    classes: getters return `Option` and have no `get` prefix, and a handle
    borrows the version it reads, so it cannot outlive it.

### Record handles

A record handle such as `MovieRef<'a>` is a `Copy` value of four words: a
reference to its type's bound view and where its record is. Getting a
handle allocates nothing, and each getter is one read of the encoded data
in place, with no lookup by name, no allocation and no type check: reading
every field through handles costs what reading by position costs, as
measured on the parity suite's performance data set. Every getter returns
an `Option`, `None` for a null field or one the data does not have. A
reference returns the handle of the referenced record, and a collection
handle iterates its elements' handles:

```rust
fn print_cast(out: &mut impl Write, movie: MovieRef<'_>) -> std::io::Result<()> {
    let title = movie.title().map(|t| t.to_string()).unwrap_or_default();
    let Some(actors) = movie.actors() else {
        return writeln!(out, "{title} has no cast");
    };
    writeln!(out, "{title} ({} actors):", actors.len())?;
    for actor in actors.iter() {
        if let Some(name) = actor.actor_name() {
            writeln!(out, "- {name}")?;
        }
    }
    Ok(())
}
```

```text title="Output"
Event Horizon (2 actors):
- Laurence Fishburne
- Sam Neill
```

!!! note "Hollow objects are hollow"
    The name Hollow comes from these handles: they look like records with
    fields, but hold no data of their own; each getter reads the data set.

"Where its record is" is one of two things. A handle that `view.all()`
hands out holds its record *located*: the shard and the place of its fields
in the encoded data, found once by the iteration. A handle from anywhere
else (a reference field, a collection's elements, `view.get(ordinal)`, an
index's `find`) holds the record's ordinal, and each getter locates the
record before reading its field, so that following a reference only to
read its ordinal, or a single field, does no extra work. To read several
fields of such a handle, locate it once with `located()`:

```rust
/// A movie found by its key. An index hands out a handle holding the
/// record's ordinal: `located` finds the record once for the fields read.
fn print_movie(
    out: &mut impl Write,
    by_id: &PrimaryKeyIndex<Movie>,
    id: i64,
) -> std::io::Result<()> {
    let Some(movie) = by_id.find(id).map(MovieRef::located) else {
        return writeln!(out, "no movie {id}");
    };
    let title = movie.title().map(|t| t.to_string()).unwrap_or_default();
    let year = movie.release_year().unwrap_or_default();
    writeln!(out, "{title} ({year})")
}
```

```text title="Output"
Event Horizon (1997)
```

The saving is the locating each further getter would repeat: measured on a
referenced struct of six fields, `read_owned`, which reads every field,
is 12% faster through `located()`.

What a getter returns, by the Rust type of its field:

| Field type | Getter returns |
| --- | --- |
| `bool` | `Option<bool>` |
| `i32`, `i16`, `i8`, `u16`, `u8` | `Option<i32>`, the stored `int` |
| `i64`, `u32`, `u64` | `Option<i64>`, the stored `long` |
| `f32`, `f64` | `Option<f32>`, `Option<f64>` |
| `Vec<u8>` | `Option<&'a [u8]>` |
| `String` | `Option<HollowStr<'a>>`, through the `String` record or inline |
| `SystemTime` | `Option<SystemTime>` |
| a struct `T` | `Option<TRef<'a>>`, its handle |
| an enum `E` | `Option<EnumRef<'a, E>>` |
| `Vec<T>` | `Option<ListRef<'a, T>>` |
| `HashSet<T>`, `BTreeSet<T>`, `SetOf<T>` | `Option<SetRef<'a, T>>` |
| `HashMap<K, V>`, `BTreeMap<K, V>`, `MapOf<K, V>` | `Option<MapRef<'a, K, V>>` |
| `Option<X>`, `Box<X>`, `Arc<X>` | as `X` |

Conventions of the generated code:

* The handle of `Movie` is `MovieRef` (the struct's `handle` option names it
  otherwise), with the struct's visibility, and each getter has its field's
  visibility: a private field's getter is private to the struct's module
  ([Visibility](model-data.md#visibility)). Getters are named after the
  struct's fields (`release_year()`), with no `get` prefix; the handle's
  own methods are `ordinal()`, `located()` and `read_owned()`, names no
  field may take.
* A string is a [`HollowStr`][hollow_native::read::HollowStr], a view of the
  stored text: it compares with a `&str` (`title == "Inception"`, Java's
  `isStringFieldEqual`), hashes and prints without building a `String`, and
  converts to one with `to_string` or `to_string_lossy`.
* Lists have `len`, `get(i)` and `iter`; sets have `len`, `iter`,
  `contains` and `find` by hash key; maps have `len`, `iter`, `get` and
  `find` by hash key ([Hash key lookups](index-and-query.md#hash-key-lookups)).
  Sets and maps iterate in Hollow's bucket order, as in Java.
* An enum handle's `get()` returns the variant, or `None` for a name no
  variant has (a newer producer's).

### Owned values

[`read_owned`][hollow_native::model::HollowType::read_owned] turns a handle
back into a value of its Rust type, allocating its strings and collections
(Java's `HollowObjectMapper.readHollowRecord`), for code that wants owned
values:

```rust
fn movies_from(view: &View<Movie>, year: i32) -> Result<Vec<Movie>, Box<dyn Error>> {
    let mut movies = Vec::new();
    for movie in view.all().filter(|m| m.release_year() == Some(year)) {
        movies.push(movie.read_owned()?);
    }
    Ok(movies)
}
```

It checks what it converts: an `int` that does not fit an `i16` field is
`model::Error::OutOfRange`, and a null in a field that is not an `Option`
is `model::Error::Null` (data from another producer may hold either).
Fields the struct skips are filled with `Default::default()`.

### Handles and versions

A handle borrows the view it came from (`MovieRef<'a>`), and a view reads
one version for as long as it lives; the view itself is borrowed from the
consumer's bundle. The compiler therefore keeps a handle from outliving the
version it reads: it can be used for the length of a request, and never sees
a partially applied delta. Java needed [object longevity](consume.md#consistent-reads)
to make long-held references safe; in Rust they cannot dangle by
construction. To keep data beyond the request, keep the bundle (which keeps
the whole version in memory) or copy what you need out with `read_owned`.

### The type API

A [`View<Movie>`][hollow_native::model::View] covers the type's records:
`len`, `get(ordinal)`, `all()`, and `state()`, the
[`ReadState`][hollow_native::read::ReadState] it reads.

```rust
pub(crate) fn count_movies_from(view: &View<Movie>, year: i32) -> usize {
    view.all()
        .filter(|movie| movie.release_year() == Some(year))
        .count()
}
```

In Java the type API also reads fields by ordinal, to avoid allocating a
`HollowObject` per record in tight loops. Rust handles allocate nothing, so
there are no field accessors by ordinal on the view; iterate handles
instead. `all()` hands out handles whose records are already located, so
that each getter reads without locating the record again.

## Structs generated from schemas

A consumer that has only the data model's schema text generates structs
for the derive with [`codegen::generate`][hollow_native::codegen::generate],
from a build script ([Walkthrough](walkthrough.md#generating-structs-for-a-consumer)
shows one); the derive then gives them the same typed API. For
`movie.hollow` it generates `Actor` and `Movie`:

```text title="Output"
pub struct Movie {
    #[doc = "`long id`"]
    #[hollow(key, inline)]
    pub id: Option<i64>,
    #[doc = "`string title`"]
    #[hollow(inline)]
    pub title: Option<String>,
    #[doc = "`int releaseYear`"]
    #[hollow(inline)]
    pub release_year: Option<i32>,
    #[doc = "`SetOfActor actors`"]
    pub actors: Option<::hollow_native::model::SetOf<Actor>>,
}
```

The rules, which the [`codegen`][hollow_native::codegen] documentation
gives in full:

* Every object type is a struct, the conventional one-field types
  (`String`, `Integer`, ...) included, so that every reference reads as a
  handle with its ordinal; `String` is generated as `HString`. Read the text
  of a `String` reference through its handle: `movie.tagline().and_then(|t| t.value())`.
* Every field is an `Option`, since Hollow fields can always be null; a
  list is a `Vec`, a set a `SetOf`, a map a `MapOf`, so that no element needs
  `Ord` or `Hash`.
* Options are written only where the derive's default would map
  differently (a collection's name, a hash key), so that the structs map
  back to exactly the schemas they were generated from.
* Struct names are the type names in upper camel case and field names the
  schema's in snake case, with collisions resolved by the identifier
  claimed later; the Hollow name is given with `name = "..."` wherever the
  default would not give it back. [`codegen::names`][hollow_native::codegen::names]
  reports what each type and field is called.
* Names reach the output only inside escaped string literals, so a schema
  read from an untrusted blob cannot inject code, and the generated
  documentation renders any name, Markdown or HTML in it included, as
  text.
* A data model too deep to compile is refused rather than generated: with
  Rust's default recursion limit, the derive's nested views compile for a
  chain of about 30 references through structs, so `generate` refuses a
  chain longer than `Config::max_depth` (24 by default) with
  `codegen::Error::TooDeep`, and a field whose Rust type would nest more
  than 256 collections with `codegen::Error::TooLarge`. A deeper model
  raises `max_depth` and the `recursion_limit` of the crate that includes
  the output.

Java's generator options have no counterpart: the generated API is the
derive's (the package and API class names are the module you include the
output in, and `View<Root>` is the API), there are no `...AsString`
shortcuts (read `value` through the handle), and getters are the snake-case
field names (no getter prefix, no `is` prefix for booleans).

`Config::allow_missing_types` generates a type the schemas reference but do
not hold, as a struct without fields: the schemas of a filtered consumer's
state reference the types the filter left out.

## The generic API

The module [`read`][hollow_native::read] reads any data set by type and
field names, with no Rust types; it is Java's generic object API
(`GenericHollowObject` and friends) in a lower-level form.
[`ReadState::object_type`][hollow_native::read::ReadState::object_type]
returns an object type's state, and `set_type`, `list_type` and `map_type`
the others. An [`ObjectState`][hollow_native::read::ObjectState] reads fields
by ordinal and position (`read_int`, `read_str`, `read_ref`, ...), each
returning an `Option`; a list, set or map state gives a record view whose
iterators allocate nothing:

```rust
fn print_cast_generic(
    out: &mut impl Write,
    state: &ReadState,
    movie: Ordinal,
) -> Result<(), Box<dyn Error>> {
    let movies = state.object_type("Movie").ok_or("no Movie type")?;
    let sets = state.set_type("SetOfActor").ok_or("no SetOfActor type")?;
    let actors = state.object_type("Actor").ok_or("no Actor type")?;
    let title = movies.field_index("title").ok_or("no title field")?;
    let cast = movies.field_index("actors").ok_or("no actors field")?;
    let actor_name = actors
        .field_index("actorName")
        .ok_or("no actorName field")?;

    let title = movies.read_str(movie, title).ok_or("no title")?;
    let Some(set) = movies.read_ref(movie, cast).and_then(|s| sets.record(s)) else {
        return Ok(()); // null: no cast
    };
    for actor in set.iter() {
        if let Some(name) = actors.read_str(actor, actor_name) {
            writeln!(out, "{title} stars {name}")?;
        }
    }
    Ok(())
}
```

```text title="Output"
Event Horizon stars Laurence Fishburne
Event Horizon stars Sam Neill
```

A field is read by its position in the type's schema, looked up once with
`field_index`. A read checks that the ordinal is populated and the position
is a field of the expected type, and returns `None` otherwise: nothing in
the generic API panics on a wrong name or ordinal. An
[`ObjectRecord`][hollow_native::read::ObjectRecord] (`state.record(ordinal)`)
locates a record once for reads of several of its fields, and a
[`Column`][hollow_native::read::Column] checks once that a field exists with
the expected type and then reads it by ordinal with a static Rust type,
which is what the typed handles use:

```rust
fn sum_release_years(state: &ReadState) -> Result<i64, Box<dyn Error>> {
    let movies = state.object_type("Movie").ok_or("no Movie type")?;
    let year: Column<i32> = Column::new(movies, "releaseYear")?;
    let mut sum = 0;
    for ordinal in movies.populated_ordinals() {
        if let Some(y) = year.get(ordinal) {
            sum += i64::from(y);
        }
    }
    Ok(sum)
}
```

`read_value` reads any field as a [`FieldValue`][hollow_native::read::FieldValue],
for code that does not know the data model. The generic API suits tools,
data models that are only known at run time, and code that reads a few
fields of a large model. For application code the typed API is easier to
use correctly, since the compiler checks type and field names that the
generic API only finds out about at run time.

To render a record and its references as text or JSON, use
`stringifier::object` or `stringifier::object_json`
([Printing records](tools.md#printing-records)).
