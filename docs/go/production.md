# Run in production

This page connects a Go producer and its consumers to real storage and
prepares them for operation: adapters for the four infrastructure interfaces
over an object store, a local blob store, pinning, namespaces, the metrics and
events to alert on, how failures surface, the settings that bound memory and
delta size, and cleaning the blob store. After it you can deploy a producer
and consumers on S3, GCS, Azure Blob Storage, or anything that stores named
byte strings.
{ .hn-lead }

[Blob store and announcements](../concepts/blob-store.md) explains what each
role must do and why; this page is the Go code.

## The four interfaces

Hollow needs four things from your environment, each a small Go interface:

| Interface | Side | Job |
| --- | --- | --- |
| [`producer.Publisher`][producer.Publisher] | Producer | Write a blob to the blob store |
| [`producer.Announcer`][producer.Announcer] | Producer | Announce a version |
| [`consumer.BlobRetriever`][consumer.BlobRetriever] | Consumer | Find and read blobs in the blob store |
| [`consumer.AnnouncementWatcher`][consumer.AnnouncementWatcher] | Consumer | Report the announced version |

The sections below implement all four over an object store, which is the
usual home of Hollow blobs. The module ships filesystem implementations of
all four (`producer.NewFilesystemPublisher`,
`producer.NewFilesystemAnnouncer`, `consumer.FilesystemRetriever`,
`consumer.NewFilesystemAnnouncementWatcher`); there are no cloud
implementations, since they would bring dependencies the module does not
have.

!!! hint "Think local first"
    Make your implementations easy to point at any environment, production
    included, from a developer's machine (with the right credentials). Then
    you can load the exact data a production consumer had at a given version
    into a test or a debugging session with a few lines of Go, and inspect it
    with the [tools](tools.md).

## An object store

The examples need three operations from the store. Any object store client
can be wrapped to provide them:

```go
// ObjectStore is what the adapters below need from an object store such as
// S3, GCS or Azure Blob Storage. Put replaces an object that exists; Get
// returns an error wrapping ErrObjectNotFound for one that does not; Delete
// of an object that does not exist succeeds.
type ObjectStore interface {
	Put(ctx context.Context, key string, data io.Reader) error
	Get(ctx context.Context, key string) (io.ReadCloser, error)
	List(ctx context.Context, prefix string) ([]string, error)
	Delete(ctx context.Context, key string) error
}

var ErrObjectNotFound = errors.New("object not found")
```

The test that runs these examples uses an in-memory implementation; the
adapters do not depend on which store is behind the interface.

## Storing the blobs

Consumers look a snapshot up by version (or the newest one before it), and a
delta or reverse delta by the version it starts from
([Storing the blobs](../concepts/blob-store.md#storing-the-blobs)). The
adapters below name blobs as the filesystem layout does: `snapshot-<version>`,
`delta-<from>-<to>`, `reversedelta-<from>-<to>` and `header-<version>`.
[`producer.BlobName`][producer.BlobName] returns that name for a blob.

### The publisher

A publisher writes each blob it is given. `Blob.Open` returns the blob's
contents; `Type`, `FromVersion` and `ToVersion` say what it is.

```go
// BlobPublisher is a producer.Publisher that stores each blob under
// <namespace>/<name>, with the names of Hollow's filesystem layout.
type BlobPublisher struct {
	Store     ObjectStore
	Namespace string
}

func (p BlobPublisher) Publish(ctx context.Context, blob producer.Blob) error {
	r, err := blob.Open()
	if err != nil {
		return err
	}
	defer r.Close()
	return p.Store.Put(ctx, p.Namespace+"/"+producer.BlobName(blob), r)
}

// Withdraw makes BlobPublisher a producer.Withdrawer: the producer calls it
// for each blob of a cycle that failed after publishing.
func (p BlobPublisher) Withdraw(ctx context.Context, blob producer.Blob) error {
	return p.Store.Delete(ctx, p.Namespace+"/"+producer.BlobName(blob))
}
```

`Withdraw` is optional ([`producer.Withdrawer`][producer.Withdrawer]). A
cycle publishes its blobs before it checks their integrity and validates the
new state; when either fails, or publishing fails part way, the producer
withdraws the blobs that cycle published, newest first, so that no consumer
finds a delta to a version that was never announced. Blobs are not withdrawn
when announcing fails, because the announcement may have reached consumers.
`producer.FilesystemPublisher` and `producer.InMemoryPublisher` implement it.
Java's producer has no counterpart and leaves a failed cycle's blobs in the
store.

!!! warning "Several deltas can start at the same version"
    A failed cycle's blobs stay in the store when the publisher cannot
    withdraw them, when withdrawing fails, and in a store a Java producer
    wrote; a producer restored from a pinned version also publishes a second
    delta from that version. With names that include both versions, nothing
    is overwritten, and the retriever must choose (next section, and
    [Several deltas from one version](../concepts/blob-store.md#several-deltas-from-one-version)).

### The retriever

A retriever has three lookups and a method that opens what a lookup found.
Each lookup returns a [`consumer.Blob`][consumer.Blob], a description of the
transition (kind, from and to versions), and `false` when the store has no
such blob. `consumer.SnapshotOf(version)` and `consumer.DeltaOf(from, to)`
build the description, and its `String` method returns the blob's name in the
filesystem layout.

```go
// BlobRetriever is a consumer.BlobRetriever that reads what BlobPublisher
// stores.
type BlobRetriever struct {
	Store     ObjectStore
	Namespace string
}

func (r BlobRetriever) SnapshotBlob(ctx context.Context, desiredVersion int64) (consumer.Blob, bool, error) {
	prefix := r.Namespace + "/snapshot-"
	keys, err := r.Store.List(ctx, prefix)
	if err != nil {
		return consumer.Blob{}, false, err
	}
	// The snapshot of desiredVersion or, if there is none, the newest one
	// before it.
	best, found := int64(0), false
	for _, key := range keys {
		v, err := strconv.ParseInt(strings.TrimPrefix(key, prefix), 10, 64)
		if err == nil && v <= desiredVersion && (!found || v > best) {
			best, found = v, true
		}
	}
	if !found {
		return consumer.Blob{}, false, nil
	}
	return consumer.SnapshotOf(best), true, nil
}

func (r BlobRetriever) DeltaBlob(ctx context.Context, currentVersion, desiredVersion int64) (consumer.Blob, bool, error) {
	return r.transitionFrom(ctx, "delta", currentVersion, desiredVersion)
}

func (r BlobRetriever) ReverseDeltaBlob(ctx context.Context, currentVersion, desiredVersion int64) (consumer.Blob, bool, error) {
	return r.transitionFrom(ctx, "reversedelta", currentVersion, desiredVersion)
}

// transitionFrom finds the blob <kind>-<from>-<to> for the given from. When
// there are several (a cycle that failed validation, or a restored
// producer, leaves more than one), consumer.ChooseDelta picks the one that
// leads to the desired version.
func (r BlobRetriever) transitionFrom(ctx context.Context, kind string, from, desired int64) (consumer.Blob, bool, error) {
	prefix := fmt.Sprintf("%s/%s-%d-", r.Namespace, kind, from)
	keys, err := r.Store.List(ctx, prefix)
	if err != nil {
		return consumer.Blob{}, false, err
	}
	var candidates []consumer.Blob
	for _, key := range keys {
		if to, err := strconv.ParseInt(strings.TrimPrefix(key, prefix), 10, 64); err == nil {
			candidates = append(candidates, consumer.DeltaOf(from, to))
		}
	}
	b, ok := consumer.ChooseDelta(candidates, desired)
	return b, ok, nil
}

func (r BlobRetriever) OpenBlob(ctx context.Context, b consumer.Blob) (io.ReadCloser, error) {
	return r.Store.Get(ctx, r.Namespace+"/"+b.String())
}
```

`DeltaOf(from, to)` describes a reverse delta when `to` is less than `from`,
so one helper serves both delta lookups. The delta lookups receive the
version the refresh is heading for as well as the current one. When several
deltas start at the current version, the helper hands them to
[`consumer.ChooseDelta`][consumer.ChooseDelta], which picks the delta with
the highest to-version at or below the requested version (for reverse
deltas, the lowest at or above it). A refresh therefore reaches the
requested version whenever the store leads there, and never lands on a
rejected version on the way. A retriever must be safe for concurrent use.

[`consumer.FilesystemRetriever`][consumer.FilesystemRetriever] chooses the
same way.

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

[`consumer.FilesystemRetriever`][consumer.FilesystemRetriever] with a
`Fallback` keeps a local copy of every blob a consumer downloads, as Java's
`withLocalBlobStore` does. It reads a blob from its directory when it is
there, and otherwise from the fallback, saving it as it reads. A process that
restarts on the same machine then loads its snapshot from local disk. Its
`MaxBlobAge` field deletes local blobs older than a given age.

## Announcing the state

Once a cycle's blobs are published and the state has passed validation, the
producer announces the version: it records the version where every consumer
watches, and consumers notice the change by a notification or by polling
([Announcing a version](../concepts/blob-store.md#announcing-a-version)).

### The announcer

```go
// Announcer is a producer.Announcer that writes the version to
// <namespace>/announced.version.
type Announcer struct {
	Store     ObjectStore
	Namespace string
}

func (a Announcer) Announce(ctx context.Context, version int64) error {
	text := strconv.FormatInt(version, 10)
	return a.Store.Put(ctx, a.Namespace+"/announced.version", strings.NewReader(text))
}
```

An object store is a simple place for announcements, though not the most
economical one for frequent polling by many consumers; a key-value store or
a notification service suits announcements better. Only the announcer and
the watcher need to change for that.

### The announcement watcher

An [`consumer.AnnouncementWatcher`][consumer.AnnouncementWatcher] has one
method, `Latest`, which returns the announced version, or
`consumer.NoAnnouncementAvailable` when nothing has been announced. A watcher
that also implements
[`consumer.AnnouncementSubscriber`][consumer.AnnouncementSubscriber] is told
about every consumer created with it (`consumer.New` calls
`SubscribeToUpdates`), and should refresh them when the announced version
changes, with `TriggerAsyncRefresh`. This watcher polls:

```go
// AnnouncementWatcher is a consumer.AnnouncementWatcher that polls
// <namespace>/announced.version, and refreshes the consumers subscribed to
// it when the version changes. A version in <namespace>/pinned.version
// overrides the announced one.
type AnnouncementWatcher struct {
	store     ObjectStore
	namespace string
	stop      context.CancelFunc
	mu        sync.Mutex
	consumers []*consumer.Consumer
}

func NewAnnouncementWatcher(store ObjectStore, namespace string, interval time.Duration) *AnnouncementWatcher {
	ctx, stop := context.WithCancel(context.Background())
	w := &AnnouncementWatcher{store: store, namespace: namespace, stop: stop}
	go w.poll(ctx, interval)
	return w
}

func (w *AnnouncementWatcher) Latest(ctx context.Context) (int64, error) {
	if v, ok, err := w.read(ctx, "pinned.version"); ok || err != nil {
		return v, err
	}
	v, ok, err := w.read(ctx, "announced.version")
	if !ok && err == nil {
		return consumer.NoAnnouncementAvailable, nil
	}
	return v, err
}

func (w *AnnouncementWatcher) read(ctx context.Context, name string) (int64, bool, error) {
	r, err := w.store.Get(ctx, w.namespace+"/"+name)
	if errors.Is(err, ErrObjectNotFound) {
		return 0, false, nil
	}
	if err != nil {
		return 0, false, err
	}
	defer r.Close()
	text, err := io.ReadAll(r)
	if err != nil {
		return 0, false, err
	}
	v, err := strconv.ParseInt(strings.TrimSpace(string(text)), 10, 64)
	return v, err == nil, err
}

// SubscribeToUpdates is called by consumer.New for a consumer created with
// this watcher.
func (w *AnnouncementWatcher) SubscribeToUpdates(c *consumer.Consumer) {
	w.mu.Lock()
	defer w.mu.Unlock()
	w.consumers = append(w.consumers, c)
}

func (w *AnnouncementWatcher) poll(ctx context.Context, interval time.Duration) {
	ticker := time.NewTicker(interval)
	defer ticker.Stop()
	last := consumer.NoAnnouncementAvailable
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
		}
		v, err := w.Latest(ctx)
		if err != nil || v == last {
			continue // a failed poll is retried at the next tick
		}
		last = v
		w.mu.Lock()
		for _, c := range w.consumers {
			c.TriggerAsyncRefresh(ctx)
		}
		w.mu.Unlock()
	}
}

func (w *AnnouncementWatcher) Close() { w.stop() }
```

A refresh triggered this way moves the consumer to whatever `Latest` returns
at that moment, so the watcher only has to notice that something changed.

### Putting it together

A service creates its producer, or its consumers, with these adapters in
place of the filesystem ones:

```go
// newObjectStoreProducer and newObjectStoreConsumer are how a service
// creates its producer and consumers over the store.
func newObjectStoreProducer(store ObjectStore, namespace string) (*producer.Producer, error) {
	return producer.New(BlobPublisher{store, namespace},
		producer.WithAnnouncer(Announcer{store, namespace}))
}

func newObjectStoreConsumer(store ObjectStore, namespace, cacheDir string, watcher *AnnouncementWatcher) (*consumer.Consumer, error) {
	retriever := consumer.FilesystemRetriever{
		Root:     cacheDir,                        // blobs already downloaded
		Fallback: BlobRetriever{store, namespace}, // everything else
	}
	return consumer.New(retriever, consumer.WithAnnouncementWatcher(watcher))
}
```

The producer restores at startup through the same retriever and watcher, with
the `restore` function of [Produce](produce.md#restoring-at-startup).

## Pinning consumers

[Pinning](../concepts/blob-store.md#pinning) makes consumers go to a version
you choose instead of the announced one. The watcher above supports it: when `<namespace>/pinned.version` exists, `Latest` returns that version,
and consumers move to it, along reverse deltas when it is older than their
current version. Deleting the object unpins them, and they return to the
announced version. The test that runs these examples pins consumers to an
earlier version and back.

!!! danger "Unpinning"
    After pinning because of bad data, do not simply unpin once the cause is
    fixed: the consumers would follow the deltas to the bad states again.
    Restart the producer, restore it from the pinned version
    ([`Producer.Restore`][producer.Producer.Restore] with that version), and
    let it run a cycle. It publishes a new delta from the pinned version,
    which the retriever above prefers to the old one because it leads to a
    later version, so the chain now skips the bad states. Unpin after that.

## Blob namespaces

Above, the [namespace](../concepts/blob-store.md#namespaces) is a key prefix
(`movies/prod`), passed to each adapter. Several data sets or environments
share one store by using different namespaces, and an old and a new producer
can run side by side when the data model changes in a way old consumers
cannot read ([Evolving a data model](../concepts/evolution.md#rolling-out-an-incompatible-change)).

## Metrics and alerts

The producer and the consumer report what an operator needs; wire them into
your monitoring once, when the service starts:

| Watch | From | Why |
| --- | --- | --- |
| Failed cycles | `producer.Metrics` ([Metrics](produce.md#metrics)), `CycleListener.OnCycleComplete` | Consumers stay on the last announced version until a cycle succeeds. |
| A new delta chain | `CycleListener.OnNewDeltaChain` ([Listeners](produce.md#listeners)) | Consumers that hold a state will load a double snapshot. |
| Validation failures | `producer.ValidationStatusError`, `ValidationStatusListener` ([Validate](validate.md#when-a-cycle-fails-validation)) | The source of truth produced data a validator rejected. |
| Failed refreshes | `consumer.Metrics`, `RefreshListener.RefreshFailed` ([Consume](consume.md#refresh-listeners)) | A consumer cannot reach the announced version. |
| Consumer version against the announced version | `Consumer.Version`, the watcher's `Latest` | Consumers left behind, for example with double snapshots disallowed. |
| Process memory | `runtime.ReadMemStats`, `net/http/pprof` ([Memory use](tools.md#memory-use)) | Double snapshots and held states raise it. |

## When things fail

* **A cycle fails**: `RunCycle` returns the error, the producer returns to the
  last announced state, and the next cycle publishes a delta from it
  ([Rolling back](produce.md#rolling-back)). Retry by running the next cycle;
  nothing needs cleaning up.
* **The producer process dies**: start a new one and
  [restore](produce.md#restoring-at-startup) before its first cycle.
* **A refresh fails**: the consumer keeps serving a complete state, the one it
  had or the last one it reached, and the next announcement or `Refresh`
  tries again. With double snapshots allowed, a refresh after a failed one
  loads a snapshot ([Double snapshots](consume.md#double-snapshots)).
* **Bad data was announced**: [pin](#pinning-consumers) consumers to the last
  good version, fix the source, then restore the producer from the pinned
  version before unpinning.

## Capacity

A consumer needs memory for its state, plus a second copy of each type (or
shard) a delta changes while it applies the delta, plus a second copy of
everything during a double snapshot
([Memory, sharding and double snapshots](../concepts/memory-and-sharding.md)).
The settings that bound it:

### Shard size

The producer chooses each type's shard count from a target shard size, 16 MiB
by default ([`producer.WithTargetMaxTypeShardSize`][producer.WithTargetMaxTypeShardSize]):
the smallest power of two that keeps every shard under the target, chosen when
the type is first written ([Type sharding](../concepts/memory-and-sharding.md#type-sharding)).
A count can also be fixed per type: in the data model, with a
`HollowNumShards` method or the `shards=N` tag option (Java's
`@HollowShardLargeType`, see [Model your data](model-data.md#enums-dates-keys-and-shards)),
or at run time by registering the type with
[`write.Engine.AddTypeWithShards`][write.Engine.AddTypeWithShards] before the
data model is initialized:

```go
func pinMovieShards(p *producer.Producer, shards int32) error {
	schemas, err := write.StructSchemas(Movie{})
	if err != nil {
		return err
	}
	for _, s := range schemas {
		if s.Name == "Movie" {
			if err := p.WriteEngine().AddTypeWithShards(s, shards); err != nil {
				return err
			}
		}
	}
	return p.InitializeDataModelFromStructs(Movie{})
}
```

```text title="Output"
Movie shards: 4
```

Within a delta chain a type keeps its shard count, and a restored producer
takes the counts of the state it restores; `producer.WithTypeResharding`
(experimental, as in Java) lets each cycle double or halve a type's count to
keep its shards near the target.

### Other settings

* **Double snapshots.** Restore the producer at startup, keep deltas in the
  store as long as consumers may need them, and decide whether consumers may
  load a double snapshot at all (`consumer.DoubleSnapshotConfig`,
  [Double snapshots](consume.md#double-snapshots)).
* **Held states.** Take the current state per request and close version holds
  when done ([Consistent reads](consume.md#consistent-reads)).
* **Holes.** Run a [compaction cycle](produce.md#compacting-data) when a type
  lost many records, with `ApproxDeltaBytesPerCycle` to bound the delta.
* **Blob size.** `producer.WithBlobCompressor` compresses blobs in the store;
  consumers then need `consumer.WithBlobCompressor` with the same
  [`blob.Compressor`][blob.Compressor].

## Cleaning the blob store

A producer never deletes old blobs, and Java's
`HollowFilesystemBlobStorageCleaner` is not ported. Clean the blob store with
your storage's own tools (an S3 lifecycle rule that expires objects after some
days, for example), and keep enough history for the versions you might pin
consumers to. On the consumer side, `consumer.FilesystemRetriever`'s
`MaxBlobAge` removes old blobs from a local blob store.
