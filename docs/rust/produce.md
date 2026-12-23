# Produce

A [`Producer`][hollow_native::producer::Producer] turns your source of truth
into published states. This page covers creating and configuring one, with
each option mapped to Java's builder, and running it: cycles, snapshots
between deltas, listeners, metrics, restoring at startup, rolling back, the
incremental producer and compaction. After it you can run a producer in a
service and know how it behaves when something fails.
{ .hn-lead }

What a cycle does, stage by stage, and why a producer restores at startup is
explained in [Producers and consumers](../concepts/producers-and-consumers.md).

## Creating a producer

A producer runs cycles. In each one it mints a version, has your closure
add the complete data set, and, when the data changed, publishes the blobs,
checks their integrity, runs the validators and announces the version. If
any stage fails, the producer returns to the last announced state and
`run_cycle` returns the error; the next cycle starts from that state.

Cycle-level methods take `&mut self`, so cycles, restores and compactions
run one at a time, and the borrow checker sees to it: share a producer
between threads behind a `Mutex` if several must drive it. The producer is
`Send + Sync`, and so is everything it holds. It is synchronous: a cycle
blocks the calling thread, and an async program runs cycles on a blocking
thread (`spawn_blocking`, in tokio).

[`Producer::builder`][hollow_native::producer::Producer::builder] takes the
publisher, and the [`ProducerBuilder`][hollow_native::producer::ProducerBuilder]
the other options:

```rust
fn new_configured_producer(
    publish_dir: &Path,
    staging_dir: &Path,
    log: impl Write + Send + 'static,
    metrics: ProducerMetrics,
) -> Result<Producer, producer::Error> {
    Producer::builder(FilesystemPublisher::new(publish_dir))
        .announcer(FilesystemAnnouncer::new(publish_dir))
        .listener(CycleLog {
            out: Mutex::new(log),
        })
        .metrics_collector(metrics)
        .blob_stager(FilesystemBlobStager::new(staging_dir))
        .num_states_between_snapshots(4)
        .target_max_type_shard_size(16 << 20)
        .build()
}
```

<div class="hn-mapping" markdown>

| Java builder method | Rust | Notes |
| --- | --- | --- |
| `withPublisher` | `Producer::builder(publisher)` | Required. |
| `withAnnouncer` | `announcer` | Without one, versions are published but never announced. |
| `withValidators`, `withListeners` | `validator`, `listener`, and `Producer::add_validator`, `add_listener`, `remove_listener` | See [Validate](validate.md) and [Listeners](#listeners). |
| `withBlobStagingDir` | `blob_stager(FilesystemBlobStager::new(dir))` | Where blobs are written before publishing; the system's temporary directory by default. |
| `withBlobStager` | `blob_stager` | `InMemoryBlobStager` keeps blobs in memory instead of files. |
| `withNumStatesBetweenSnapshots` | `num_states_between_snapshots` | See [Snapshots between deltas](#snapshots-between-deltas). |
| `withTargetMaxTypeShardSize` | `target_max_type_shard_size` | 16 MiB by default, as in Java. See [Capacity](production.md#capacity). |
| `withTypeResharding` | `type_resharding` | Experimental, as in Java. Requires the integrity check; `build` refuses it without. |
| `withVersionMinter` | `version_minter` | The default, `VersionMinterWithCounter`, mints Java's format: the UTC time as `yyyyMMddHHmmss` followed by a three-digit counter. Any `Fn() -> i64` closure is a minter. |
| `withMetricsCollector` | `metrics_collector` | See [Metrics](#metrics). |
| `withSkipValidation` | `skip_validation` | A function consulted at every cycle. |
| `noIntegrityCheck` | `integrity_check(false)` | The check is on by default. |
| `withBlobCompressor` | `compressor` | A [`blob::Compressor`][hollow_native::blob::Compressor]; consumers use the same one (`ConsumerBuilder::compressor`). No codec ships with the crate. |
| `build`, `buildIncremental` | `build`, `build_incremental` | |
| `withSnapshotPublishExecutor` | none | Not ported: snapshots are published within the cycle. |
| `withBlobStorageCleaner` | none | Not ported; see [Cleaning the blob store](production.md#cleaning-the-blob-store). |
| `withPartitionedOrdinalMap`, `withIgnoreSoftLimits` | none | Not ported: a type holds at most 2^29 records. |
| `withSingleProducerEnforcer`, `enablePrimaryProducer` | none | Not ported: run one producer per namespace, or elect one yourself. |
| `withOptionalPartConfig` | none | Not ported. |
| `withUpdatePlanVerifier` | none | Not ported. |
| `withFocusHoleFillInFewestShards` | none | Not ported: experimental in Java. |

</div>

[Not ported](../compatibility/not-ported.md#rust) gives the reason for each
feature of the last group.

## Running cycles

[`Producer::run_cycle`][hollow_native::producer::Producer::run_cycle] runs one
cycle. Its closure receives the [`Cycle`][hollow_native::producer::Cycle] and
adds the complete data set through writers it hands out; `writer.add` adds a
value and everything it references, and [Add records](add-records.md) shows
the other ways to add records, from several threads too. The closure returns
a `Result` of its own error type; an error fails the cycle with
[`producer::Error::Populate`][hollow_native::producer::Error::Populate]:

```rust
fn run_or_report(producer: &mut Producer, movies: &[Movie]) -> Result<(), Box<dyn Error>> {
    let result = producer.run_cycle(|cycle| {
        let mut writer = cycle.writer();
        for movie in movies {
            writer.add(movie)?;
        }
        if movies.is_empty() {
            return Err("the source of truth returned no movies".into());
        }
        Ok::<(), Box<dyn Error + Send + Sync>>(())
    });
    match result {
        Ok(version) => println!("consumers are on {version:?}"),
        // The producer is back on the last announced state; the next cycle
        // publishes a delta from it.
        Err(producer::Error::Populate(err)) => eprintln!("the cycle was abandoned: {err}"),
        Err(err) => return Err(err.into()),
    }
    Ok(())
}
```

`run_cycle` returns the version consumers are announced to after the cycle:
the new version when the cycle published one, the last announced version
when nothing changed (the producer then publishes nothing, Java's "no
delta"), and `None` when nothing was ever announced. Each cycle adds every
record of the data set; a record that is not added again is removed from
the new state, and records added through `write_state()` outside a cycle
are discarded when the next cycle starts.

### Snapshots between deltas

By default the producer publishes a snapshot for every new state.
With `num_states_between_snapshots(4)`, it publishes a snapshot every fifth
successful state after the initial snapshot. The first state published
with a changed schema gets a snapshot and restarts the count. If no
records change, the cycle still publishes nothing. Failed cycles leave
the count unchanged.

Between snapshots, a new consumer loads a snapshot at or before the
announced version and follows the [delta chain](../concepts/states-and-deltas.md#delta-chains).
If the nearest snapshot leads to a dead end, the consumer checks up to
32 earlier snapshots for a better path to that specific version.
When you request the latest available version without an announcement,
the consumer starts from the newest snapshot. Use an announcement watcher
if your store can retain blobs from rejected cycles.

## Listeners

A [`Listener`][hollow_native::producer::Listener] is told of every stage of a
producer: Java's `HollowProducerListener` and its stage interfaces
(`CycleListener`, `PopulateListener`, `PublishListener`,
`IntegrityCheckListener`, `ValidationStatusListener`, `AnnouncementListener`,
`RestoreListener`, `IncrementalPopulateListener`,
`DataModelInitializationListener`) in one trait whose every method has an
empty default, so a listener implements only what it needs. This one logs
each cycle:

```rust
/// Logs every cycle to `out` (standard error, say).
struct CycleLog<W> {
    out: Mutex<W>,
}

impl<W: Write + Send> Listener for CycleLog<W> {
    fn new_delta_chain(&self, version: i64) {
        let mut out = self.out.lock().unwrap();
        let _ = writeln!(out, "hollow: version {version} starts a new delta chain");
    }

    fn cycle_completed(&self, status: &Status<'_>, _: Option<&ProducedState<'_>>) {
        let (version, elapsed) = (status.version, status.elapsed);
        let mut out = self.out.lock().unwrap();
        let _ = match status.error {
            None => writeln!(out, "hollow: cycle {version} done in {elapsed:?}"),
            Some(err) => writeln!(out, "hollow: cycle {version} failed: {err}"),
        };
    }
}
```

Listeners run on the cycle's thread, in registration order, and take `&self`:
a listener that keeps state uses a `Mutex` or atomics. `new_delta_chain`
deserves an alert in most deployments: it means the cycle starts without a
previous state, so consumers that hold a state will need a
[double snapshot](../concepts/memory-and-sharding.md#double-snapshots).

Listeners cannot veto a cycle: Java's `VetoableListener` is not ported, and
validators decide whether a state is announced.

!!! differs "Differs from Java"
    A listener that panics does not fail the cycle as an error would: the
    panic propagates out of `run_cycle`, where Java logs a listener's
    exception and goes on. The producer is left consistent with what it
    published and announced, and usable; the
    [`Listener`][hollow_native::producer::Listener] documentation says,
    event by event, what was published.

## Metrics

A [`MetricsCollector`][hollow_native::producer::MetricsCollector] receives the
producer's [`Metrics`][hollow_native::producer::Metrics] after every cycle:
cycles completed, succeeded and failed, the number of records of the last
announced state, the time of the last success and the last announced
version. Expose them however your service exposes metrics:

```rust
/// Keeps the producer's latest metrics for a metrics endpoint to read.
#[derive(Clone, Default)]
struct ProducerMetrics {
    latest: Arc<Mutex<Metrics>>,
}

impl MetricsCollector for ProducerMetrics {
    fn collect(&self, metrics: &Metrics) {
        *self.latest.lock().unwrap() = metrics.clone();
    }
}
```

The producer updates its metrics, and moves to the version it announced,
before its listeners hear of the announcement (`announcement_completed`)
and of the cycle's end (`cycle_completed`), so that a listener reading
`Producer::metrics()` sees the cycle it is told of.
`Producer::metrics()` returns the same values on demand. Java's producer
metrics also report per-type heap footprints and blob counts; the Rust
metrics do not.

## Restoring at startup

A producer that restarts should restore the last announced state before its
first cycle, so that the cycle publishes a delta instead of starting a new
delta chain. [`Producer::restore`][hollow_native::producer::Producer::restore]
is Java's `HollowProducer.restore(version, blobRetriever)`: it loads the
version through the retriever the way a consumer does and continues the
chain from it.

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

Because it loads the announced state the way a consumer does, the restore
works when the producer publishes [snapshots between deltas](#snapshots-between-deltas).
The data model must be initialized first (`initialize_data_model_for` or
`initialize_data_model`), or `restore` fails with
`producer::Error::NoDataModel`: the producer restores only the types it
still produces, and carries a type whose schema changed over field by field.
A state you already hold, such as a consumer bundle's, can be restored with
`Producer::restore_from_state` instead; it is shared, not copied, and stays
usable. That state must hold the whole data set. `ReadState::is_filtered`
reports whether a [type filter](consume.md#filtering) left out a type or
field or a delta introduced one the loaded schema could not retain.
In either case `restore_from_state` returns `producer::Error::FilteredState`.
Load an unfiltered snapshot with the current schema. A failed restore
leaves the producer unchanged.

A restore can succeed after a list, set or map changes its schema under
the same name. The default integrity check then fails the first cycle
that publishes a new version with `producer::Error::IncompatibleCollection`.
See [Incompatible changes](../concepts/evolution.md#incompatible-changes)
for how to migrate.

!!! differs "Differs from Java"
    Java's `restore` falls back to the nearest version below the requested
    one when the store does not reach it; `Producer::restore` fails with
    `producer::Error::RestoreVersion` instead. Java's
    `HollowWriteStateEngine.restoreFrom` accepts a filtered read state;
    Rust refuses it.

Restoring from a version older than the announced one
[truncates the delta chain](../concepts/producers-and-consumers.md#restoring-at-startup):
the next cycle publishes a delta from that older version, which is how a
producer recovers after [pinning](production.md#pinning-consumers).

## Rolling back

A cycle fails when your closure returns an error, when a value is refused,
when staging or publishing fails, when the integrity check fails, when a
validator fails, or when announcing fails, each with its variant of
[`producer::Error`][hollow_native::producer::Error]. In every case the
producer discards the new state, keeps the last announced one as its
previous state, and the next successful cycle publishes a delta from it. The
version the failed cycle published blobs for is never announced.

The producer then withdraws what the failed cycle published, newest first,
through [`Publisher::withdraw`][hollow_native::producer::Publisher::withdraw],
unless the failure was in announcing (the announcement may have reached
consumers): `FilesystemPublisher` and `InMemoryPublisher` delete the blobs,
and the trait's default leaves them. [Run in production](production.md#the-publisher)
shows a publisher that withdraws, and how a retriever chooses among several
deltas from one version.

!!! differs "Differs from Java"
    Java's producer leaves a failed cycle's blobs in the store; this
    producer withdraws them through `Publisher::withdraw`, unless announcing
    failed.

## The incremental producer

[`build_incremental`][hollow_native::producer::ProducerBuilder::build_incremental]
makes an [`IncrementalProducer`][hollow_native::producer::IncrementalProducer],
fed with changes keyed by primary key rather than complete states
([Incremental production](../concepts/producers-and-consumers.md#incremental-production)).
It takes the same options and runs the same stages; consumers cannot tell the
difference. It is a separate type, so that an incremental service cannot run
a complete cycle by mistake. Its cycle closure records the changes in the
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

`Mutations` has `add_or_modify`, which adds a record or replaces the record
with the same primary key, `add_if_absent`, `delete` (by a value's key) and
`delete_key`, and `add_or_modify_with` and `add_if_absent_with` for records
built with the low-level write API ([Add records](add-records.md#mutations-for-the-incremental-producer)).
Every method takes `&self`, so changes can be recorded from several threads.
Every type changed this way must declare a primary key, and the data model
must be initialized before the first cycle.

!!! differs "Differs from Java"
    Records are added in the order their keys were first changed in the
    cycle, so the ordinals a cycle assigns do not depend on thread
    scheduling; Java's order is not deterministic. The data model must be
    registered before the cycle that changes its types: a mutation of a
    type the write state does not know is `write::Error::UnknownType`,
    where Java's object mapper registers types as it meets them.

## Compacting data

Records that are removed leave [holes](../concepts/records-and-ordinals.md#holes).
A *compaction cycle* publishes the same data with records moved from the
highest ordinals into the holes:

```rust
fn compact(producer: &mut Producer) -> Result<bool, producer::Error> {
    let config = CompactionConfig::new(0, 10);
    let version = producer.run_compaction_cycle(&config)?;
    Ok(version.is_some()) // None: no type needed compaction, and no cycle ran
}
```

A type is compacted when its holes cost more than
`min_candidate_hole_cost_in_bytes` of fixed-length data and make up more
than `min_candidate_hole_percentage` percent of its ordinals
([`CompactionConfig`][hollow_native::write::CompactionConfig], Java's
`HollowCompactor.CompactionConfig`). When no type qualifies, no cycle runs
and `run_compaction_cycle` returns `None`.

Compacting everything at once can produce a large delta, since every moved
record, and every record that references one, is removed and added again.
`approx_delta_bytes_per_cycle` caps that: each compaction cycle then moves
only as many records of the type with the costliest holes as fit the budget,
and compaction converges over several cycles. A compaction cycle is
published, checked, validated and announced like any other cycle.
