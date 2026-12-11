# Run in production

This page connects a Rust producer and its consumers to real storage and
prepares them for operation: adapters for the four infrastructure traits
over an object store, a local blob store, pinning, namespaces, the metrics
and events to alert on, how failures surface, the settings that bound
memory and delta size, the memory allocator, and cleaning the blob store.
After it you can deploy a producer and consumers on S3, GCS, Azure Blob
Storage, or anything that stores named byte strings.
{ .hn-lead }

[Blob store and announcements](../concepts/blob-store.md) explains what each
role must do and why; this page is the Rust code.

## The four traits

Hollow needs four things from your environment, each a small trait:

| Trait | Side | Job |
| --- | --- | --- |
| [`producer::Publisher`][hollow_native::producer::Publisher] | Producer | Write a blob to the blob store, and withdraw a failed cycle's |
| [`producer::Announcer`][hollow_native::producer::Announcer] | Producer | Announce a version |
| [`consumer::BlobRetriever`][hollow_native::consumer::BlobRetriever] | Consumer | Find and read blobs in the blob store |
| [`consumer::AnnouncementWatcher`][hollow_native::consumer::AnnouncementWatcher] | Consumer | Report the announced version |

The traits are synchronous (`std::io`), object safe, and `Send + Sync`;
errors are `io::Error`s (wrap a client's error with `io::Error::other`). An
adapter over an async client blocks on its runtime (tokio's
`Handle::block_on`, say), since cycles and refreshes run on blocking threads
anyway. The sections below implement all four over an object store, which
is the usual home of Hollow blobs. The crate ships filesystem
implementations of all four (`FilesystemPublisher`, `FilesystemAnnouncer`,
`FilesystemRetriever`, `FilesystemAnnouncementWatcher`) and in-memory ones
for tests; there are no cloud implementations, since they would bring
dependencies the crate does not have.

!!! hint "Think local first"
    Make your implementations easy to point at any environment, production
    included, from a developer's machine (with the right credentials). Then
    you can load the exact data a production consumer had at a given version
    into a test or a debugging session with a few lines of Rust, and inspect
    it with the [tools](tools.md).

## An object store

The examples need four operations from the store. Any object store client
can be wrapped to provide them:

```rust
/// What the adapters below need from an object store such as S3, GCS or
/// Azure Blob Storage. `put` replaces an object that exists; `get` returns
/// `None` for one that does not; deleting an object that does not exist
/// succeeds. A client of an async store blocks on its runtime here.
pub(crate) trait ObjectStore: Send + Sync {
    fn put(&self, key: &str, data: &mut dyn Read) -> io::Result<()>;
    fn get(&self, key: &str) -> io::Result<Option<Box<dyn Read + Send>>>;
    fn list(&self, prefix: &str) -> io::Result<Vec<String>>;
    fn delete(&self, key: &str) -> io::Result<()>;
}
```

The test that runs these examples uses an in-memory implementation; the
adapters do not depend on which store is behind the trait.

## Storing the blobs

Consumers look a snapshot up by version (or the newest one before it), and a
delta or reverse delta by the version it starts from
([Storing the blobs](../concepts/blob-store.md#storing-the-blobs)). The
adapters below name blobs as the filesystem layout does: `snapshot-<version>`,
`delta-<from>-<to>`, `reversedelta-<from>-<to>` and `header-<version>`,
which is how a [`Blob`][hollow_native::blob::Blob] displays.

### The publisher

A publisher stores each blob the producer staged:
[`StagedBlob`][hollow_native::producer::StagedBlob]'s `blob()` says which
blob it is, and `open()` reads its bytes.

```rust
/// A `Publisher` that stores each blob under `<namespace>/<name>`, with the
/// names of Hollow's filesystem layout.
struct BlobPublisher {
    store: Arc<dyn ObjectStore>,
    namespace: String,
}

impl Publisher for BlobPublisher {
    fn publish(&self, blob: &dyn StagedBlob) -> io::Result<()> {
        let key = format!("{}/{}", self.namespace, blob.blob());
        self.store.put(&key, &mut blob.open()?)
    }

    /// Called for each blob of a cycle that failed after publishing.
    fn withdraw(&self, blob: &Blob) -> io::Result<()> {
        self.store.delete(&format!("{}/{blob}", self.namespace))
    }
}
```

`withdraw` is optional: the trait's default leaves the blob. A cycle
publishes its blobs before it checks their integrity and validates the new
state; when either fails, or publishing fails part way, the producer
withdraws the blobs that cycle published, newest first, so that no consumer
finds a delta to a version that was never announced. Blobs are not withdrawn
when announcing fails, because the announcement may have reached consumers.
`FilesystemPublisher` and `InMemoryPublisher` implement it. Java's producer
has no counterpart and leaves a failed cycle's blobs in the store.

!!! warning "Several deltas can start at the same version"
    A failed cycle's blobs stay in the store when the publisher cannot
    withdraw them, when withdrawing fails, and in a store a Java producer
    wrote; a producer restored from a pinned version also publishes a second
    delta from that version. With names that include both versions, nothing
    is overwritten, and the retriever must choose (next section, and
    [Several deltas from one version](../concepts/blob-store.md#several-deltas-from-one-version)).

### The retriever

A retriever has three lookups and a method that opens what a lookup found.
Each lookup returns a `Blob`, the identity of the transition, or `None`
when the store has no such blob:

```rust
/// A `BlobRetriever` that reads what `BlobPublisher` stores.
struct ObjectStoreRetriever {
    store: Arc<dyn ObjectStore>,
    namespace: String,
}

impl ObjectStoreRetriever {
    /// The versions that end the names of the objects
    /// `<namespace>/<prefix><version>`.
    fn versions(&self, prefix: &str) -> io::Result<Vec<i64>> {
        let prefix = format!("{}/{prefix}", self.namespace);
        let keys = self.store.list(&prefix)?;
        Ok(keys
            .iter()
            .filter_map(|key| key[prefix.len()..].parse().ok())
            .collect())
    }
}

impl BlobRetriever for ObjectStoreRetriever {
    fn snapshot(&self, desired_version: i64) -> io::Result<Option<Blob>> {
        // The snapshot of desired_version or, if there is none, the newest
        // one before it.
        let best = self
            .versions("snapshot-")?
            .into_iter()
            .filter(|&version| version <= desired_version)
            .max();
        Ok(best.map(|version| Blob::Snapshot { version }))
    }

    fn delta(&self, current_version: i64, desired_version: i64) -> io::Result<Option<Blob>> {
        // Several deltas can start at one version: choose_delta picks the
        // one that leads to the desired version.
        let candidates: Vec<Blob> = self
            .versions(&format!("delta-{current_version}-"))?
            .into_iter()
            .map(|to| Blob::Delta {
                from: current_version,
                to,
            })
            .collect();
        Ok(choose_delta(&candidates, desired_version))
    }

    fn reverse_delta(
        &self,
        current_version: i64,
        desired_version: i64,
    ) -> io::Result<Option<Blob>> {
        let candidates: Vec<Blob> = self
            .versions(&format!("reversedelta-{current_version}-"))?
            .into_iter()
            .map(|to| Blob::ReverseDelta {
                from: current_version,
                to,
            })
            .collect();
        Ok(choose_delta(&candidates, desired_version))
    }

    fn open(&self, blob: &Blob) -> io::Result<Box<dyn Read + Send>> {
        let key = format!("{}/{blob}", self.namespace);
        self.store
            .get(&key)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, key))
    }
}
```

The delta lookups receive the version the refresh is heading for as well as
the current one; Java's do not. When several deltas start at the current
version, the retriever hands them to
[`choose_delta`][hollow_native::consumer::choose_delta], which picks the
delta with the highest to-version at or below the requested version (for
reverse deltas, the lowest at or above it). A refresh therefore reaches the
requested version whenever the store leads there, and never lands on a
rejected version on the way. `FilesystemRetriever` chooses the same way.

!!! differs "Differs from Java"
    Java's `HollowFilesystemBlobRetriever` takes whichever matching file the
    directory lists first, so a Java consumer can follow a failed cycle's
    delta: with double snapshots allowed it then falls back to a snapshot,
    and with double snapshots disallowed it stays on the rejected state.

!!! hint "Finding snapshots"
    The snapshot lookup lists every snapshot to find the newest one at or
    before the requested version. With many consumers starting at once, or a
    store that lists slowly, keep an index of the snapshot versions (an
    object the producer updates) instead of listing.

### A local blob store

[`FilesystemRetriever`][hollow_native::consumer::FilesystemRetriever] with a
`fallback` keeps a local copy of every blob a consumer downloads, as Java's
`withLocalBlobStore` does. It reads a blob from its directory when it is
there, and otherwise from the fallback, saving it as it reads (under a
temporary name, synced, then renamed, so a file under a blob's name is
always complete). A process that restarts on the same machine then loads
its snapshot from local disk. `max_blob_age` deletes local blobs older than
a given age, and `use_existing_stale_snapshot` takes the newest local
snapshot without asking the fallback (Java's `useExistingStaleSnapshot`).

## Announcing the state

Once a cycle's blobs are published and the state has passed validation, the
producer announces the version: it records the version where every consumer
watches, and consumers notice the change by polling or by a notification
([Announcing a version](../concepts/blob-store.md#announcing-a-version)).

### The announcer

```rust
/// An `Announcer` that writes the version to `<namespace>/announced.version`.
struct ObjectStoreAnnouncer {
    store: Arc<dyn ObjectStore>,
    namespace: String,
}

impl Announcer for ObjectStoreAnnouncer {
    fn announce(&self, version: i64, _metadata: &BTreeMap<String, String>) -> io::Result<()> {
        let key = format!("{}/announced.version", self.namespace);
        self.store.put(&key, &mut version.to_string().as_bytes())
    }
}
```

`metadata` is the version's header tags, among them `hollow.schema.hash`,
which a watcher can pass on to consumers that load a snapshot on a schema
change ([Double snapshots](consume.md#double-snapshots)). An object store is
a simple place for announcements, though not the most economical one for
frequent polling by many consumers; a key-value store or a notification
service suits announcements better. Only the announcer and the watcher need
to change for that.

### The announcement watcher

An [`AnnouncementWatcher`][hollow_native::consumer::AnnouncementWatcher] has
one method, `latest`, which returns the version to be on, or `None` when
nothing has been announced. A watcher only answers: a
[`Follower`][hollow_native::consumer::Follower] polls it and refreshes the
consumer when the answer changes, and code that is told of announcements by
other means (a message queue, a long poll) calls `consumer.refresh()`
itself.

!!! differs "Differs from Java"
    Java's watchers push announcements to their consumers
    (`subscribeToUpdates`); here a watcher only answers, and a `Follower`
    polls it.

```rust
/// An `AnnouncementWatcher` that reads `<namespace>/announced.version`; a
/// version in `<namespace>/pinned.version` overrides it.
struct ObjectStoreWatcher {
    store: Arc<dyn ObjectStore>,
    namespace: String,
}

impl ObjectStoreWatcher {
    fn read(&self, name: &str) -> io::Result<Option<i64>> {
        let Some(mut object) = self.store.get(&format!("{}/{name}", self.namespace))? else {
            return Ok(None);
        };
        let mut text = String::new();
        object.read_to_string(&mut text)?;
        let version = text.trim().parse().map_err(io::Error::other)?;
        Ok(Some(version))
    }
}

impl AnnouncementWatcher for ObjectStoreWatcher {
    fn latest(&self) -> io::Result<Option<VersionInfo>> {
        let version = match self.read("pinned.version")? {
            Some(pinned) => Some(pinned),
            None => self.read("announced.version")?,
        };
        Ok(version.map(|v| VersionInfo::announced(v, BTreeMap::new())))
    }
}
```

A refresh moves the consumer to whatever `latest` returns at that moment,
so a follower only has to notice that something changed. A watcher that
fails is reported to the consumer's listeners (`watch_failed`) and metrics
at every check, and the follower keeps polling.

### Putting it together

A service creates its producer, or its consumers, with these adapters in
place of the filesystem ones:

```rust
fn new_object_store_producer(
    store: Arc<dyn ObjectStore>,
    namespace: &str,
) -> Result<Producer, producer::Error> {
    Producer::builder(BlobPublisher {
        store: Arc::clone(&store),
        namespace: namespace.to_owned(),
    })
    .announcer(ObjectStoreAnnouncer {
        store,
        namespace: namespace.to_owned(),
    })
    .build()
}

fn new_object_store_consumer(
    store: Arc<dyn ObjectStore>,
    namespace: &str,
    cache_dir: &Path,
) -> Consumer {
    let remote = ObjectStoreRetriever {
        store: Arc::clone(&store),
        namespace: namespace.to_owned(),
    };
    // Blobs already downloaded are read from cache_dir; the others are
    // downloaded and saved there as they are read.
    let retriever = FilesystemRetriever::new(cache_dir).fallback(remote);
    Consumer::builder(retriever)
        .announcement_watcher(ObjectStoreWatcher {
            store,
            namespace: namespace.to_owned(),
        })
        .build()
}
```

The consumer then follows the store with `Follower::spawn`. The producer
restores at startup through an `ObjectStoreRetriever` and an
`ObjectStoreWatcher`, as the `start_producer` function of
[Produce](produce.md#restoring-at-startup) does with the filesystem ones.

## Pinning consumers

[Pinning](../concepts/blob-store.md#pinning) makes consumers go to a version
you choose instead of the announced one. The watcher above supports it:
when `<namespace>/pinned.version` exists, `latest` returns that version, and
consumers move to it, along reverse deltas when it is older than their
current version. Deleting the object unpins them, and they return to the
announced version. The test that runs these examples pins a consumer to an
earlier version and back.

!!! danger "Unpinning"
    After pinning because of bad data, do not simply unpin once the cause is
    fixed: the consumers would follow the deltas to the bad states again.
    Restart the producer, restore it from the pinned version
    ([`Producer::restore`][hollow_native::producer::Producer::restore] with
    that version), and let it run a cycle. It publishes a new delta from the
    pinned version, which the retriever above prefers to the old one because
    it leads to a later version, so the chain now skips the bad states. Unpin
    after that.

## Blob namespaces

Above, the [namespace](../concepts/blob-store.md#namespaces) is a key prefix
(`movies/prod`), passed to each adapter. Several data sets or environments
share one store by using different namespaces, and an old and a new producer
can run side by side when the data model changes in a way old consumers
cannot read ([Evolving a data model](../concepts/evolution.md#rolling-out-an-incompatible-change)).
Run one producer per namespace: Java's single-producer enforcer is not
ported, so electing the producer is the deployment's job.

## Metrics and alerts

The producer and the consumer report what an operator needs; wire them into
your monitoring once, when the service starts:

| Watch | From | Why |
| --- | --- | --- |
| Failed cycles | `producer::Metrics` ([Metrics](produce.md#metrics)), `Listener::cycle_completed` | Consumers stay on the last announced version until a cycle succeeds. |
| A new delta chain | `Listener::new_delta_chain` ([Listeners](produce.md#listeners)) | Consumers that hold a state will load a double snapshot. |
| Validation failures | `producer::Error::Validation`, `Listener::validation_completed` ([Validate](validate.md#when-a-cycle-fails-validation)) | The source of truth produced data a validator rejected. |
| Failed refreshes | `consumer::Metrics`, `RefreshListener::refresh_failed` ([Consume](consume.md#refresh-listeners)) | A consumer cannot reach the announced version. |
| Failed announcement checks | `Metrics::failed_watches`, `RefreshListener::watch_failed` | The watcher cannot read the announcement; the consumer stays where it is. |
| Attachments that failed to build | `consumer::Error::AttachmentFailed` from `bundle.get` | Requests that need that index or view fail for that version. |
| Consumer version against the announced version | `Bundle::version`, the watcher's `latest` | Consumers left behind, for example with double snapshots disallowed. |
| Process memory | the process's resident size | Double snapshots, held bundles and the allocator ([below](#the-memory-allocator)) raise it. |

## When things fail

* **A cycle fails**: `run_cycle` returns the error, the producer returns to
  the last announced state, and the next cycle publishes a delta from it
  ([Rolling back](produce.md#rolling-back)). Retry by running the next
  cycle; nothing needs cleaning up.
* **The producer process dies**: start a new one and
  [restore](produce.md#restoring-at-startup) before its first cycle.
* **The machine crashes**: the filesystem implementations sync what they
  write. `FilesystemPublisher` syncs each blob and the directory before
  the producer announces it; `FilesystemAnnouncer` writes the announcement
  under a temporary name, syncs it, renames it and syncs the directory, so
  that after a crash the announcement file holds the previous version or
  the new one, complete, never part of one (a temporary file named
  `.announced.version.*.tmp` may be left behind); a local blob store saves
  a blob under a temporary name and renames it once synced, so that a file
  under a blob's name is always complete. Adapters of your own should give
  the same guarantee: a blob is durable before `publish` returns, and an
  announcement never names a blob that a crash could lose.
* **A refresh fails**: the consumer keeps serving a complete state, the one
  it had or the last one it reached, and the next check of the announcement
  or call to `refresh` tries again. With double snapshots allowed, a refresh
  after a failed one loads a snapshot ([Double snapshots](consume.md#double-snapshots)).
* **A listener, validator or attachment builder panics**: a validator's
  panic is an `ERROR` result; a listener's or an attachment builder's
  propagates out of the cycle or refresh call, and the producer or consumer
  is left consistent with what it published (a follower catches it, counts
  it in `Metrics::follower_panics` and keeps following).
* **An attachment cannot be built for a version**: the version is
  published without it, and `bundle.get` returns
  `consumer::Error::AttachmentFailed` for that attachment alone; the next
  version builds it again ([Attachments](consume.md#attachments)).
* **Bad data was announced**: [pin](#pinning-consumers) consumers to the last
  good version, fix the source, then restore the producer from the pinned
  version before unpinning.

Each error's `Display` describes its own layer, and its `source()` returns
the error of the layer below, so that no message is printed twice. Log an
error with its causes by walking `source()`:

```rust
/// Prints an error and each of its causes. Each error's `Display` describes
/// its own layer only, and `source()` returns the layer below.
fn print_error(out: &mut impl io::Write, err: &dyn Error) -> io::Result<()> {
    writeln!(out, "error: {err}")?;
    let mut source = err.source();
    while let Some(cause) = source {
        writeln!(out, "  caused by: {cause}")?;
        source = cause.source();
    }
    Ok(())
}
```

A refresh that met a snapshot cut short in the store prints:

```text title="Output"
error: loading snapshot-1 failed
  caused by: in type Movie
  caused by: unexpected end of hollow blob data
```

The error types are enums, so code that must react to a cause matches on
the variant (`consumer::Error::Read`, `producer::Error::Validation`, ...)
rather than on the text.

## Capacity

A consumer needs memory for its state, plus a second copy of each type (or
shard) a delta changes while it applies the delta, plus a second copy of
everything during a double snapshot
([Memory, sharding and double snapshots](../concepts/memory-and-sharding.md)).
States are immutable and shared: a delta builds the types and shards it
changes and shares the others with the previous state, which is freed when
the last bundle holding it is dropped.

A producer holds its write state, with the records of the cycle being
added and those of the last announced state (the delta and reverse delta
are written from both), and the read state of the last announced version,
which is what its consumers hold. Writing a blob streams it: the type
shards are encoded on several threads and written, in order, as soon as
each one's turn comes, with the encoders at most two shards per thread and
32 MiB of encoded bytes ahead, so that writing a blob adds the shards in
flight to the producer's memory, not the whole blob. Measured with the
library's `write_memory` test, a measurement ignored by default (a
93.5 MiB snapshot in 4 MiB shards, on Linux), writing it raised the peak resident set by 0 MiB above the write
state's with one thread and 3 to 9 MiB with four. Where the staged blobs
go is the other part: `FilesystemBlobStager`, the default, writes them to
files, while `InMemoryBlobStager` keeps a cycle's blobs in memory until it
ends.

The settings that bound both:

### Shard size

The producer chooses each type's shard count from a target shard size, 16 MiB
by default (`ProducerBuilder::target_max_type_shard_size`): the smallest
power of two that keeps every shard under the target, chosen when the type
is first written ([Type sharding](../concepts/memory-and-sharding.md#type-sharding)).
A count can also be fixed per type: in the data model, with the `shards = N`
option (Java's `@HollowShardLargeType`, see
[Model your data](model-data.md#enums-dates-keys-and-shards)), or at run
time by registering the type with
[`WriteState::add_type_with_shards`][hollow_native::write::WriteState::add_type_with_shards]
before the data model is initialized:

```rust
fn pin_movie_shards(producer: &mut Producer, shards: u32) -> Result<(), Box<dyn Error>> {
    let model = Model::<Movie>::new()?;
    for schema in model.schemas() {
        if schema.name() == "Movie" {
            producer
                .write_state()
                .add_type_with_shards(schema.clone(), shards)?;
        }
    }
    producer.initialize_data_model_for::<Movie>()?;
    Ok(())
}
```

```text title="Output"
Movie shards: 4
```

Within a delta chain a type keeps its shard count, and a restored producer
takes the counts of the state it restores; `type_resharding(true)`
(experimental, as in Java) lets each cycle double or halve a type's count to
keep its shards near the target.

### Other settings

* **Double snapshots.** Restore the producer at startup, keep deltas in the
  store as long as consumers may need them, and decide whether consumers may
  load a double snapshot at all (`DoubleSnapshotConfig`,
  [Double snapshots](consume.md#double-snapshots)).
* **Held bundles.** Take the current bundle per request and drop it when
  the request ends ([Consistent reads](consume.md#consistent-reads)).
* **Untrusted stores.** A state takes memory for every ordinal up to each
  type's max ordinal, which the producer chooses: a blob of a few dozen
  bytes can declare a type of 2^29 empty records. `ReadOptions::max_ordinal`
  lowers the limit a consumer accepts (by default Java's, 2^29 - 1) to what
  its data model needs.

    !!! differs "Differs from Java"
        A blob declaring a type whose max ordinal is above the limit is
        refused with `DecodeError::MaxOrdinalLimit`; Java has no setting for
        it.
* **Delta threads.** `ReadOptions::max_threads` bounds the threads that
  apply a delta (types and shards are rebuilt in parallel; by default as
  many as the machine has cores).
* **Holes.** Run a [compaction cycle](produce.md#compacting-data) when a type
  lost many records, with `approx_delta_bytes_per_cycle` to bound the delta.
* **Blob size.** `ProducerBuilder::compressor` compresses blobs in the
  store; consumers then need `ConsumerBuilder::compressor` with the same
  [`Compressor`][hollow_native::blob::Compressor]. The crate ships the trait
  and no codec: implement it over the compression crate you use.

## The memory allocator

Hollow states are large allocations, replaced on every delta and every
snapshot: a refresh builds the next state's arrays, and the previous
state's are freed once no bundle holds them. With glibc's default allocator
settings (the system allocator of a Rust program on most Linux
distributions), memory freed in large blocks is returned to the operating
system, and the next state's arrays fault it back in, page by page. The Go
and Java runtimes keep that memory in their heaps instead. The effect shows
in system CPU time, and in the latency of snapshot loads and delta
applications.

It was measured on the performance comparison's data set (40,000 records,
the [recorded run](../compatibility/performance.md#rust)'s), with the parity
driver's release build, in 14 interleaved rounds on a loaded 4-CPU machine:

* repeated snapshot loads took 5.4 ms at their best with the default
  settings, against Go's 4.1 ms, and 2.1 ms with `MALLOC_TRIM_THRESHOLD_`
  and `MALLOC_MMAP_THRESHOLD_` raised to 256 MiB, for a peak resident size
  of 12.4 MiB instead of 11.3 MiB;
* applying a chain of deltas used 12 ms of system CPU per iteration with
  the default settings, and 5.6 ms with the thresholds raised.

Those are the numbers of that data set on that machine; measure your own
service before and after. What to do, for a service that refreshes often or
loads large states:

* **Raise both glibc thresholds**, in the service's environment, so that
  freed memory stays with the allocator for the next state:

    ```bash
    MALLOC_TRIM_THRESHOLD_=268435456 MALLOC_MMAP_THRESHOLD_=268435456 ./movie-service
    ```

    Set both: setting either one turns off glibc's dynamic adjustment of the
    mmap threshold (see `mallopt(3)`), and the trim threshold alone then
    leaves every large array mapped and unmapped on its own.
    `GLIBC_TUNABLES=glibc.malloc.trim_threshold=268435456:glibc.malloc.mmap_threshold=268435456`
    is the same setting in glibc's tunables syntax.
* **Or use an allocator that retains freed memory**, as many Rust services
  already do for other reasons, by declaring it as the program's
  `#[global_allocator]`. The crate has no opinion about which: it allocates
  through the global allocator like any Rust code.

The cost is a slightly higher resident size: memory freed by an old state
stays in the process, ready for the next one, rather than going back to the
operating system between refreshes. Other allocators and platforms behave
differently: the measurement above is of glibc's allocator on Linux.

## Cleaning the blob store

A producer never deletes old blobs, and Java's
`HollowFilesystemBlobStorageCleaner` is not ported. Clean the blob store with
your storage's own tools (an S3 lifecycle rule that expires objects after some
days, for example), and keep enough history for the versions you might pin
consumers to. On the consumer side, `FilesystemRetriever::max_blob_age`
removes old blobs from a local blob store.
