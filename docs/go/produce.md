# Produce

A [`producer.Producer`][producer.Producer] turns your source of truth into
published states. This page covers creating and configuring one, with each
option mapped to Java's builder, and running it: cycles, snapshots between
deltas, listeners, metrics, restoring at startup, rolling back, the
incremental producer and compaction. After it you can run a producer in a
service and know how it behaves when something fails.
{ .hn-lead }

What a cycle does, stage by stage, and why a producer restores at startup is
explained in [Producers and consumers](../concepts/producers-and-consumers.md).

## Creating a producer

A producer runs cycles. In each one it mints a version, has your callback
add the complete data set, and, when the data changed, publishes the blobs,
checks their integrity, runs the validators and announces the version. If any
stage fails, the producer returns to the last announced state and `RunCycle`
returns the error; the next cycle starts from that state. Cycles run one at a
time, and a producer is safe to call from several goroutines, which take
turns.

Options are passed to [`producer.New`][producer.New]:

```go
func newConfiguredProducer(publishDir, stagingDir string, log *slog.Logger, metrics *producerMetrics) (*producer.Producer, error) {
	publisher, err := producer.NewFilesystemPublisher(publishDir)
	if err != nil {
		return nil, err
	}
	announcer, err := producer.NewFilesystemAnnouncer(publishDir)
	if err != nil {
		return nil, err
	}
	return producer.New(publisher,
		producer.WithAnnouncer(announcer),
		producer.WithListener(cycleLogger{log}),
		producer.WithMetricsCollector(metrics),
		producer.WithBlobStagingDir(stagingDir),
		producer.WithNumStatesBetweenSnapshots(4),
		producer.WithTargetMaxTypeShardSize(16<<20),
	)
}
```

<div class="hn-mapping" markdown>

| Java builder method | Go option | Notes |
| --- | --- | --- |
| `withPublisher` | first argument of `producer.New` | Required. |
| `withAnnouncer` | `WithAnnouncer` | Without one, versions are published but never announced. |
| `withValidators`, `withListeners` | `WithValidator`, `WithListener`, `Producer.AddListener` | See [Validate](validate.md) and [Listeners](#listeners). |
| `withBlobStagingDir` | `WithBlobStagingDir` | Where blobs are written before publishing; the system's temporary directory by default. |
| `withBlobStager` | `WithBlobStager` | `NewInMemoryBlobStager` keeps blobs in memory instead of files. |
| `withNumStatesBetweenSnapshots` | `WithNumStatesBetweenSnapshots` | See [Snapshots between deltas](#snapshots-between-deltas). |
| `withTargetMaxTypeShardSize` | `WithTargetMaxTypeShardSize` | 16 MiB by default, as in Java. See [Capacity](production.md#capacity). |
| `withTypeResharding` | `WithTypeResharding` | Experimental, as in Java. Requires the integrity check. |
| `withVersionMinter` | `WithVersionMinter` | The default mints Java's format: the UTC time as `yyyyMMddHHmmss` followed by a three-digit counter. |
| `withMetricsCollector` | `WithMetricsCollector` | See [Metrics](#metrics). |
| `withSkipValidation` | `WithSkipValidation` | |
| `noIntegrityCheck` | `WithIntegrityCheck(false)` | The check is on by default. |
| `withBlobCompressor` | `WithBlobCompressor` | A [`blob.Compressor`][blob.Compressor] such as `blob.GzipCompression`; consumers use the same one (`consumer.WithBlobCompressor`). |
| `withSnapshotPublishExecutor` | none | Not ported: snapshots are published within the cycle. |
| `withBlobStorageCleaner` | none | Not ported; see [Cleaning the blob store](production.md#cleaning-the-blob-store). |
| `withPartitionedOrdinalMap` | none | Not ported. |
| `withSingleProducerEnforcer` | none | Not ported: run one producer per namespace, or elect one yourself. |
| `withOptionalPartConfig` | none | Not ported. |
| `withUpdatePlanVerifier` | none | Not ported. |

</div>

[Not ported](../compatibility/not-ported.md) gives the reason for each
feature of the last group.

## Running cycles

[`Producer.RunCycle`][producer.Producer.RunCycle] runs one cycle. Its
callback adds the complete data set to a
[`producer.WriteState`][producer.WriteState]; `state.Add` adds a struct and
everything it references, and [Add records](add-records.md) shows the other
ways to add records. `RunCycle` returns the version it published:

```go
func publishMovies(ctx context.Context, p *producer.Producer, movies []Movie) (int64, error) {
	return p.RunCycle(ctx, func(state *producer.WriteState) error {
		for _, movie := range movies {
			if _, err := state.Add(movie); err != nil {
				return err
			}
		}
		return nil
	})
}
```

Each cycle adds every record of the data set; a record that is not added
again is removed from the new state.

### Snapshots between deltas

By default the producer publishes a snapshot for every new state.
With `WithNumStatesBetweenSnapshots(4)`, it publishes a snapshot every fifth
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

A listener is any value that implements one or more of the listener
interfaces: [`producer.CycleListener`][producer.CycleListener],
`PopulateListener`, `PublishListener`, `IntegrityCheckListener`,
`ValidationStatusListener`, `AnnouncementListener`, `RestoreListener`,
`IncrementalPopulateListener` and `DataModelInitializationListener`. They are
Java's `HollowProducerListener` events, split by stage. This one logs each
cycle:

```go
// cycleLogger is a producer.CycleListener that logs every cycle.
type cycleLogger struct {
	log *slog.Logger
}

func (l cycleLogger) OnNewDeltaChain(version int64) {
	l.log.Info("hollow: starting a new delta chain", "version", version)
}

func (l cycleLogger) OnCycleStart(version int64) {}

func (l cycleLogger) OnCycleComplete(status producer.Status) {
	if status.Err != nil {
		l.log.Error("hollow: cycle failed", "version", status.Version, "err", status.Err)
		return
	}
	l.log.Info("hollow: cycle complete", "version", status.Version, "elapsed", status.Elapsed)
}
```

`OnNewDeltaChain` deserves an alert in most deployments: it means the cycle
starts without a previous state, so consumers that hold a state will need a
[double snapshot](../concepts/memory-and-sharding.md#double-snapshots).

## Metrics

A [`producer.MetricsCollector`][producer.MetricsCollector] receives the
producer's [`producer.Metrics`][producer.Metrics] after every cycle: cycles
completed, succeeded and failed, the number of records of the last state, the
time of the last success and the last announced version. Expose them however
your service exposes metrics:

```go
// producerMetrics keeps the producer's latest metrics for a metrics
// endpoint to read.
type producerMetrics struct {
	mu     sync.Mutex
	latest producer.Metrics
}

func (m *producerMetrics) Collect(latest producer.Metrics) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.latest = latest
}
```

`Producer.Metrics()` returns the same values on demand. Java's producer
metrics also report per-type heap footprints and blob counts; the Go metrics
do not.

## Restoring at startup

A producer that restarts should restore the last announced state before its
first cycle, so that the cycle publishes a delta instead of starting a new
delta chain. [`Producer.Restore`][producer.Producer.Restore] is Java's
`HollowProducer.restore(version, blobRetriever)`: it loads the version through
a consumer of the blob store and continues the chain from it, and fails if
the store does not reach that version.

```go
func restore(ctx context.Context, p *producer.Producer, retriever consumer.BlobRetriever, watcher consumer.AnnouncementWatcher) error {
	latest, err := watcher.Latest(ctx)
	if err != nil {
		return err
	}
	if latest == consumer.NoAnnouncementAvailable {
		return nil // nothing was published yet: the first cycle starts a delta chain
	}
	// Restore loads the announced state the way a consumer does: from the
	// nearest snapshot, following deltas if that version has no snapshot of
	// its own.
	return p.Restore(ctx, latest, retriever)
}
```

Because it loads the announced state the way a consumer does, the restore
works when the producer publishes [snapshots between deltas](#snapshots-between-deltas).
Initialize the data model first (`InitializeDataModelFromStructs` or
`InitializeDataModel`), so that the producer can carry restored types over to
a changed data model. A type whose schema gained fields keeps its ordinals:
in the first cycle, a record equal to a restored one in the fields both
schemas have takes the restored record's ordinal, as in Java, so the first
delta changes only what changed. The [Walkthrough](walkthrough.md#restoring-at-startup)
shows the complete start-up sequence. A state you already hold, such as a
consumer's `Engine()`, can be restored with `Producer.RestoreState` instead;
the consumer's state is not modified by the producer and stays usable. It
must hold the whole published state. `Engine.Filtered()` reports whether
a filter left out a type or field or a delta introduced one the loaded
schema could not retain. In either case restore returns an error wrapping
`write.ErrFilteredState`. Load an unfiltered snapshot with the current schema.

A restore can succeed after a list, set or map changes its schema under
the same name. The default integrity check then fails the first cycle
that publishes a new version. Use `producer.IsIntegrityCheckFailure(err)`
to identify integrity errors. See [Incompatible changes](../concepts/evolution.md#incompatible-changes)
for how to migrate.

!!! differs "Differs from Java"
    Java's `restore` falls back to the nearest version below the requested
    one when the store does not reach it; `Producer.Restore` fails instead.

Restoring from a version older than the announced one
[truncates the delta chain](../concepts/producers-and-consumers.md#restoring-at-startup):
the next cycle publishes a delta from that older version, which is how a
producer recovers after [pinning](production.md#pinning-consumers).

## Rolling back

A cycle fails when your callback returns an error, when publishing fails,
when the integrity check fails, when a validator fails, or when announcing
fails. In every case the producer discards the new state, keeps the last
announced one as its previous state, and the next successful cycle publishes
a delta from it. The version the failed cycle published blobs for is never
announced.

When the publisher implements [`producer.Withdrawer`][producer.Withdrawer]
(the filesystem and in-memory publishers do), the producer removes the blobs
the failed cycle had published, unless the failure was in announcing.
[Run in production](production.md#the-publisher) shows a publisher that
withdraws, and how a retriever chooses among several deltas from one version.

!!! differs "Differs from Java"
    Java's producer leaves a failed cycle's blobs in the store.

## The incremental producer

[`producer.NewIncremental`][producer.NewIncremental] creates a producer fed
with changes keyed by primary key rather than complete states
([Incremental production](../concepts/producers-and-consumers.md#incremental-production)).
It takes the same options and runs the same stages; consumers cannot tell the
difference. Its cycle callback names the changed records:

```go
func publishChanges(ctx context.Context, inc *producer.Incremental, changed []Movie, removedIDs []int64) (int64, error) {
	return inc.RunIncrementalCycle(ctx, func(state *producer.IncrementalWriteState) error {
		for _, movie := range changed {
			if err := state.AddOrModify(movie); err != nil {
				return err
			}
		}
		for _, id := range removedIDs {
			key := write.RecordKey{Type: "Movie", Key: []any{id}}
			if err := state.DeleteKey(key); err != nil {
				return err
			}
		}
		return nil
	})
}
```

Its [`producer.IncrementalWriteState`][producer.IncrementalWriteState] has
`AddOrModify`, which adds a record or replaces the record with the same
primary key, `AddIfAbsent`, `Delete` (by a record's key) and `DeleteKey`.
Every type changed this way must declare a primary key. Records can be
structs or [`write.FlatRecord`][write.FlatRecord] values (see
[Flat records](add-records.md#flat-records)). A record cannot be changed by
a key whose field path ends at a reference (a trailing `!`): its key would
be the ordinal of the referenced record, which only the previous state
knows. `AddOrModify`, `AddIfAbsent` and `Delete` refuse such a record with
an error, as Java does; `DeleteKey` takes the referenced ordinal as a
`write.Ref`.

!!! differs "Differs from Java"
    Records are added in the order their keys were first changed in the
    cycle, so the ordinals a cycle assigns do not depend on goroutine
    scheduling. Java's order is not deterministic.

## Compacting data

Records that are removed leave [holes](../concepts/records-and-ordinals.md#holes).
A *compaction cycle* publishes the same data with records moved from the
highest ordinals into the holes:

```go
func compact(ctx context.Context, p *producer.Producer) (bool, error) {
	version, err := p.RunCompactionCycle(ctx, write.CompactionConfig{
		MinCandidateHoleCostInBytes: 0,
		MinCandidateHolePercentage:  10,
	})
	if err != nil {
		return false, err
	}
	return version != producer.VersionNone, nil // VersionNone: nothing to compact
}
```

A type is compacted when its holes cost more than
`MinCandidateHoleCostInBytes` of fixed-length data and make up more than
`MinCandidateHolePercentage` percent of its ordinals. When no type qualifies,
no cycle runs and `RunCompactionCycle` returns `producer.VersionNone`.

Compacting everything at once can produce a large delta, since every moved
record, and every record that references one, is removed and added again.
`ApproxDeltaBytesPerCycle` caps that: each compaction cycle then moves only as
many records of the type with the costliest holes as fit the budget, and
compaction converges over several cycles. A compaction cycle takes its turn
with regular cycles like any other cycle.
