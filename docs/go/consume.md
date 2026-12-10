# Consume

A [`consumer.Consumer`][consumer.Consumer] keeps a state in memory in step
with the blob store. This page covers creating and configuring one, with each
option mapped to Java's builder; refreshing; refresh listeners and metrics;
double snapshot settings; reading one consistent version; holding versions;
and filtering out types. After it you can run consumers in a service and
observe them.
{ .hn-lead }

How a consumer chooses its blobs, and what double snapshots, version holds
and consistent reads mean, is explained in
[Producers and consumers](../concepts/producers-and-consumers.md#the-consumer).

## Creating a consumer

A consumer moves to a requested version along an *update plan*: from no
state, the nearest snapshot at or before the version and the deltas after it;
from a state, forward deltas when moving to a later version and reverse
deltas when moving to an earlier one; and a fresh snapshot when no delta path
exists or the path is too long. Options are passed to
[`consumer.New`][consumer.New]:

```go
func newConfiguredConsumer(publishDir string, watcher consumer.AnnouncementWatcher, log *slog.Logger) (*consumer.Consumer, error) {
	return consumer.New(consumer.FilesystemRetriever{Root: publishDir},
		consumer.WithAnnouncementWatcher(watcher),
		consumer.WithRefreshListener(refreshLogger{log: log}),
		consumer.WithDoubleSnapshotConfig(consumer.DoubleSnapshotConfig{
			AllowDoubleSnapshot:           true,
			MaxDeltasBeforeDoubleSnapshot: 32,
		}),
	)
}
```

<div class="hn-mapping" markdown>

| Java builder method | Go | Notes |
| --- | --- | --- |
| `withBlobRetriever` | first argument of `consumer.New` | Required. |
| `withLocalBlobStore` | `consumer.FilesystemRetriever{Root: dir, Fallback: remote}` | See [A local blob store](production.md#a-local-blob-store). |
| `withAnnouncementWatcher` | `WithAnnouncementWatcher` | Without one, `Refresh` moves to the latest version the blob store reaches. |
| `withRefreshListener` | `WithRefreshListener`, `Consumer.AddRefreshListener` | See [Refresh listeners](#refresh-listeners). |
| `withGeneratedAPIClass`, `getAPI()` | `movieapi.BindMovieAPI(c)`, `Current()` | The generated API binds to a consumer instead ([Read data](read-data.md)). |
| `withFilterConfig`, `withTypeFilter` | `WithTypeFilter` | See [Filtering](#filtering). |
| `withDoubleSnapshotConfig` | `WithDoubleSnapshotConfig` | See [Double snapshots](#double-snapshots). |
| `withMetricsCollector` | `WithMetricsCollector` | See [Metrics](#metrics). |
| (a retriever that decompresses) | `WithBlobCompressor` | Decompresses blobs a producer compressed with `producer.WithBlobCompressor`. |
| `HeldVersionsConfig` (object longevity in held mode) | `WithHeldVersionsConfig` | See [Version holds](#version-holds). |
| `withObjectLongevityConfig`, `withObjectLongevityDetector` | none | Not needed: see [Consistent reads](#consistent-reads). |
| `withRefreshExecutor` | none | `TriggerAsyncRefresh` refreshes on a goroutine of its own. |
| `withMemoryRecyclingMode`, `withExperimentalFeatures` | none | JVM memory management; not applicable. |

</div>

## Refreshing

`Refresh` (Java's `triggerRefresh`) moves to the announced version,
`RefreshTo` (`triggerRefreshTo`) to a given one, and `TriggerAsyncRefresh`
does a refresh on another goroutine. Refreshes are serialized. `Version`
returns the current version, and `InitialLoad` returns a channel that is
closed when the first refresh completes, which suits a readiness check.

A consumer created with an announcement watcher follows the producer by
itself: the watcher triggers a refresh when the announced version changes.
The filesystem watcher, [`consumer.NewFilesystemAnnouncementWatcher`][consumer.NewFilesystemAnnouncementWatcher],
checks the announcement at the interval its second argument gives (every
second, as in Java, when it is not positive).

## Refresh listeners

A [`consumer.RefreshListener`][consumer.RefreshListener] is told of each
refresh: when it starts, after a snapshot plan and after each delta of a
delta plan (with the [`read.Engine`][read.Engine] reached), after each blob,
and when the refresh succeeds or fails. Embed
[`consumer.BaseRefreshListener`][consumer.BaseRefreshListener] to implement
only the events you need. Listeners run on the refreshing goroutine, in the
order they were added.

```go
// refreshLogger is a consumer.RefreshListener that logs failed refreshes.
type refreshLogger struct {
	consumer.BaseRefreshListener
	log *slog.Logger
}

func (l refreshLogger) RefreshFailed(before, after, requested int64, err error) {
	l.log.Error("hollow: refresh failed",
		"from", before, "at", after, "requested", requested, "err", err)
}
```

A listener can also implement `VersionDetectedListener` (told the version a
refresh was asked for), `TransitionAwareRefreshListener` (told the plan before
it is applied) and `RefreshRegistrationListener` (told when it is added and
removed).

## Metrics

A consumer reports its [`consumer.Metrics`][consumer.Metrics] to a
[`consumer.MetricsCollector`][consumer.MetricsCollector] after every refresh
that succeeds or fails: refreshes succeeded and failed, the current version,
the number of records in the current state and the time of the last
successful refresh (Java's `HollowConsumerMetrics`). `Consumer.Metrics`
returns them at any time:

```go
// refreshMetrics is a consumer.MetricsCollector that keeps the latest
// metrics for a metrics endpoint to read.
type refreshMetrics struct {
	latest atomic.Pointer[consumer.Metrics]
}

func (m *refreshMetrics) Collect(metrics consumer.Metrics) {
	m.latest.Store(&metrics)
}
```

Pass it with `consumer.WithMetricsCollector`. A gauge of the consumer's
version against the announced version shows consumers that fall behind.

## Double snapshots

[`consumer.DoubleSnapshotConfig`][consumer.DoubleSnapshotConfig] controls
when a consumer that holds a state may load a snapshot instead of deltas
([Double snapshots](../concepts/memory-and-sharding.md#double-snapshots)):
when no delta path leads to the announced version, when the path is longer
than `MaxDeltasBeforeDoubleSnapshot` (32 by default), or after a failed
refresh.

With `AllowDoubleSnapshot: false`, a consumer that holds a state never loads
a snapshot; it stays on its delta chain, and a refresh it cannot complete with
deltas leaves it at the furthest version the deltas reach. Use a refresh
listener or the consumer's version to detect consumers left behind. With
`DoubleSnapshotOnSchemaChange`, a consumer loads a snapshot when the
announced version's schema hash differs from its own; this needs an
announcement watcher that reports metadata
([`consumer.VersionInfoWatcher`][consumer.VersionInfoWatcher]).
`ForceDoubleSnapshotNextUpdate` makes the next refresh load a snapshot, if
double snapshots are allowed.

!!! differs "Differs from Java"
    A consumer with no state yet loads its first snapshot even when double
    snapshots are disallowed; Java's consumer stays empty in that case.

## Consistent reads

Java's consumer has a refresh lock (`getRefreshLock()`) that a long task holds
to keep the data from changing under it. The Go consumer needs none: a state
it returns, through [`Consumer.Engine`][consumer.Consumer.Engine] or a
binding's `Current()`, is immutable and stays valid however the consumer moves
on. A task that reads one consistent version takes the state once and uses it
throughout:

```go
func handleRequest(w io.Writer, movies *api.Binding[*movieapi.MovieAPI]) {
	current := movies.Current() // one version for the whole request
	fmt.Fprintln(w, current.MovieTypeAPI().Count(), "movies:")
	for movie := range current.AllMovie() {
		title, _ := movie.Title()
		fmt.Fprintln(w, "-", title)
	}
}
```

```text title="Output"
4 movies:
- The Matrix
- Beasts of No Nation
- Goodfellas
- Inception
```

Holding a state keeps its memory alive. Types a delta did not change are
shared between versions, but every changed type exists twice for as long as a
reader holds the old version, so do not keep states longer than a task needs
them.

The same immutability replaces Java's *object longevity*. In Java, a
generated object holds a reference to the read state engine and an ordinal;
when the consumer applies a delta, the engine changes under it, and an object
kept from before can read data of the new state, or of nothing. Object
longevity keeps old data reachable for a grace period and detects stale use.
In Go, every API value, handle and `read.Engine` taken earlier keeps reading
the version it came from, for as long as it is reachable; the cost is the
memory it retains. Take the current state per request, and do not cache
handles across requests.

## Version holds

A *version hold* ([`consumer.VersionHold`][consumer.VersionHold], Java's
`HollowVersionHold`) keeps a version readable by number when a task needs it
longer than a request. `HoldVersion` holds the current version at once, or
refreshes to the version first. Holds also compute what changed between two
held versions:

```go
func diffHeldVersions(ctx context.Context, w io.Writer, c *consumer.Consumer, older, newer int64) error {
	before, err := c.HoldVersion(ctx, older)
	if err != nil {
		return err
	}
	defer before.Close()
	after, err := c.HoldVersion(ctx, newer)
	if err != nil {
		return err
	}
	defer after.Close()

	diff, err := after.DiffFrom(before)
	if err != nil {
		return err
	}
	for _, typeName := range diff.ChangedTypes() {
		fmt.Fprintf(w, "%s: %d removed, %d added\n",
			typeName, diff.Removed[typeName].Len(), diff.Added[typeName].Len())
	}
	return nil
}
```

Between the two versions of the [Walkthrough](walkthrough.md#producing-a-delta),
one movie was removed and two added:

```text title="Output"
Movie: 1 removed, 2 added
```

`Removed` holds ordinals of the older version and `Added` ordinals of the
newer one, as `read.OrdinalSet` values; read them through the corresponding
hold's `Engine`.

While a hold is open, refreshes other than `HoldVersion`'s stop once the
consumer is `HeldVersionsConfig.MaxDeltasPastOldestHold` deltas (120 by
default) past the oldest hold, so close holds when you are done.

!!! differs "Differs from Java"
    `HoldVersion` can hold only the current version, a version an open hold
    already holds, or one it refreshes to. Versions the consumer passed
    through are not kept unless they are held, because keeping them would
    cost a copy of every type each delta changed.

## Filtering

A consumer that does not need every type can skip loading some
([Filtering](../concepts/filtering.md)). [`read.NewTypeFilter`][read.NewTypeFilter]
builds a filter with the rules of Java's `TypeFilter`, and
`consumer.WithTypeFilter` applies it to every snapshot and delta the consumer
loads:

```go
func newMoviesOnlyConsumer(retriever consumer.BlobRetriever) (*consumer.Consumer, error) {
	filter := read.NewTypeFilter().
		ExcludeFieldRecursive("Movie", "actors").
		Build()
	return consumer.New(retriever, consumer.WithTypeFilter(filter))
}
```

`ExcludeFieldRecursive` excludes the types the field leads to, here
`SetOfActor` and `Actor`. The rules apply in the order they are added, and
for each type the last rule that matches decides; `Include`, `Exclude` and
their `Field` and `Recursive` variants combine as in Java. The filtered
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
    referenced types are gone. Read through the generated API, the reference
    is set but leads to an empty set:

    ```go
    func printActorCount(w io.Writer, movieAPI *movieapi.MovieAPI, id int64) {
    	for movie := range movieAPI.AllMovie() {
    		if movieID, _ := movie.ID(); movieID == id {
    			actors, ok := movie.Actors()
    			fmt.Fprintf(w, "movie %d: actors set %v, %d actors\n", id, ok, actors.Len())
    		}
    	}
    }
    ```

    ```text title="Output"
    movie 6: actors set true, 0 actors
    ```

    Code that runs on a filtered consumer must not read filtered data, since
    it cannot tell "filtered out" from "empty".

`read.ReadSnapshotWithFilter` applies a filter when reading a snapshot
without a consumer, and `read.IncludeTypes` and `read.IncludeFields` build
simple inclusion filters.
