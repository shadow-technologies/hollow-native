# Add records

This page covers the ways records get into a Hollow state: Rust values
through the object mapper (the usual way), several threads adding at once,
data arriving in other formats, records built field by field for the
incremental producer, and the low-level write API, which builds records for
any data model, including ones that are only known at run time. After it
you can feed a producer from whatever form your source of truth delivers.
{ .hn-lead }

Every record added becomes a record of the state, and identical records are
stored once ([Records, ordinals and deduplication](../concepts/records-and-ordinals.md#deduplication)).

## Adding values

`writer.add(&value)` adds a value of a type that derives `Hollow`, and every
record it references, depth first, and returns the value's ordinal. It is
the Rust counterpart of Java's `HollowObjectMapper.add`. A
[`Writer`][hollow_native::write::Writer] comes from the cycle
(`cycle.writer()`) in a producer, or from a
[`WriteState`][hollow_native::write::WriteState] (`state.writer()`) below one.
A type is registered the first time a value of it is added; to register the
data model before any record is added, which a
[restore](produce.md#restoring-at-startup) and an incremental cycle need,
call `Producer::initialize_data_model_for::<Movie>()` (Java's
`initializeDataModel`), or `WriteState::register::<Movie>()` on a write state
(`initializeTypeState`). Types the root type references are registered with
it.

[Model your data](model-data.md) describes the mapping from Rust types to
Hollow schemas: field types, primary keys, type names, inlined and referenced
fields, collections ([Data model and schemas](../concepts/data-model.md)
explains the terms), and the values that `add` refuses.

Identical records are stored once, whether they come from one value or from
many: adding the same actor from two movies stores one `Actor` record. A
writer keeps what it resolved for each type, so adds look nothing up by
name, and once its buffers have grown it allocates nothing but what the
stored records need: keep one writer per thread for a whole cycle rather
than one per record.

## Adding from several threads

Adding takes `&self` on the write state: a cycle is `Sync`, so its closure
can fan the work out to scoped threads, each adding through a writer of its
own. Threads adding to the same type mostly proceed in parallel: records are
deduplicated into ordinals by a striped concurrent map, and no add takes a
global lock.

```rust
/// Adds the complete data set from `threads` threads, each with a writer of
/// its own. The cycle is `Sync`, and scoped threads end before the closure
/// returns, so no add can overlap the cycle's publishing.
fn populate(cycle: &Cycle<'_>, movies: &[Movie], threads: usize) -> Result<(), write::Error> {
    thread::scope(|scope| {
        let workers: Vec<_> = movies
            .chunks(movies.len().div_ceil(threads).max(1))
            .map(|chunk| {
                scope.spawn(move || -> Result<(), write::Error> {
                    let mut writer = cycle.writer();
                    for movie in chunk {
                        writer.add(movie)?;
                    }
                    Ok(())
                })
            })
            .collect();
        workers
            .into_iter()
            .try_for_each(|worker| worker.join().expect("a populating thread panicked"))
    })
}

fn publish_concurrently(
    producer: &mut Producer,
    movies: &[Movie],
) -> Result<Option<i64>, producer::Error> {
    producer.run_cycle(|cycle| populate(cycle, movies, 4))
}
```

An add cannot overlap the writing of blobs: writing takes `&mut` on the
write state, so the compiler refuses a program in which a writer could
still be adding, and scoped threads have all ended when `thread::scope`
returns. There is nothing to check at run time.

The order in which records are added changes the ordinals they get, but
never the data a state holds. From one thread, ordinals are assigned exactly
as they would be without concurrency. [Measured performance](../compatibility/performance.md#rust)
compares single and concurrent population with Java's.

## JSON and other formats

Java's `hollow-jsonadapter`, which parses JSON straight into a write state
according to its schemas, is not ported, nor is the Zeno adapter. In Rust,
decode the input into the types of the data model with the decoder of its
format, and add them. With `serde`, a struct can derive `Deserialize` next
to `Hollow`, so that `serde_json` (or any serde format) decodes straight
into it. The samples of this site use only the standard library, so this
one decodes lines of tab-separated values by hand:

```rust
/// Movies as lines of tab-separated values: id, title, year.
const MOVIES_TSV: &str = "\
1\tThe Matrix\t1999
2\tBeasts of No Nation\t2015
";

fn parse_movies(text: &str) -> Result<Vec<Movie>, Box<dyn Error + Send + Sync>> {
    let mut movies = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [id, title, year] = fields[..] else {
            return Err(format!("not three fields: {line:?}").into());
        };
        movies.push(Movie {
            id: id.parse()?,
            title: title.to_owned(),
            release_year: year.parse()?,
            actors: HashSet::new(),
        });
    }
    Ok(movies)
}

fn publish_tsv(producer: &mut Producer, text: &str) -> Result<Option<i64>, producer::Error> {
    producer.run_cycle(|cycle| {
        let movies = parse_movies(text)?;
        let mut writer = cycle.writer();
        for movie in &movies {
            writer.add(movie)?;
        }
        Ok::<(), Box<dyn Error + Send + Sync>>(())
    })
}
```

Input that does not parse fails the cycle with
`producer::Error::Populate`, and consumers stay where they were. For data
whose shape is only known at run time, build records with the
[low-level write API](#the-low-level-write-api) from a schema instead.

The opposite direction, a Hollow record as JSON (Java's
`HollowRecordJsonStringifier`), has no Rust counterpart yet
([Tools](tools.md)).

## Memoizing records

Java's object mapper recognises a field `__assigned_ordinal` and uses it to
skip adding a POJO it has seen before. The Rust mapping has no counterpart.
Adding the same value twice is correct, since identical records are stored
once, but it costs the work of encoding it again. If many records reference
one large, shared value, add it once, keep the ordinal `add` returns, and
refer to it with the [low-level write API](#the-low-level-write-api)
(`set_ref`).

## Mutations for the incremental producer

An incremental producer's cycle records its changes in a
[`Mutations`][hollow_native::write::Mutations], keyed by primary key
([The incremental producer](produce.md#the-incremental-producer)). A record
to add is encoded when it is given, with every record it refers to,
independently of the write state: Java's `FlatRecord`, an internal carrier
here, so the value can be dropped at once. `add_or_modify(&movie)` encodes a
value of a mapped type; `add_or_modify_with` builds the record with the
low-level write API, for data without Rust types:

```rust
fn add_movie_by_field(
    producer: &mut IncrementalProducer,
    id: i64,
    title: &str,
    year: i32,
) -> Result<Option<i64>, producer::Error> {
    producer.run_cycle(|cycle| {
        let movie = cycle.state().object_type("Movie")?;
        let field = |name| movie.field_index(name).ok_or("no such field");
        let (id_field, title_field, year_field) =
            (field("id")?, field("title")?, field("releaseYear")?);
        cycle.changes().add_or_modify_with(|writer| {
            writer
                .object(&movie)
                .set_long(id_field, id)
                .set_str(title_field, title)
                .set_int(year_field, year)
                .add()
        })?;
        Ok::<(), Box<dyn Error + Send + Sync>>(())
    })
}
```

Fields left unset are null: this movie's `actors` reference is null. The
closure adds the records the changed record refers to through the writer it
is given, which encodes into the mutation rather than into the state, and
returns the ordinal `add` gave the changed record, whose key the mutation is
filed under. Java's `FlatRecordWriter` and `FlatRecord` are not public types
here: the closure is the way to build one.

## The low-level write API

Records can be added without Rust types, field by field, to any registered
type. This is how to populate a data model that is only known at run time,
or one that Rust types cannot express, declared in
[schema text](model-data.md#schema-text), such as a set hashed by a field
that is not its elements' primary key. Here the set type `CastByName` is
hashed by the actor's name:

```rust
const CAST_SCHEMA_TEXT: &str = "
Actor @PrimaryKey(actorId) {
    long actorId;
    string actorName;
}

CastByName Set<Actor> @HashKey(actorName);
";

fn new_cast_state() -> Result<WriteState, Box<dyn Error>> {
    let state = WriteState::new();
    for schema in schema::parse_all(CAST_SCHEMA_TEXT)? {
        state.add_type(schema)?;
    }
    Ok(state)
}
```

`state.object_type("Actor")` returns a handle to the registered type, and
its fields are set by their position in the type's schema, looked up once
with `field_index`. `writer.object(&actor)` starts a
[`RecordBuilder`][hollow_native::write::RecordBuilder] (Java's
`HollowObjectWriteRecord`) whose setters chain; `add` adds the record,
returns its ordinal, by which other records refer to it, and clears the
builder for the next record. Referenced records are therefore added first.
`add_list`, `add_set` and `add_map` add collection records from the
ordinals of their elements:

```rust
fn add_cast(state: &WriteState, actors: &[Actor]) -> Result<Ordinal, write::Error> {
    let actor = state.object_type("Actor")?;
    let cast_by_name = state.set_type("CastByName")?;
    let actor_id = actor.field_index("actorId").expect("a field of Actor");
    let actor_name = actor.field_index("actorName").expect("a field of Actor");

    let mut writer = state.writer();
    let mut elements = Vec::with_capacity(actors.len());
    for a in actors {
        let ordinal = writer
            .object(&actor)
            .set_long(actor_id, a.actor_id)
            .set_str(actor_name, &a.actor_name)
            .add()?;
        elements.push(ordinal);
    }
    writer.add_set(&cast_by_name, &elements)
}
```

A setter given a position the schema does not have, or a value of another
type than the field's, records an error that `add` returns
(`write::Error::NoSuchField`, `WrongFieldType`), so that building a record
needs one `?`. The setters follow Java's write record for null: `set_int`
with `i32::MIN` and `set_long` with `i64::MIN` set the field to null, and
`set_null` does so for any field. In a producer cycle, the same calls work
on `cycle.writer()` and `cycle.state()`.

Read back, the set is looked up by name
([Index and query](index-and-query.md#hash-key-lookups)):

```rust
fn find_actor_id(state: &ReadState, cast: Ordinal, name: &str) -> Option<i64> {
    let sets = state.set_type("CastByName")?;
    let actors = state.object_type("Actor")?;
    let actor = sets.record(cast)?.find(name)?;
    actors.read_long(actor, actors.field_index("actorId")?)
}
```

```text title="Output"
Hugo Weaving has id 104
```
