# Consume

A [`Consumer`][hollow_native::consumer::Consumer] keeps a state in memory in
step with the blob store, and publishes each version it reaches as a
*bundle* of the state and the values attached to it. This page covers
creating and configuring one, with each option mapped to Java's builder;
attachments; refreshing; refresh listeners and metrics; double snapshot
settings; reading one consistent version; holding versions; and filtering
out types. After it you can run consumers in a service and observe them.
{ .hn-lead }

How a consumer chooses its blobs, and what double snapshots, version holds
and consistent reads mean, is explained in
[Producers and consumers](../concepts/producers-and-consumers.md#the-consumer).

## Creating a consumer

A consumer moves to a requested version along an *update plan*: from no
state, the nearest snapshot at or before the version and the deltas after
it; from a state, forward deltas when moving to a later version and reverse
deltas when moving to an earlier one; and a fresh snapshot when no delta
path exists or the path is too long. The planning is Java's
`HollowUpdatePlanner`, which the parity suite compares transition by
transition. [`Consumer::builder`][hollow_native::consumer::Consumer::builder]
takes the blob retriever, and the
[`ConsumerBuilder`][hollow_native::consumer::ConsumerBuilder] the other
options:

```rust
fn new_configured_consumer(
    publish_dir: &Path,
    log: impl Write + Send + 'static,
    metrics: ConsumerMetrics,
) -> Consumer {
    let mut double_snapshot = DoubleSnapshotConfig::default();
    double_snapshot.max_deltas_before_double_snapshot = 32;
    Consumer::builder(FilesystemRetriever::new(publish_dir))
        .announcement_watcher(FilesystemAnnouncementWatcher::new(publish_dir))
        .listener(RefreshLog {
            out: Mutex::new(log),
        })
        .metrics_collector(metrics)
        .double_snapshot(double_snapshot)
        .read_options(ReadOptions::new().max_threads(4))
        .build()
}
```

<div class="hn-mapping" markdown>

| Java builder method | Rust | Notes |
| --- | --- | --- |
| `withBlobRetriever` | `Consumer::builder(retriever)` | Required. |
| `withLocalBlobStore` | `FilesystemRetriever::new(dir).fallback(remote)` | See [A local blob store](production.md#a-local-blob-store). |
| `withAnnouncementWatcher` | `announcement_watcher` | Without one, `refresh` moves to the latest version the blob store reaches. |
| `withRefreshListener` | `listener`, and `Consumer::add_listener`, `remove_listener` | See [Refresh listeners](#refresh-listeners). |
| `withGeneratedAPIClass`, `getAPI()` | `Consumer::attach(model)`, `bundle.get(&attachment)` | A typed view is an attachment ([Attachments](#attachments)). |
| `withFilterConfig`, `withTypeFilter` | `read_options(ReadOptions::new().filter(filter))` | See [Filtering](#filtering). |
| `withDoubleSnapshotConfig` | `double_snapshot` | See [Double snapshots](#double-snapshots). |
| `withMetricsCollector` | `metrics_collector` | See [Metrics](#metrics). |
| (a retriever that decompresses) | `compressor` | Decompresses blobs a producer compressed with `ProducerBuilder::compressor`. |
| `withRefreshExecutor` | none | A [`Follower`][hollow_native::consumer::Follower] refreshes on a thread of its own; any thread may call `refresh`. |
| `withObjectLongevityConfig`, `withObjectLongevityDetector` | none | Not needed: see [Consistent reads](#consistent-reads). |
| `withMemoryRecyclingMode`, `withExperimentalFeatures` | none | JVM memory management; not applicable. |
| (none) | `read_options(ReadOptions::new().max_threads(n))` | How many threads apply a delta: types and shards are rebuilt in parallel. |
| (none) | `read_options(ReadOptions::new().max_ordinal(limit))` | The highest max ordinal a blob may declare; see [Run in production](production.md#capacity). |

</div>

A consumer is `Send + Sync`: share it as an `Arc<Consumer>` between the
threads that read and the one that refreshes.

## Attachments

Java's consumer exposes one mutable state engine, and the indexes and the
generated API that read it listen for each delta and update themselves in
place. The Rust consumer instead publishes, for each version, an immutable
[`Bundle`][hollow_native::consumer::Bundle]: the version, its
[`ReadState`][hollow_native::read::ReadState], and a value for every
*attachment*, built for that state before the bundle becomes current. A
reader therefore never sees a state and an index of different versions,
and never waits for an index to be built.

[`Consumer::attach`][hollow_native::consumer::Consumer::attach] registers
anything that implements [`Attach`][hollow_native::consumer::Attach]: a
[`Model`][hollow_native::model::Model], which gives a typed
[`View`][hollow_native::model::View] per version
(`consumer.attach(movies.clone())`); a typed index, whose attachment the
model gives (`consumer.attach(movies.primary_key_index())`, and
`unique_index`, `hash_index`, `hash_index_with_select`:
[Index and query](index-and-query.md#indexes-attached-to-a-consumer)); or
any closure from a `&ReadState` to a value, built from scratch for every
version. [`attach_index`][hollow_native::consumer::Consumer::attach_index]
attaches any other index, a generic one or one of your own, from a closure
that builds it. The consumer updates an attached index from the previous
version's with the delta's changes when that is cheaper than a rebuild.
Each returns an [`Attachment`][hollow_native::consumer::Attachment] handle,
which reads its value from any bundle in O(1), typed: `bundle.get(&by_id)`
is a `Result<&PrimaryKeyIndex<Movie>, consumer::Error>`. The
[Walkthrough](walkthrough.md#consuming-a-data-snapshot) attaches a view and
two indexes.

**Attach once, before the first refresh.** An attachment registered later
is built at once for the current version, on the calling thread, and the
consumer publishes a new bundle of the same version that carries it;
bundles published before do not carry it (`consumer::Error::NotAttached`).
Keep the `Attachment` handles for the life of the service: dropping every
clone of one detaches it, and later bundles no longer build it.

When a refresh builds several attachments, it builds them in parallel, on
up to `max_threads` threads, before it publishes the bundle.

!!! differs "Differs from Java"
    When building an attachment fails for a version (an index whose key path
    crosses a null reference, say), the version is published anyway: the
    bundle holds the error for that attachment alone, which
    `bundle.get(&attachment)` returns as `consumer::Error::AttachmentFailed`,
    and every other reader goes on. The next version builds it from
    scratch. In Java, indexes and the generated API are updated by the
    refresh itself, as listeners of the delta being applied, so their
    failure is the refresh's.

An attachment builder that panics is not an error result: the panic
propagates out of the refresh call, nothing is published, the refresh lock
is released as the panic unwinds, and the consumer stays on the bundle it
had, usable, its next refresh planned from there. A refresh listener that
panics does the same (but in `refresh_successful`, which comes after the
new bundle is published). A [`Follower`](#refreshing) catches such a
panic, counts it in `Metrics::follower_panics`, and keeps following.

## Refreshing

[`refresh`][hollow_native::consumer::Consumer::refresh] (Java's
`triggerRefresh`) moves to the announced version,
[`refresh_to`][hollow_native::consumer::Consumer::refresh_to]
(`triggerRefreshTo`) to a given one, and
[`refresh_with`][hollow_native::consumer::Consumer::refresh_with] to either,
with a [`CancelToken`][hollow_native::consumer::CancelToken] that stops it.
Each returns the bundle current when it ends. Refreshes run one at a time:
a refresh called while another runs waits for it. A refresh never moves to,
or through, a version above the one requested; when the blob store does not
lead to that version, it succeeds at the nearest version below it that it
reaches.

A [`Follower`][hollow_native::consumer::Follower] refreshes in the
background: `Follower::spawn(consumer, interval)` starts a thread that
checks the announcement at once and then every `interval` (Java's
filesystem watcher checks every second), and refreshes when it changes. A
failing watcher or refresh is reported to the listeners and counted in the
metrics, and the follower keeps following; dropping it, or `stop`, ends the
thread. `wait_for_initial_load(timeout)` blocks until the first version is
published, which suits a readiness check.

A refresh can be bounded in time, or stopped at shutdown, by cancelling its
token from another thread. A cancelled refresh publishes nothing, and the
consumer stays on the bundle it had:

```rust
/// Refreshes to the announced version, giving up after `timeout`: the
/// consumer then stays on the version it had.
fn refresh_within(consumer: &Consumer, timeout: Duration) -> Result<Arc<Bundle>, consumer::Error> {
    let cancel = CancelToken::new();
    let (done, finished) = mpsc::channel::<()>();
    thread::scope(|scope| {
        let cancel = &cancel;
        scope.spawn(move || {
            if finished.recv_timeout(timeout) == Err(RecvTimeoutError::Timeout) {
                cancel.cancel();
            }
        });
        let result = consumer.refresh_with(RefreshTarget::Announced, cancel);
        drop(done); // the refresh ended: the timer stops
        result
    })
}
```

A failed refresh leaves the consumer on a complete version: when a delta
plan fails part way, the consumer publishes the last version it reached,
as Java's stays there, and the transition that failed is remembered, so
that the next refresh loads a snapshot instead (if double snapshots are
allowed); `clear_failed_transitions` forgets them.

!!! differs "Differs from Java"
    A refresh publishes one bundle, for the version it ends on, even when
    its plan crosses several versions: attachments are built once per
    refresh, and readers never see the versions in between. Java's consumer
    applies each delta to its state engine in place, and its listening
    indexes update once per delta.

### Synchronous by design

Blob I/O is `std::io::Read`, and refreshes block the calling thread. There
is no async runtime and no thread that outlives a call: background refreshes
are the `Follower`'s, which a program starts explicitly. An async program
calls `consumer.current()` directly, which never waits on a refresh, and
runs refreshes on a blocking thread, such as tokio's
`spawn_blocking(move || consumer.refresh())`.

## Refresh listeners

A [`RefreshListener`][hollow_native::consumer::RefreshListener] is told of
each refresh: the version detected, the start, the planned transitions,
each blob loaded, each snapshot and delta applied (with the `ReadState`
reached), the update, and the success or failure; and of a watcher that
fails. Every method has an empty default (Java's `AbstractRefreshListener`),
so a listener implements the events it needs. Listeners run on the
refreshing thread, in the order they were added.

```rust
/// Logs failed refreshes and failed announcement checks to `out`.
struct RefreshLog<W> {
    out: Mutex<W>,
}

impl<W: Write + Send> RefreshListener for RefreshLog<W> {
    fn refresh_failed(
        &self,
        before: Option<i64>,
        after: Option<i64>,
        requested: i64,
        error: &consumer::Error,
    ) {
        let mut out = self.out.lock().unwrap();
        let _ = writeln!(
            out,
            "hollow: refresh from {before:?} to {requested} failed at {after:?}: {error}"
        );
    }

    fn watch_failed(&self, error: &consumer::Error) {
        let mut out = self.out.lock().unwrap();
        let _ = writeln!(out, "hollow: the announcement cannot be read: {error}");
    }
}
```

One trait covers Java's `RefreshListener`, `TransitionAwareRefreshListener`
(`transitions_planned`, `snapshot_applied`, `delta_applied`) and the version
detection of `VersionDetectedListener`. A listener must not refresh the
consumer it listens to, nor attach to it: those calls panic when made from
code that runs for a refresh.

## Metrics

A consumer reports its [`Metrics`][hollow_native::consumer::Metrics] to a
[`MetricsCollector`][hollow_native::consumer::MetricsCollector] after every
refresh that succeeds or fails: refreshes succeeded and failed, the current
version, the number of records of the current state, the time of the last
successful refresh (Java's `HollowConsumerMetrics`), the failed snapshot and
delta transitions remembered, the watcher's failures and the panics a
follower caught. `Consumer::metrics` returns them at any time:

```rust
/// Keeps the consumer's latest metrics for a metrics endpoint to read.
#[derive(Clone, Default)]
struct ConsumerMetrics {
    latest: Arc<Mutex<Metrics>>,
}

impl MetricsCollector for ConsumerMetrics {
    fn collect(&self, metrics: &Metrics) {
        *self.latest.lock().unwrap() = metrics.clone();
    }
}
```

A gauge of the consumer's version against the announced version shows
consumers that fall behind.

## Double snapshots

[`DoubleSnapshotConfig`][hollow_native::consumer::DoubleSnapshotConfig]
controls when a consumer that holds a state may load a snapshot instead of
deltas ([Double snapshots](../concepts/memory-and-sharding.md#double-snapshots)):
when no delta path leads to the requested version, when the path is longer
than `max_deltas_before_double_snapshot` (32 by default), or after a failed
refresh.

With `allow_double_snapshot` set to `false`, a consumer that holds a state
never loads a snapshot; it stays on its delta chain, and a refresh it cannot
complete with deltas leaves it at the furthest version the deltas reach.
Use a refresh listener or the bundle's version to detect consumers left
behind. With `double_snapshot_on_schema_change`, a consumer loads a snapshot
when the announced version's schema hash differs from its own; this needs
an announcement watcher that reports metadata
([`VersionInfo::metadata`][hollow_native::consumer::VersionInfo]).
`force_double_snapshot_next_update` makes the next refresh load a snapshot,
if double snapshots are allowed.

!!! differs "Differs from Java"
    A consumer with no state yet loads its first snapshot even when double
    snapshots are disallowed; Java's consumer stays empty in that case.

## Consistent reads

Java's consumer has a refresh lock (`getRefreshLock()`) that a long task
holds to keep the data from changing under it. The Rust consumer needs
none: [`Consumer::current`][hollow_native::consumer::Consumer::current]
returns an `Arc<Bundle>`, whose state and attachments are immutable and stay
valid however the consumer moves on. It never waits for a refresh in
progress. A task that reads one consistent version takes the bundle once
and uses it throughout:

```rust
fn handle_request(
    out: &mut impl Write,
    consumer: &Consumer,
    movies: &Attachment<View<Movie>>,
) -> Result<(), Box<dyn Error>> {
    let bundle = consumer.current(); // one version for the whole request
    let view = bundle.get(movies)?;
    writeln!(out, "{} movies:", view.len())?;
    for movie in view.all() {
        if let Some(title) = movie.title() {
            writeln!(out, "- {title}")?;
        }
    }
    Ok(())
}
```

```text title="Output"
4 movies:
- The Matrix
- Beasts of No Nation
- Goodfellas
- Inception
```

`current` clones a shared pointer under a lock held only for that, about
ten nanoseconds from one thread. A thread that takes the current bundle for
every small unit of work, at a high rate on many threads, keeps a
[`BundleReader`][hollow_native::consumer::BundleReader] instead
(`consumer.reader()`, one per thread), whose `current` reads one shared
counter and takes the lock only after a new bundle was published.

Holding a bundle keeps its memory alive. Types a delta did not change are
shared between versions, but every changed type exists twice for as long as
a reader holds the old version, so **drop the bundle when the request
ends**: do not keep bundles, handles or views in long-lived structures.

The same immutability replaces Java's *object longevity*. In Java, a
generated object holds a reference to the read state engine and an
ordinal; when the consumer applies a delta, the engine changes under it,
and an object kept from before can read data of the new state, or of
nothing. Object longevity keeps old data reachable for a grace period and
detects stale use. In Rust, a handle borrows the bundle's state (`MovieRef<'a>`
cannot outlive it, which the compiler checks), and every handle, view and
`ReadState` taken earlier keeps reading the version it came from; the cost
is the memory it retains.

## Version holds

A *version hold* (Java's `HollowVersionHold`) keeps a version readable
when a task needs it longer than a request. In Rust, a hold is a bundle
kept: `consumer.current()`, held as long as the task needs it. Holds also
compute what changed between two versions of one delta chain, with
[`ReadState::changes_since`][hollow_native::read::ReadState::changes_since]
(Java's `HollowVersionDiff`):

```rust
fn print_changes(
    out: &mut impl Write,
    older: &Bundle,
    newer: &Bundle,
) -> Result<(), Box<dyn Error>> {
    let changes = newer
        .state()
        .changes_since(older.state())
        .ok_or("the versions are not on one delta chain")?;
    for (type_name, changes) in changes.iter() {
        let (removed, added) = (changes.removed().len(), changes.added().len());
        writeln!(out, "{type_name}: {removed} removed, {added} added")?;
    }
    Ok(())
}
```

Between the two versions of the [Walkthrough](walkthrough.md#producing-a-delta),
one movie was removed and two added:

```text title="Output"
Movie: 1 removed, 2 added
```

`removed` holds ordinals of the older version and `added` ordinals of the
newer one, as [`OrdinalSet`][hollow_native::read::OrdinalSet]s; read them
through the corresponding bundle's state. The changes are computed from the
deltas, at a cost proportional to the records they changed: a state records
the deltas applied after it for as long as it is alive. `changes_since`
returns `None` when the two states are not on one delta chain (a snapshot
was loaded in between).

!!! differs "Differs from Java"
    A hold is a bundle kept: holding one never stops the consumer from
    refreshing, unlike Java's held versions, which limit how far a consumer
    moves past the oldest hold, and the versions the consumer passed through
    are not kept. The cost of a hold is its memory.

## Filtering

A consumer that does not need every type can skip loading some
([Filtering](../concepts/filtering.md)). A
[`TypeFilter`][hollow_native::read::TypeFilter] has the rules of Java's
`TypeFilter`, and the consumer's
[`ReadOptions`][hollow_native::read::ReadOptions] apply it to every snapshot
it loads and every delta applied after it:

```rust
fn new_movies_only_consumer(publish_dir: &Path) -> Consumer {
    let filter = TypeFilter::new().exclude_field_recursive("Movie", "actors");
    Consumer::builder(FilesystemRetriever::new(publish_dir))
        .read_options(ReadOptions::new().filter(filter))
        .build()
}
```

`exclude_field_recursive` excludes the types the field leads to, here
`SetOfActor` and `Actor`. The rules apply in the order they are added, and
for each type the last rule that matches decides; `include`, `exclude` and
their `_field` and `_recursive` variants combine as in Java. There is no
build step: each method adds a rule and returns the filter. The filtered
consumer holds a single type:

```text title="Output"
Movie @PrimaryKey(id) {
	long id;
	string title;
	int releaseYear;
	SetOfActor actors;
}
```

!!! warning "Excluded fields stay in the schema"
    As in Java, excluding a field of a type that is still loaded does not
    remove the field: `Movie` keeps its `actors` reference, and only the
    referenced types are gone. Read through a typed view, the reference
    is set but leads to an empty set:

    ```rust
    fn print_actor_count(out: &mut impl Write, view: &View<Movie>, id: i64) -> std::io::Result<()> {
        for movie in view.all().filter(|movie| movie.id() == Some(id)) {
            let actors = movie.actors();
            let (set, count) = (actors.is_some(), actors.map_or(0, |a| a.len()));
            writeln!(out, "movie {id}: actors set {set}, {count} actors")?;
        }
        Ok(())
    }
    ```

    ```text title="Output"
    movie 6: actors set true, 0 actors
    ```

    Code that runs on a filtered consumer must not read filtered data, since
    it cannot tell "filtered out" from "empty".

`ReadOptions::read_snapshot` applies a filter when reading a snapshot
without a consumer ([Use the state engines](state-engines.md)).
