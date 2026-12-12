# Index and query

This page shows how to find records by key in Rust instead of iterating over
a whole type: typed indexes attached to a consumer, unique and compound
keys, hash indexes and selecting another type, lookups inside sets and maps
by their hash key, scans for occasional queries, and the generic indexes
that work on any state. After it you can attach the indexes a service needs
at startup and query them per request.
{ .hn-lead }

[Indexes and queries](../concepts/indexes.md) explains the kinds of index and
the *field paths* they key on. All indexes here hold
[ordinals](../concepts/records-and-ordinals.md#ordinals) and read key values
from the data set itself, so they are small. A lookup takes `&self`, takes
no lock and allocates nothing, for any key, non-ASCII strings included.

## The data model

The examples use the model from the [Walkthrough](walkthrough.md): movies
with a primary key `id` and a set of actors, each with a primary key
`actorId`.

```rust
#[derive(Hollow, Clone, Debug, PartialEq)]
pub struct Movie {
    /// The movie's id, its primary key.
    #[hollow(key)]
    pub id: i64,
    /// The title, stored in the record.
    #[hollow(inline)]
    pub title: String,
    /// The year of release.
    pub release_year: i32,
    /// The cast: a reference to a set of `Actor` records.
    pub actors: HashSet<Actor>,
}
```

The data set holds three movies: The Matrix (1999), Event Horizon (1997) and
John Wick (2014); Keanu Reeves acts in two of them.

## Indexes attached to a consumer

Indexes are values: each is built over one
[`ReadState`][hollow_native::read::ReadState], which it holds, and answers
for that state alone. A service attaches the indexes it needs to its
consumer once, at startup and before the first refresh: a
[`Model`][hollow_native::model::Model] gives the attachment of each typed
index ([`primary_key_index`][hollow_native::model::Model::primary_key_index],
[`unique_index`][hollow_native::model::Model::unique_index],
[`hash_index`][hollow_native::model::Model::hash_index] and
[`hash_index_with_select`][hollow_native::model::Model::hash_index_with_select]),
and [`Consumer::attach`][hollow_native::consumer::Consumer::attach] registers
it. Every bundle the consumer publishes then carries each index built for
its version, so the index and the records it returns always read the same
state ([Attachments](consume.md#attachments)):

```rust
/// The indexes a service attaches to its consumer once, at startup, and
/// reads from each request's bundle.
struct MovieIndexes {
    by_id: Attachment<PrimaryKeyIndex<Movie>>,
    by_title: Attachment<UniqueIndex<Movie>>,
    by_title_and_year: Attachment<UniqueIndex<Movie>>,
    by_actor_name: Attachment<model::HashIndex<Movie>>,
}

fn attach_indexes(consumer: &Consumer) -> Result<MovieIndexes, model::Error> {
    let movies = Model::<Movie>::new()?;
    Ok(MovieIndexes {
        by_id: consumer.attach(movies.primary_key_index()),
        by_title: consumer.attach(movies.unique_index(["title"])),
        by_title_and_year: consumer.attach(movies.unique_index(["title", "releaseYear"])),
        by_actor_name: consumer.attach(movies.hash_index(["actors.element.actorName"])),
    })
}
```

Dropping every clone of an `Attachment` detaches its index, so that the
consumer stops building it. For each version after the first, the consumer
updates the previous version's index rather than building it again
([Keeping an index up to date](#keeping-an-index-up-to-date)). When an index
cannot be built for a version (see [When the model and the data
disagree](#when-the-model-and-the-data-disagree)), that version is published
without it: `bundle.get` returns
[`consumer::Error::AttachmentFailed`][hollow_native::consumer::Error::AttachmentFailed],
with the index's error as its `source()`, and the consumer and its other
attachments carry on.

!!! differs "Differs from Java"
    In Java, an index follows the consumer only if you ask it to
    (`listenForDeltaUpdates`), and the lower-level indexes need extra work to
    survive a double snapshot. Here an attached index follows every version
    the consumer publishes, deltas and snapshots alike, and a request reads
    the index of the bundle it took, never one of another version.

A request takes the bundle once and reads every index from it:

```rust
fn lookups(
    out: &mut impl Write,
    consumer: &Consumer,
    indexes: &MovieIndexes,
) -> Result<(), Box<dyn Error>> {
    let bundle = consumer.current();
    let by_id = bundle.get(&indexes.by_id)?;
    let by_title = bundle.get(&indexes.by_title)?;
    let by_title_and_year = bundle.get(&indexes.by_title_and_year)?;
    let by_actor_name = bundle.get(&indexes.by_actor_name)?;

    if let Some(title) = by_id.find(6).and_then(|m| m.title()) {
        writeln!(out, "id 6: {title}")?;
    }
    if let Some(id) = by_title.find("John Wick").and_then(|m| m.id()) {
        writeln!(out, "John Wick: id {id}")?;
    }
    if let Some(id) = by_title_and_year
        .find(("The Matrix", 1999))
        .and_then(|m| m.id())
    {
        writeln!(out, "The Matrix (1999): id {id}")?;
    }
    for movie in by_actor_name.find_matches("Keanu Reeves") {
        if let Some(title) = movie.title() {
            writeln!(out, "Keanu Reeves starred in {title}")?;
        }
    }
    Ok(())
}
```

```text title="Output"
id 6: Event Horizon
John Wick: id 7
The Matrix (1999): id 1
Keanu Reeves starred in The Matrix
Keanu Reeves starred in John Wick
```

## Primary key indexes

A struct whose primary key is made of its own `key` fields gets a typed
primary key: [`PrimaryKeyIndex<Movie>`][hollow_native::model::PrimaryKeyIndex]'s
`find` takes the key in its Rust form, `i64` for `Movie`, a tuple such as
`(&str, i32)` for a compound key, so the compiler checks it. It returns the
record's handle, read in the version the key was found in. A key declared
on the struct with `primary_key` (one that reaches into referenced types)
is looked up with `UniqueIndex::primary_key`, which takes keys typed at
run time.

### When the model and the data disagree

A typed primary key index indexes the key your MODEL declares, not the key
the data's schema declares: the data may come from a producer whose model
differs, and a key typed as your model's must read your model's fields.
This consumer models `Movie` with the title as its key, while the producer
keys it by `id`; a second model expects a key field the data does not have:

```rust
/// `Movie` as a consumer that finds movies by title models it: its key is
/// the title, where the producer's model keys `Movie` by `id`.
#[derive(Hollow)]
#[hollow(name = "Movie")]
struct MovieByTitle {
    #[hollow(key, inline)]
    title: String,
    release_year: i32,
}

/// `Movie` as a consumer models it that expects a key field the data's
/// `Movie` does not have.
#[derive(Hollow)]
#[hollow(name = "Movie")]
struct MovieByImdbId {
    #[hollow(key, inline)]
    imdb_id: String,
}

fn model_keys(out: &mut impl Write, state: &ReadState) -> Result<(), Box<dyn Error>> {
    // Indexed by the model's key, the title, whatever key the data declares.
    let by_title = PrimaryKeyIndex::new(&Model::<MovieByTitle>::new()?, state)?;
    if let Some(year) = by_title.find("John Wick").and_then(|m| m.release_year()) {
        writeln!(out, "John Wick: {year}")?;
    }
    // A key field the state's type does not hold: no index for this state.
    if let Err(err) = PrimaryKeyIndex::new(&Model::<MovieByImdbId>::new()?, state) {
        writeln!(out, "{err}")?;
    }
    Ok(())
}
```

```text title="Output"
John Wick: 2014
field path imdbId of Movie: in the state, no field imdbId in Movie
```

Building the index fails, with
[`index::Error::InvalidFieldPath`][hollow_native::index::Error::InvalidFieldPath],
when the state's type lacks a key field of the model or holds it with
another type: a key of your model's types would otherwise find other
records, or none. Attached to a consumer, that is an error for that
version only (above). Reads through a [`View`][hollow_native::model::View]
are more forgiving: a field the data lacks reads as `None`
([Read data](read-data.md#record-handles)). To look records up by the key
the data declares, whatever it is, use `UniqueIndex::primary_key`.

!!! differs "Differs from Java"
    Java's index throws when a key field is not found, and takes the
    field's type from the data. Here a key field of another type than the
    model's is refused too, and the error is that version's alone.

!!! note "One record per key"
    A primary key, or any unique key, should identify exactly one record. The
    producer does not enforce this: two different records with the same key
    are both published, and `find` returns one of them.
    [Validate](validate.md#the-shipped-validators) shows how to reject
    such a state before it is announced.

## Unique keys over other fields

[`UniqueIndex`][hollow_native::model::UniqueIndex] indexes a type by any
field paths: `movies.unique_index(["title"])` above attaches one that finds
movies by title (`UniqueIndex::new(&movies, state, ["title"])` builds it for
one state). Use it when each key value identifies one record, as a primary
key does, even if the data model does not declare it as one.

A *compound* key lists several field paths, and a lookup gives a tuple of
values in the same order: `by_title_and_year.find(("The Matrix", 1999))`.
A key is any [`Key`][hollow_native::read::Key]: a scalar (`i64`, `i32`,
`&str`, `bool`, ...), a tuple of them, or a slice of
[`KeyValue`][hollow_native::read::KeyValue]s for code that builds keys at
run time. Values convert to the field's type as `KeyValue` documents: an
`i32` finds a `long` field, an `f32` a `double` one.

## Hash indexes

When a key matches many records, use a hash index.
`movies.hash_index(["actors.element.actorName"])` above attaches a
[`model::HashIndex`][hollow_native::model::HashIndex] of movies by the names
of their actors (built for one state, it is
`model::HashIndex::new(&movies, state, ["actors.element.actorName"])`), and
`find_matches` returns every movie with an actor of that name, in ordinal
order, as handles. A hash index can match on several field
paths; matches must then agree on all of them, and the key is a tuple.

A hash index can also *select* a different type than the one it queries
(Java's `HashIndexSelect`): a select path from the matched records names
what to return. `HashIndex<Movie, Actor>` matches movies by title and
returns their actors:

```rust
fn actors_of(out: &mut impl Write, state: &ReadState, title: &str) -> Result<(), Box<dyn Error>> {
    let (movies, actors) = (Model::<Movie>::new()?, Model::<Actor>::new()?);
    let actors_by_title =
        model::HashIndex::with_select(&movies, &actors, state, "actors.element", ["title"])?;
    for actor in actors_by_title.find_matches(title) {
        if let Some(name) = actor.actor_name() {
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

The selected type is checked when the index is built. This one is built
over the state it is given (`bundle.state()` of the request), which costs
time proportional to the type's size: keep that for occasional queries, and
attach the index for frequent ones, with
`movies.hash_index_with_select(&actors, "actors.element", ["title"])`.

## Field paths

The field paths of unique and primary keys follow references between object
types and expand a path that ends at a single-field type (`title` and
`title.value` are the same for a referenced `String`); a path ending in `!`
stops at the reference, whose ordinal is then the key. The paths of hash
indexes pass through lists, sets and maps with `element`, `key` and `value`,
and are never expanded. [Field paths](../concepts/indexes.md#field-paths)
gives the rules in full. Enums are written as types with the single field
`_name`, as Java's object mapper writes them, so the path to an enum field
`rating` is `rating._name`.

## Hash key lookups

A set or map type can declare a *hash key*: the fields of its elements (for
a map, of its keys) by which they are hashed. Each set then works like a
small primary key index over its elements. A
[`SetRef`][hollow_native::model::SetRef]'s `find` looks an element up by its
hash key:

```rust
fn find_in_set(out: &mut impl Write, movie: MovieRef<'_>, actor_id: i64) -> std::io::Result<()> {
    let Some(actors) = movie.actors() else {
        return Ok(()); // the movie has no set of actors
    };
    if let Some(name) = actors.find(actor_id).and_then(|a| a.actor_name()) {
        writeln!(out, "found in the cast: {name}")?;
    }
    Ok(())
}
```

```text title="Output"
found in the cast: Carrie-Anne Moss
```

A [`MapRef`][hollow_native::model::MapRef]'s `find` looks an entry up by the
hash key of its key, and returns the key and the value (Java's `findKey`,
`findValue` and `findEntry` in one). The rules for a hash key's field paths
are those of a primary key, starting from the element type (for a map, the
key type). If several elements of one set have the same hash key, a lookup
returns one of them. The lookups probe from the bucket Java's hash selects
and allocate nothing.

When a data model is declared with Rust types, a set or map whose elements
(keys) are structs with a primary key is hashed by that primary key, as
Java's object mapper does: `SetOfActor` above is hashed by `actorId`. The
`hash_key` option declares another hash key, as Java's `@HollowHashKey` does
([Hash keys](model-data.md#hash-keys)); a data model in
[schema text](model-data.md#schema-text) declares it with `@HashKey(...)`.

The generic API offers the same lookups without types:
[`SetRecord::find`][hollow_native::read::SetRecord::find] and
[`MapRecord::find`][hollow_native::read::MapRecord::find] return ordinals.

!!! differs "Differs from Java"
    A hash key that cannot be bound to the state read, because a filter
    left out a type or a field its paths read, is left unbound: lookups by
    key find nothing, and `contains` scans the set. Java's reader does the
    same for a type left out, but throws when loading the snapshot for a
    field left out.

## Scanning

Every index on this page answers in constant time but must be built first.
For occasional queries, such as a debugging tool or an admin page, scanning
the data set can be simpler. Java's `HollowFieldMatchQuery` (Go's `query`
package) has no Rust counterpart; a scan is a few lines over the generic
API. This one finds, in every object type with a string field of a given
name, the records whose value is the one given:

```rust
/// Every record, of any object type, whose string field `field` is `value`.
fn scan(out: &mut impl Write, state: &ReadState, field: &str, value: &str) -> std::io::Result<()> {
    for type_state in state.types() {
        let Some(objects) = type_state.as_object() else {
            continue;
        };
        let Some(position) = objects.field_index(field) else {
            continue;
        };
        for record in objects.records() {
            if let Some(FieldValue::String(s)) = record.read_value(position) {
                if s == value {
                    writeln!(out, "match: {} {}", type_state.name(), record.ordinal())?;
                }
            }
        }
    }
    Ok(())
}
```

```text title="Output"
match: Actor 4
```

A scan reads every record of the types it covers, so its cost grows with
the data set. Through a typed view, a scan is an iterator:
`view.all().filter(|m| m.release_year() == Some(1999))`
([Read data](read-data.md#the-type-api)).

## Nulls and mismatched keys

Lookups follow Java's results, with one
[difference in error handling](../concepts/indexes.md#nulls): where Java
throws, Rust finds nothing. A lookup with the wrong number of values, or a
value of a type the field cannot take, returns `None` (an empty match for a
hash index).
[`UniqueKeyIndex::check_key`][hollow_native::index::UniqueKeyIndex::check_key]
tells why a key cannot match:

```rust
fn check(out: &mut impl Write, state: &ReadState) -> Result<(), Box<dyn Error>> {
    let by_id = UniqueKeyIndex::primary_key(state, "Movie")?;
    // A string for a long field, and two values for a key of one field:
    // Java throws; these find nothing, and check_key says why.
    for result in [by_id.check_key("six"), by_id.check_key((6, 7))] {
        if let Err(err) = result {
            writeln!(out, "{err}")?;
        }
    }
    Ok(())
}
```

```text title="Output"
key value 0 cannot be compared with a field of type long
key has 2 values, the index has 1 fields
```

As in Java, a null `int` or `long` field is indexed under the value Hollow
reads it as (`i32::MIN` or `i64::MIN`), a null reference as -1, and a null
`float` or `double` as NaN. A unique key compares `float` and `double` with
`==`, so NaN finds nothing, while a hash index compares their bits, so NaN
finds NaN (and null). A unique key finds a null `boolean` or `string` field
with `KeyValue::Null`; a hash index never matches null `boolean`, `string`
or `bytes` fields. Where Java cannot build an index (a key path crossing a
null reference, a path that does not resolve), building returns an
[`index::Error`][hollow_native::index::Error].

!!! differs "Differs from Java"
    A lookup with a null or a key of the wrong type or arity finds nothing
    instead of throwing.

## Generic indexes

The module [`index`][hollow_native::index] holds the indexes the typed ones
are built on. They work on any `ReadState`, without Rust types for the data
model (in a tool, or on a state read with the
[state engines](state-engines.md)), and return ordinals.

### Primary and unique keys

[`UniqueKeyIndex::primary_key`][hollow_native::index::UniqueKeyIndex::primary_key]
indexes a type by the primary key its schema declares:

```rust
fn find_by_primary_key(out: &mut impl Write, state: &ReadState) -> Result<(), Box<dyn Error>> {
    let by_id = UniqueKeyIndex::primary_key(state, "Movie")?;
    let view: View<Movie> = Model::new()?.bind(state);
    if let Some(ordinal) = by_id.find(2) {
        if let Some(title) = view.get(ordinal).and_then(|m| m.title()) {
            writeln!(out, "Found movie: {title}")?;
        }
    }
    Ok(())
}
```

```text title="Output"
Found movie: Beasts of No Nation
```

[`UniqueKeyIndex::new`][hollow_native::index::UniqueKeyIndex::new] indexes a
type by any field paths (Java's `HollowPrimaryKeyIndex` with explicit
fields). A key should identify one record; `contains_duplicates` and
`duplicate_keys` report the keys that do not, each once with the records
that share it:

```rust
fn find_by_compound_key(out: &mut impl Write, state: &ReadState) -> Result<(), Box<dyn Error>> {
    let index = UniqueKeyIndex::new(state, "Movie", ["title", "releaseYear"])?;
    if index.contains_duplicates() {
        for duplicate in index.duplicate_keys().take(10) {
            writeln!(out, "duplicate key: {duplicate:?}")?;
        }
    }
    if let Some(ordinal) = index.find(("Event Horizon", 1997)) {
        writeln!(out, "Event Horizon (1997) is ordinal {ordinal}")?;
    }
    Ok(())
}
```

```text title="Output"
Event Horizon (1997) is ordinal 1
```

### Hash indexes

[`index::HashIndex::new`][hollow_native::index::HashIndex::new] takes the
queried type and one or more match paths, and indexes the matching records
themselves; [`with_select`][hollow_native::index::HashIndex::with_select]
takes a select path too. Here movies are matched by the ids of their
actors:

```rust
fn find_by_actor(out: &mut impl Write, state: &ReadState) -> Result<(), Box<dyn Error>> {
    let index = HashIndex::new(state, "Movie", ["actors.element.actorId"])?;
    let view: View<Movie> = Model::new()?.bind(state);
    let matches = index.find_matches(102);
    writeln!(out, "Matches: {}", matches.len())?;
    for ordinal in matches.iter() {
        if let Some(title) = view.get(ordinal).and_then(|m| m.title()) {
            writeln!(out, "Starred in: {title}")?;
        }
    }
    Ok(())
}
```

```text title="Output"
Matches: 2
Starred in: The Matrix
Starred in: Event Horizon
```

`find_matches` returns the selected ordinals in ascending order, read in
place from the index's arrays, without copying them.

### Attaching a generic index

A generic index follows a consumer too.
[`Consumer::attach_index`][hollow_native::consumer::Consumer::attach_index]
takes a closure that builds the index for a state, and updates the
previous version's index for each version after the first; it accepts any
index that implements [`Updatable`][hollow_native::index::Updatable], one
of your own included (the typed attachments above are built the same way):

```rust
/// A generic index (or an index of your own that implements `Updatable`),
/// attached with a closure that builds it for a state.
fn attach_generic(consumer: &Consumer) -> Attachment<HashIndex> {
    consumer.attach_index(|state| HashIndex::new(state, "Movie", ["actors.element.actorId"]))
}
```

The ordinals it returns are ordinals of the bundle it was read from; read
them through that bundle's state.

## Keeping an index up to date

An index reads the state it was built on, which never changes, so it keeps
answering for that state however the consumer moves on: every ordinal it
returns is an ordinal of `index.state()`. To follow a consumer, attach it
([Indexes attached to a consumer](#indexes-attached-to-a-consumer)); the
consumer then calls the index's `updated(next_state)` for each version,
before publishing it. Code that manages states itself can call `updated`
too: it returns a new index for the next state and leaves the old one
unchanged.

`updated` reuses what it can: the whole index when the types it reads are
the same type states in the next version, its tables when they hold the
same records ([`ReadState::changes_since`][hollow_native::read::ReadState::changes_since]),
and, for a unique key index, a copy of its table with the records removed
since taken out and those added put in, as Java's delta update does. It
rebuilds after a snapshot, and when a delta changed too much of the type
for an update to be cheaper; a hash index rebuilds whenever the records it
reads changed, as Java's does.

!!! note "Reading what an index found"
    The ordinals an index returns belong to its own state. Read them through
    `index.state()`, or through a view of the same bundle, never through a
    state taken separately, which a refresh may have moved on. The typed
    indexes do this for you: their handles read the index's state.
