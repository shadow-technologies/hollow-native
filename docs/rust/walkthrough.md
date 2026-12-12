# Walkthrough

This page follows the life of a Hollow data set in Rust, one step at a time:
a producer publishes it, a consumer loads it and reads it through typed
handles, the producer publishes changes, the consumer follows them, and a
restarted producer continues where the last one stopped. After it you know
how the core pieces fit together and which module each one lives in.
{ .hn-lead }

[Install and first run](get-started.md) has the same pieces as one runnable
program. Every Rust sample on this page is code that `cargo test` compiles
and runs, and the output shown is what it printed.

## The pieces

A *producer* runs a *cycle* for each new *state* of the data set, *publishes*
the files consumers need, called *blobs*, to a *blob store*, and *announces*
the new *version*. A *consumer* loads a *snapshot*, the blob holding a
complete state, and from then on follows *deltas*, the blobs holding the
changes between two adjacent states.
[Producers and consumers](../concepts/producers-and-consumers.md) and
[States, snapshots and deltas](../concepts/states-and-deltas.md) explain these
terms in full.

The modules that matter on this page:

| Module | Role | Java counterpart |
| --- | --- | --- |
| [`producer`][hollow_native::producer] | Runs cycles, publishes and announces | `HollowProducer` |
| [`consumer`][hollow_native::consumer] | Loads and follows published states | `HollowConsumer` |
| [`model`][hollow_native::model], `#[derive(Hollow)]` | Maps Rust types to Hollow types; typed reads and indexes | `HollowObjectMapper`, the generated API |
| [`codegen`][hollow_native::codegen] | Generates Rust structs from schema text | `HollowAPIGenerator` |

Add the crate with the `derive` feature;
[Install and first run](get-started.md#add-the-crate) shows how.

## Producing a data snapshot

A data model can be declared as Rust types. `#[derive(Hollow)]` maps each
struct to a Hollow *type* and each field to a *field* of it, named in
Java's lower camel case (`release_year` is `releaseYear`);
`#[hollow(key)]` marks the fields of the type's *primary key*, the fields
that identify a record. As with Java's object mapper, a `String` field
becomes by default a reference to a shared `String` type, which stores each
distinct string once; `#[hollow(inline)]` stores it in the record instead,
which suits titles and names that rarely repeat. [Model your data](model-data.md)
has the full mapping.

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

/// An actor, referenced by `Movie`. A `HashSet` is added in the order of
/// its elements sorted by `Ord`, so that the same values always give the
/// same blobs: its element type derives `Ord`.
#[derive(Hollow, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Actor {
    /// The actor's id, its primary key.
    #[hollow(key)]
    pub actor_id: i64,
    /// The actor's name, stored in the record.
    #[hollow(inline)]
    pub actor_name: String,
}
```

The `actors` field is used later on this page, in
[Hierarchical data models](#hierarchical-data-models); until then it is left
empty. The first data set has three movies:

```rust
fn movies() -> Vec<Movie> {
    vec![
        Movie {
            id: 1,
            title: "The Matrix".into(),
            release_year: 1999,
            actors: HashSet::new(),
        },
        Movie {
            id: 2,
            title: "Beasts of No Nation".into(),
            release_year: 2015,
            actors: HashSet::new(),
        },
        Movie {
            id: 3,
            title: "Pulp Fiction".into(),
            release_year: 1994,
            actors: HashSet::new(),
        },
    ]
}
```

A producer needs a [`Publisher`][hollow_native::producer::Publisher], which
writes blobs to the blob store, and usually an
[`Announcer`][hollow_native::producer::Announcer], which makes a published
version known to consumers. The filesystem implementations write the same
directory layout as Java's `HollowFilesystemPublisher` and
`HollowFilesystemAnnouncer`, so a Java consumer can read what this producer
writes:

```rust
fn new_producer(publish_dir: &Path) -> Result<Producer, producer::Error> {
    Producer::builder(FilesystemPublisher::new(publish_dir))
        .announcer(FilesystemAnnouncer::new(publish_dir))
        .build()
}
```

[`Producer::run_cycle`][hollow_native::producer::Producer::run_cycle] runs
one cycle. Its closure adds the complete data set through a
[`Writer`][hollow_native::write::Writer] that the cycle hands out;
`writer.add` adds a value and every record it references, and returns the
value's *ordinal*, its record number in the state:

```rust
fn publish_movies(
    producer: &mut Producer,
    movies: &[Movie],
) -> Result<Option<i64>, producer::Error> {
    producer.run_cycle(|cycle| {
        let mut writer = cycle.writer();
        for movie in movies {
            writer.add(movie)?;
        }
        Ok::<(), write::Error>(())
    })
}
```

`run_cycle` returns the version consumers are announced to after the
cycle: here the version it published. The closure returns its own error
type, which the producer reports as
[`producer::Error::Populate`][hollow_native::producer::Error::Populate].
After the first cycle the directory holds a snapshot, a header blob and the
announcement:

```text
announced.version
header-20261211072745001
snapshot-20261211072745001
```

!!! note "Publishing to remote storage"
    Writing to a local directory is the easiest way to start. In production
    the blobs usually go to a shared store such as S3, and consumers on other
    machines read them from there. [Run in production](production.md)
    shows how to connect the producer and consumer to any store.

## Generating structs for a consumer

A consumer reads the data through typed handles that `#[derive(Hollow)]`
generates for each type: `MovieRef<'a>`, with a getter per field. A consumer
written in the same code base as the producer derives them from the same
structs. A consumer that has only the data model as Hollow schema text, the
format Java's `HollowSchemaParser` reads (from a Java producer, say),
generates the structs first. The schema text of a derived model is its
[`Model`][hollow_native::model::Model]'s schemas, each displayed as Java's
`HollowSchema.toString` writes it:

```rust
fn write_schema_file(path: &Path) -> Result<(), Box<dyn Error>> {
    let model = Model::<Movie>::new()?;
    let schemas: Vec<String> = model.schemas().iter().map(|s| s.to_string()).collect();
    std::fs::write(path, schemas.join("\n\n") + "\n")?;
    Ok(())
}
```

For `Movie` this writes:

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

[`codegen::generate`][hollow_native::codegen::generate] turns schemas into
Rust structs annotated for the derive, which map back to exactly those
schemas. Run it from the consumer crate's build script, `build.rs`, with
`hollow-native` as a build dependency as well as a dependency; this one is
the build script of the samples' crate:

```rust
fn main() -> Result<(), Box<dyn Error>> {
    let text = std::fs::read_to_string("movie.hollow")?;
    let schemas = schema::parse_all(&text)?;
    let source = codegen::generate(&schemas, &codegen::Config::new())?;
    let out = Path::new(&std::env::var("OUT_DIR")?).join("movie_api.rs");
    std::fs::write(out, source)?;
    println!("cargo::rerun-if-changed=movie.hollow");
    Ok(())
}
```

and a module of the crate includes the output:

```rust
include!(concat!(env!("OUT_DIR"), "/movie_api.rs"));
```

The generated structs are described in [Read data](read-data.md#structs-generated-from-schemas).
In short, for this model the module holds `Movie` and `Actor`, whose fields
are all `Option`s (Hollow fields can always be null), and the derive gives
each its handle and, since each declares a primary key, a typed key.

## Consuming a data snapshot

A consumer needs a [`BlobRetriever`][hollow_native::consumer::BlobRetriever],
which finds and reads blobs, and usually an
[`AnnouncementWatcher`][hollow_native::consumer::AnnouncementWatcher], which
reports the announced version.
[`FilesystemRetriever`][hollow_native::consumer::FilesystemRetriever] and
[`FilesystemAnnouncementWatcher`][hollow_native::consumer::FilesystemAnnouncementWatcher]
read the directory the producer above writes.

The consumer publishes each version it reaches as a
[`Bundle`][hollow_native::consumer::Bundle]: the version's state and a value
for each *attachment*, built for that state before the bundle becomes
current. A typed view of the generated `Movie`, a
[`View`][hollow_native::model::View], is an attachment, and so are indexes;
attach them before the first refresh, once:

```rust
/// A consumer of the movie data set, and the values attached to it: every
/// version the consumer publishes carries a typed view bound to its state
/// and two primary key indexes built for it.
struct Movies {
    consumer: Arc<Consumer>,
    view: Attachment<View<movie_api::Movie>>,
    by_id: Attachment<PrimaryKeyIndex<movie_api::Movie>>,
    actors_by_id: Attachment<PrimaryKeyIndex<movie_api::Actor>>,
}

fn new_consumer(publish_dir: &Path) -> Result<Movies, Box<dyn Error>> {
    let consumer = Arc::new(
        Consumer::builder(FilesystemRetriever::new(publish_dir))
            .announcement_watcher(FilesystemAnnouncementWatcher::new(publish_dir))
            .build(),
    );
    // Described once, and checked against Java's mapping rules.
    let movies = Model::<movie_api::Movie>::new()?;
    let actors = Model::<movie_api::Actor>::new()?;
    // Attach before the first refresh, so that every version carries them.
    let by_id = consumer.attach(movies.primary_key_index());
    let actors_by_id = consumer.attach(actors.primary_key_index());
    let view = consumer.attach(movies);

    consumer.refresh()?;
    Ok(Movies {
        consumer,
        view,
        by_id,
        actors_by_id,
    })
}
```

[`Consumer::refresh`][hollow_native::consumer::Consumer::refresh] loads the
announced version. [`Consumer::current`][hollow_native::consumer::Consumer::current]
returns the bundle the consumer last published, an `Arc<Bundle>`, and
`bundle.get(&attachment)` the attachment's value for that version. A bundle
reads one version for as long as it is held, so a request that takes the
bundle once sees a consistent data set even if the consumer moves on
meanwhile. `print_movies` iterates over every `Movie` record:

```rust
fn print_movies(out: &mut impl Write, movies: &Movies) -> Result<(), Box<dyn Error>> {
    let bundle = movies.consumer.current();
    for movie in bundle.get(&movies.view)?.all() {
        let id = movie.id().unwrap_or_default();
        let title = movie.title().map(|t| t.to_string()).unwrap_or_default();
        let year = movie.release_year().unwrap_or_default();
        writeln!(out, "{id}, {title}, {year}")?;
    }
    Ok(())
}
```

Getters return an `Option`, which is `None` when the field is null; a title
is a [`HollowStr`][hollow_native::read::HollowStr], a view of the stored text
that prints, compares and hashes without being copied. It prints:

```text title="Output"
1, The Matrix, 1999
2, Beasts of No Nation, 2015
3, Pulp Fiction, 1994
```

!!! note "Integrating with your infrastructure"
    The producer needs a `Publisher` and an `Announcer`; the consumer needs a
    `BlobRetriever` and an `AnnouncementWatcher`. These four traits are
    all Hollow needs from your environment, and the consumer-side ones mirror
    the producer-side ones. [Blob store and announcements](../concepts/blob-store.md)
    describes each of them.

## Producing a delta

Later the data set has changed: movie 3 is gone and movies 4 and 5 are new.

```rust
fn updated_movies() -> Vec<Movie> {
    vec![
        Movie {
            id: 1,
            title: "The Matrix".into(),
            release_year: 1999,
            actors: HashSet::new(),
        },
        Movie {
            id: 2,
            title: "Beasts of No Nation".into(),
            release_year: 2015,
            actors: HashSet::new(),
        },
        Movie {
            id: 4,
            title: "Goodfellas".into(),
            release_year: 1990,
            actors: HashSet::new(),
        },
        Movie {
            id: 5,
            title: "Inception".into(),
            release_year: 2010,
            actors: HashSet::new(),
        },
    ]
}
```

The same producer runs another cycle with the complete new data set; the
code is `publish_movies` again. There is no need to work out what was added,
removed or changed: the producer compares the new state with the previous
one. For every state after the first it publishes a *delta*, which takes a
consumer from the previous state to the new one, and a *reverse delta*,
which takes it back. It also publishes a snapshot of the new state, for
consumers that start later.

!!! note "Producer cycles"
    Each cycle adds every record of the data set, taken from your source of
    truth. A record that is not added again is removed from the new state.

## Consuming a delta

A consumer follows the producer when something refreshes it: a
[`Follower`][hollow_native::consumer::Follower], started with
`Follower::spawn(consumer, interval)`, checks the announcement every
`interval` on a thread of its own and refreshes the consumer when the version
changes. The refresh applies the delta, builds the attachments for the new
state (updating the previous version's indexes rather than rebuilding them
when it can), and publishes a new bundle; the next call to
`consumer.current()` returns it. To move a consumer at once, call `refresh`
yourself; this is what the example does before printing again:

```text title="Output"
1, The Matrix, 1999
2, Beasts of No Nation, 2015
4, Goodfellas, 1990
5, Inception, 2010
```

!!! hint "Reading during a refresh"
    Reads never wait for a refresh, and a refresh never changes data that a
    reader holds: a state is immutable, and a delta builds a new state that
    shares with the old one every part it did not change. A bundle once
    returned stays valid and unchanged after the consumer moves on, for as
    long as it is held, which also keeps its version in memory: take the
    bundle once per request, and drop it when the request ends.

States connected by a single delta are *adjacent*, and a sequence of
adjacent states is a *delta chain*.

### Incremental production

When the source of truth reports what changed instead of the whole data set,
an incremental producer saves the work of adding every record each cycle. It
is configured like a producer and built with
[`build_incremental`][hollow_native::producer::ProducerBuilder::build_incremental];
its cycle closure records the changes, keyed by primary key, in the
cycle's [`Mutations`][hollow_native::write::Mutations]:

```rust
fn publish_changes(
    producer: &mut IncrementalProducer,
    changed: &[Movie],
    removed_ids: &[i64],
) -> Result<Option<i64>, producer::Error> {
    producer.run_cycle(|cycle| {
        let changes = cycle.changes();
        for movie in changed {
            changes.add_or_modify(movie)?;
        }
        for &id in removed_ids {
            changes.delete_key("Movie", id)?;
        }
        Ok::<(), write::Error>(())
    })
}
```

`add_or_modify` adds a record or replaces the record with the same primary
key; `delete_key` removes the record with a key. Every type changed this way
must declare a primary key, and the producer must know the data model
before its first cycle (`initialize_data_model_for::<Movie>()`, as in
[Restoring at startup](#restoring-at-startup)), since the changes are keyed
by the types' primary keys. Consumers cannot tell an incremental producer
from a full one: starting from the first data set, a cycle that adds movies
4 and 5 and removes movie 3 publishes the same state as the full cycle
above.

## Indexing data for retrieval

Most consumers look records up by key rather than iterating over all of
them. The consumer above attached a primary key index for `Movie`, a
[`PrimaryKeyIndex`][hollow_native::model::PrimaryKeyIndex] whose key type
the derive checks at compile time (`i64` here).
[`Model::primary_key_index`][hollow_native::model::Model::primary_key_index]
returns the attachment that builds the index for a version and updates it
for the next:

```rust
let by_id = consumer.attach(movies.primary_key_index());
```

A request takes the index from the bundle and finds a record's handle:

```rust
let bundle = movies.consumer.current();
let by_id = bundle.get(&movies.by_id)?;
if let Some(title) = by_id.find(2).and_then(|movie| movie.title()) {
    writeln!(out, "Found movie: {title}")?;
}
```

```text title="Output"
Found movie: Beasts of No Nation
```

An attached index follows the consumer: each bundle carries the index built
for its state, and the handle it returns reads that state.

!!! hint "Attach indexes once"
    Building an index costs time proportional to the number of records;
    a lookup costs a hash and a few comparisons, takes no lock and allocates
    nothing. Attach the indexes a service needs when it starts, before the
    first refresh; the consumer then keeps them up to date, applying each
    delta's changes to the previous version's index when that is cheaper
    than a rebuild. Dropping every clone of an `Attachment` detaches it.

[Index and query](index-and-query.md) covers unique keys over other
fields, compound keys and hash indexes.

## Hierarchical data models

A record can reference other records. Here each movie references a set of
actors:

```rust
fn movies_with_actors() -> Vec<Movie> {
    let actor = |actor_id, name: &str| Actor {
        actor_id,
        actor_name: name.into(),
    };
    vec![
        Movie {
            id: 1,
            title: "The Matrix".into(),
            release_year: 1999,
            actors: HashSet::from([
                actor(101, "Keanu Reeves"),
                actor(102, "Laurence Fishburne"),
                actor(103, "Carrie-Anne Moss"),
                actor(104, "Hugo Weaving"),
            ]),
        },
        Movie {
            id: 6,
            title: "Event Horizon".into(),
            release_year: 1997,
            actors: HashSet::from([actor(102, "Laurence Fishburne"), actor(105, "Sam Neill")]),
        },
    ]
}
```

`writer.add(movie)` adds the movie, its set of actors and each actor, so the
data model has the types `Movie`, `SetOfActor` and `Actor`.

!!! hint "Deduplication"
    Laurence Fishburne appears in both movies, but the state holds one
    `Actor` record for him, referenced by both sets: identical records are
    stored once. The state above has five `Actor` records, not six.

Actors can be looked up by their primary key the same way as movies, with
the index the consumer attached for `Actor`:

```rust
let bundle = movies.consumer.current();
let actors = bundle.get(&movies.actors_by_id)?;
if let Some(name) = actors.find(102).and_then(|actor| actor.actor_name()) {
    writeln!(out, "Found actor: {name}")?;
}
writeln!(out, "Actor records: {}", actors.view().len())?;
```

```text title="Output"
Found actor: Laurence Fishburne
Actor records: 5
```

## Restoring at startup

A producer is redeployed from time to time. A new producer knows nothing of
the state its predecessor published, so its first cycle can only publish a
snapshot. Consumers that already hold a state would then have to load that
snapshot next to their current state, a
[double snapshot](../concepts/memory-and-sharding.md#double-snapshots), which
temporarily doubles their memory.

To avoid that, a new producer *restores* the last announced state before its
first cycle; the first cycle then publishes a delta from it.
[`Producer::restore`][hollow_native::producer::Producer::restore] is Java's
`HollowProducer.restore(version, blobRetriever)`: it loads the version the
way a consumer does and continues the chain from it. A state you already
hold, such as a consumer bundle's, can be restored with
`restore_from_state` instead; it is shared, not copied, and stays usable.

Initialize the data model first: the producer then knows the types it will
write and carries each restored type over to them, even when the data model
changed between deployments. Restoring before initializing is an error.

```rust
fn start_producer(publish_dir: &Path) -> Result<Producer, Box<dyn Error>> {
    let mut producer = new_producer(publish_dir)?;
    producer.initialize_data_model_for::<Movie>()?;
    // Restore loads the announced state the way a consumer does: from the
    // nearest snapshot, following deltas if that version has no snapshot of
    // its own.
    let watcher = FilesystemAnnouncementWatcher::new(publish_dir);
    if let Some(announced) = watcher.latest()? {
        producer.restore(announced.version, &FilesystemRetriever::new(publish_dir))?;
    }
    // Otherwise nothing was published yet: the first cycle starts a delta chain.
    Ok(producer)
}
```

!!! differs "Differs from Java"
    `restore` fails when the blob store does not reach the requested version
    exactly, and leaves the producer unchanged; Java restores the nearest
    version below it.

After the restore, the first cycle publishes a delta from the restored
version, and consumers follow it like any other.
