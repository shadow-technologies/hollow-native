# Test

This page shows how to test Rust code that reads Hollow data: building a
state from Rust values in a unit test, running a real producer and consumer
in a test, and replaying a published
[delta chain](../concepts/states-and-deltas.md#delta-chains). After it you
can cover indexes, attachments and readers with fast, deterministic tests.
{ .hn-lead }

The crate has no separate test-support module: a state, a producer and a
consumer that keep their blobs in memory take a few lines each, with the
same types a service uses. Every test on this page is a test of the samples
crate, which `cargo test` runs.

<div class="hn-mapping" markdown>

| Java `hollow-test` | Rust |
| --- | --- |
| `HollowReadStateEngineBuilder` | a `WriteState`, a snapshot in a `Vec<u8>` and `ReadState::read_snapshot`: [a state from values](#a-state-from-values) |
| `StateEngineRoundTripper` | the same, from a write state your test populated |
| `TestHollowConsumer`, `TestBlobRetriever`, `TestAnnouncementWatcher` | `InMemoryPublisher` (also a `BlobRetriever`) and `InMemoryBlobStager`: [a producer and a consumer](#a-producer-and-a-consumer-in-a-test) |
| `HollowTestDataAPIGenerator` | Not ported: test data is written as Rust values |

</div>

## A state from values

A function that reads through a typed view only needs a
[`ReadState`][hollow_native::read::ReadState]. This helper builds one from
values of a mapped type: it adds them to a
[`WriteState`][hollow_native::write::WriteState], writes a snapshot in
memory and reads it back:

```rust
/// A read state holding `values` and what they reference: they are added
/// to a write state, written as a snapshot in memory and read back, through
/// the encoding a consumer reads.
fn read_state_of<T: HollowType>(values: &[T]) -> Result<ReadState, Box<dyn Error>> {
    let mut state = WriteState::new();
    {
        let mut writer = state.writer();
        for value in values {
            writer.add(value)?;
        }
    }
    let mut snapshot = Vec::new();
    state.write_snapshot(&mut snapshot)?;
    Ok(ReadState::read_snapshot(&snapshot[..])?)
}
```

The records go through the same encoding a consumer reads, so what the test
sees is what production would see. Here it tests `count_movies_from` from
[Read data](read-data.md#the-type-api):

```rust
fn counts_movies_from_a_year() -> Result<(), Box<dyn Error>> {
    let state = read_state_of(&[
        movie(1, "The Matrix", 1999),
        movie(2, "Fight Club", 1999),
        movie(3, "Inception", 2010),
    ])?;
    let view = Model::<Movie>::new()?.bind(&state);
    assert_eq!(count_movies_from(&view, 1999), 2);
    Ok(())
}
```

A test that populated a write state itself, with several root types or the
[low-level write API](add-records.md#the-low-level-write-api), writes and
reads it back the same way.

## A producer and a consumer in a test

Code that follows a consumer, such as attached indexes and views and refresh
listeners, is best tested with a real consumer.
[`InMemoryPublisher`][hollow_native::producer::InMemoryPublisher] keeps
blobs in memory and is also a `BlobRetriever` over them; its clones share
the blobs. With [`InMemoryBlobStager`][hollow_native::producer::InMemoryBlobStager]
the producer writes no file at all:

```rust
fn index_follows_deltas() -> Result<(), Box<dyn Error>> {
    let store = InMemoryPublisher::new();
    let mut producer = Producer::builder(store.clone())
        .blob_stager(InMemoryBlobStager)
        .build()?;
    let v1 = publish(
        &mut producer,
        &[movie(1, "The Matrix", 1999), movie(3, "Pulp Fiction", 1994)],
    )?;
    let v2 = publish(
        &mut producer,
        &[movie(1, "The Matrix", 1999), movie(5, "Inception", 2010)],
    )?;

    let consumer = Consumer::builder(store).build();
    let by_id = consumer.attach(Model::<Movie>::new()?.primary_key_index());
    consumer.refresh_to(v1)?;
    assert!(consumer.current().get(&by_id)?.find(3).is_some());

    consumer.refresh_to(v2)?;
    let bundle = consumer.current();
    let index = bundle.get(&by_id)?;
    assert!(
        index.find(3).is_none(),
        "movie 3 was removed, but the index still finds it"
    );
    assert!(
        index.find(5).is_some(),
        "movie 5 was added, but the index does not find it"
    );
    Ok(())
}
```

`publish` runs a cycle (as `publish_movies` in the
[Walkthrough](walkthrough.md#producing-a-data-snapshot)) and returns the
version. The consumer moves only when the test calls `refresh_to`, or
`refresh` for the latest version published, which makes the test
deterministic. The blobs are those a producer publishes in production,
deltas between versions included, and the producer takes every option of
the builder (validators, listeners). A `version_minter` closure counting
from 1 gives versions a test can predict.

## Replaying a delta chain

A published chain, copied from production or produced by a test, can be
replayed to check how code behaves at every version. This function loads
the oldest snapshot in a directory and follows the deltas from there, never
loading a second snapshot:

```rust
/// Loads the oldest snapshot in `dir` and follows its deltas to the end of
/// the chain, never loading a second snapshot, and calls `visit` at every
/// version.
fn follow_chain(
    dir: &Path,
    mut visit: impl FnMut(i64, &ReadState) -> Result<(), Box<dyn Error>>,
) -> Result<(), Box<dyn Error>> {
    let mut double_snapshot = DoubleSnapshotConfig::default();
    double_snapshot.allow_double_snapshot = false;
    double_snapshot.max_deltas_before_double_snapshot = usize::MAX;
    let consumer = Consumer::builder(FilesystemRetriever::new(dir))
        .double_snapshot(double_snapshot)
        .build();

    let mut versions = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let name = entry?.file_name();
        if let Some(blob) = name.to_str().and_then(Blob::from_local_name) {
            if blob.kind() == BlobKind::Snapshot {
                versions.push(blob.to_version());
            }
        }
    }
    let mut next = versions.into_iter().min().ok_or("no snapshot")?;
    let retriever = FilesystemRetriever::new(dir);
    loop {
        let bundle = consumer.refresh_to(next)?;
        let version = bundle.version().ok_or("no version")?;
        visit(version, bundle.state())?;
        match retriever.delta(version, LATEST_VERSION)? {
            Some(delta) => next = delta.to_version(),
            None => return Ok(()),
        }
    }
}
```

The retriever's own lookups (`delta` here) find the next version, so the
function works on any chain in Hollow's filesystem layout, whichever
implementation produced it.

### The public fake data set

Netflix publishes a fake data set produced by Java Hollow, a catalog of books
with about a hundred deltas and snapshots of about 170 MB, in the S3 bucket
`hollow-oss-public` under `fakedata/`. The repository's script
`tools/java-fixtures/download-fakedata.sh <dir>` downloads it into a
directory in the filesystem layout, without AWS credentials. With
`HOLLOW_FAKEDATA_DIR` set to that directory, the parity suite's
`TestPublicFakeData`, run with the Rust driver, replays the whole chain with
the Rust read engine. It compares all record values by digest at each
snapshot and at the end of the chain, including the states reached by
applying deltas. To run Go in the same comparison, use this command from
the `go` directory.

```bash
HOLLOW_FAKEDATA_DIR=DIR go test ./parity -run TestPublicFakeData \
    -parity.fakedata.also "rust=$PWD/../rust/target/release/hollow-parity" -count=1 -timeout 30m
```

The driver is built with `cargo build --release -p hollow-parity` from
`rust/`. The download is large; the crate's own tests do not need it.
