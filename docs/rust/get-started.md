# Install and first run

This page adds the Rust crate to a project and runs a producer and a
consumer in one program, in a few minutes, so that you can see what Hollow
does before reading how. After it you can add the crate, read what a
producer leaves in its blob store, and know which four traits connect
Hollow to real storage.
{ .hn-lead }

If you prefer to understand the pieces first, read
[What Hollow is](../concepts/index.md) and the [Walkthrough](walkthrough.md),
and come back. The crate ships no cloud integration: the program below uses
a local directory, and [Plugging in infrastructure](#plugging-in-infrastructure)
explains how to replace it with the storage you use.

## Add the crate

The Rust implementation needs Rust 1.85 or later (edition 2024) and has no
dependencies outside the standard library. Its crate is `hollow-native`;
the feature `derive` adds `#[derive(Hollow)]`, which maps Rust types to
Hollow types and which every page of this section uses.

To install a [published version](https://crates.io/crates/hollow-native),
run this command in your project directory.

```bash
cargo add hollow-native@0.1 --features derive
```

This adds the following dependency to `Cargo.toml`.

```toml
[dependencies]
hollow-native = { version = "0.1", features = ["derive"] }
```

To try a version before publication or test a local change, use a path
dependency instead. For example, if your project and the `hollow-native`
checkout share a parent directory, run this from your project.

```bash
cargo add --path ../hollow-native/rust/hollow-native --features derive
```

Cargo also uses the derive crate from that checkout.

Releases use tags of the form `rust/vX.Y.Z` and follow semantic versioning.
While the major version is 0, a minor release (0.1 to 0.2) may change the API.
Patch releases preserve the API. The changelog
(`rust/CHANGELOG.md`) says what changed and what to do, and the release
policy is in `RELEASING.md` at the repository root.

## Run the demo

The demo is the program `quickstart` of the crate `rust/hollow-docsite` in
the repository. From the `rust` directory of a clone:

```bash
cargo run -p hollow-docsite --bin quickstart
```

It creates a directory under the system's temporary directory, runs three
producer cycles one second apart, and has a consumer follow them:

```text
publishing to /tmp/hollow-quickstart-665128878
producer: cycle 1 published 3 movies
consumer: loaded a snapshot, 3 movies
producer: cycle 2 published 4 movies
consumer: applied a delta, 4 movies
producer: cycle 3 published 4 movies
consumer: applied a delta, 4 movies
```

The consumer loaded the first version from a *snapshot*, then followed each
change with a *delta* ([States, snapshots and deltas](../concepts/states-and-deltas.md)
explains both). The directory now holds what the producer published:

```bash
ls -1 /tmp/hollow-quickstart-665128878
```

```text
announced.version
delta-20261211072745001-20261211072746002
delta-20261211072746002-20261211072747003
header-20261211072745001
header-20261211072746002
header-20261211072747003
reversedelta-20261211072746002-20261211072745001
reversedelta-20261211072747003-20261211072746002
snapshot-20261211072745001
snapshot-20261211072746002
snapshot-20261211072747003
```

The numbers are versions: by default the UTC time of the cycle followed by a
counter, as Java's producer mints them. For each version there is a
*snapshot* (the complete data set), a *header* (its schemas and metadata),
and, from the second version on, a *delta* from the previous version and a
*reverse delta* back to it. `announced.version` holds the latest version. The
layout is the one Java's filesystem publisher writes, so a Java or Go
consumer can read this directory, and the Rust consumer can read one they
wrote. [Blob store and announcements](../concepts/blob-store.md) describes
the roles of these files.

## What the program does

The data model is a Rust struct. `#[derive(Hollow)]` maps it to a Hollow
type named after it, with a field per struct field (`release_year` becomes
`releaseYear`, Java's convention); `#[hollow(key)]` marks the primary key,
and `#[hollow(inline)]` stores the title in the record rather than as a
reference to a shared `String` record (the default for strings, as in Java):

```rust
#[derive(Hollow, Clone)]
pub struct Movie {
    /// The primary key.
    #[hollow(key)]
    pub id: i64,
    /// Stored in the record.
    #[hollow(inline)]
    pub title: String,
    /// The year of release.
    pub release_year: i32,
}
```

The producer publishes to the directory and announces each version there:

```rust
// The producer writes blobs and the announcement to dir.
let mut producer = Producer::builder(FilesystemPublisher::new(dir))
    .announcer(FilesystemAnnouncer::new(dir))
    .build()?;
```

The consumer reads from the same directory. A [`Follower`][hollow_native::consumer::Follower]
checks the announcement every `interval`, on a thread of its own, and
refreshes the consumer when it changes; the refresh listener (`Printer`,
below) reports each update:

```rust
// The consumer reads blobs from dir. Its follower checks the
// announcement every interval and refreshes the consumer when it
// changes; the listener sends each update it makes to `updates`.
let (sender, updates) = mpsc::channel();
let consumer = Arc::new(
    Consumer::builder(FilesystemRetriever::new(dir))
        .announcement_watcher(FilesystemAnnouncementWatcher::new(dir))
        .listener(Printer { updates: sender })
        .build(),
);
let follower = Follower::spawn(Arc::clone(&consumer), interval)?;
```

Each cycle adds the complete data set through a writer. The producer works
out what changed since the previous cycle and publishes the delta:

```rust
let version = producer.run_cycle(|cycle| {
    let mut writer = cycle.writer();
    for movie in &movies {
        writer.add(movie)?;
    }
    Ok::<(), write::Error>(())
})?;
let count = movies.len();
writeln!(out, "producer: cycle {cycle} published {count} movies")?;
// Wait until the consumer has followed the announcement.
for (reached, line) in &updates {
    writeln!(out, "{line}")?;
    if Some(reached) == version {
        break;
    }
}
```

The listener implements the events of [`RefreshListener`][hollow_native::consumer::RefreshListener]
it needs; every other event has an empty default. It runs on the
follower's thread, and counts the `Movie` records of the
[`ReadState`][hollow_native::read::ReadState] the consumer reached:

```rust
impl RefreshListener for Printer {
    fn snapshot_update_occurred(&self, version: i64, state: &ReadState) {
        let movies = count_movies(state);
        let line = format!("consumer: loaded a snapshot, {movies} movies");
        let _ = self.updates.send((version, line));
    }

    fn delta_update_occurred(&self, version: i64, state: &ReadState) {
        let movies = count_movies(state);
        let line = format!("consumer: applied a delta, {movies} movies");
        let _ = self.updates.send((version, line));
    }
}

fn count_movies(state: &ReadState) -> usize {
    state
        .type_state("Movie")
        .map_or(0, |movies| movies.populated_ordinals().len())
}
```

A real service reads records through typed handles and indexes rather than
by counting, and takes them from the consumer's current *bundle* once per
request; the [Walkthrough](walkthrough.md) shows both. In a real deployment
the producer and the consumers also run in separate processes, usually on
separate machines; they only share the blob store and the announcement.

## Plugging in infrastructure

The demo publishes to and reads from a local directory. To distribute data to
other machines, the producer and the consumer are given implementations of
four small traits instead:

| Side | Trait | The demo uses |
| --- | --- | --- |
| Producer | [`producer::Publisher`][hollow_native::producer::Publisher] | `FilesystemPublisher` |
| Producer | [`producer::Announcer`][hollow_native::producer::Announcer] | `FilesystemAnnouncer` |
| Consumer | [`consumer::BlobRetriever`][hollow_native::consumer::BlobRetriever] | `FilesystemRetriever` |
| Consumer | [`consumer::AnnouncementWatcher`][hollow_native::consumer::AnnouncementWatcher] | `FilesystemAnnouncementWatcher` |

[Blob store and announcements](../concepts/blob-store.md) describes what each
must do, and [Run in production](production.md) implements all four over a
generic object store, the shape of S3, GCS or Azure Blob Storage. Swapping
them in changes only the construction code above. The traits are
synchronous (`std::io`): an adapter over an async client blocks on its
runtime, and an async program runs cycles and refreshes on a blocking
thread ([Consume](consume.md#synchronous-by-design)).

!!! note "Shared filesystems"
    The filesystem implementations can also serve a filesystem that several
    machines mount. The publisher writes each blob under a temporary name,
    syncs it and renames it into place, and the announcer does the same with
    the announcement, so a consumer of the same filesystem never reads a
    partial file. Both then sync the directory, so that an announced
    version's blobs survive a crash of the machine that wrote them.

## Plug in your data model

To use your own data, replace `Movie` with your types and add them in the
cycle. [Model your data](model-data.md) explains how Rust types map to Hollow
types, and [Add records](add-records.md) how records are added. Then
continue with the [Walkthrough](walkthrough.md), which adds typed reads,
indexes and restoring a producer after a restart.
