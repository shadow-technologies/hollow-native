# Producers and consumers

A *producer* turns a source of truth into a sequence of published states; a
*consumer* keeps an in-memory copy in step with them. This page describes the
stages of a producer cycle and what happens when one fails, full and
incremental production, restoring a producer at startup, and how a consumer
refreshes, reports progress and keeps reads consistent. After it you know
what each side guarantees and where its failure modes are.
{ .hn-lead }

## The producer cycle

A producer runs one *cycle* per new state. In each cycle it:

1. **mints** a version for the new state;
2. **populates** the state: your code adds every record of the data set,
   taken from the source of truth;
3. compares the new state with the previous one and, if the data changed,
   **publishes** the blobs (a delta and reverse delta from the previous
   state, and a snapshot if one is due) to the blob store;
4. checks the **integrity** of what it published: it reads the new snapshot,
   applies the delta to the previous state and the reverse delta to the new
   one, and compares their checksums;
5. runs the **validators**, which can reject the state
   ([Validation](validation.md));
6. **announces** the version, which makes consumers move to it.

Cycles run one at a time. A record that is not added again in a cycle is
removed from the new state; there is no need to work out what was added,
removed or changed, because the producer compares complete states.

Run one producer per data set at a time. Java has an optional single-producer
enforcer to elect one; it is not ported (see [Not ported](../compatibility/not-ported.md)),
so a deployment elects its producer itself, or runs one per
[namespace](blob-store.md#namespaces).

### When a cycle fails

A cycle fails when populating fails, when publishing fails, when the
integrity check fails, when a validator fails, or when announcing fails. In
every case the producer discards the new state and keeps the last announced
one as its previous state; the next successful cycle publishes a delta from
it. The version of the failed cycle is never announced.

!!! differs "Differs from Java"
    When the blob store can remove blobs, the Go and Rust producers remove the blobs a
    failed cycle published, unless the failure was in announcing (the
    announcement may have reached consumers). Java's producer leaves them in
    place. Either way, a blob store can hold several deltas from the same
    version, and retrievers must choose among them; see
    [Blob store and announcements](blob-store.md#several-deltas-from-one-version).

### Incremental production

When the source of truth reports what changed instead of the whole data set,
an *incremental producer* saves the work of adding every record each cycle.
Its cycles name the records that were added, modified or removed, by
[primary key](data-model.md#primary-keys); every type changed this way must
declare one. The producer carries the previous state over, removes the
records a cycle names together with whatever only they referenced, and adds
the new ones. Consumers cannot tell an incremental producer from a full one:
the same changes publish the same state.

### Restoring at startup

A new producer process knows nothing of the state its predecessor published,
so its first cycle can only publish a snapshot, which
[breaks the delta chain](states-and-deltas.md#broken-chains-and-double-snapshots).
To avoid that, a new producer *restores* the last announced state before its
first cycle: it loads that state from the blob store the way a consumer
does, and the first cycle then publishes a delta from it.

Restore after declaring the data model, so that the producer knows the types
it will write and can carry each restored type over to them, even when the
data model changed between deployments.

!!! note "Truncating a delta chain"
    Restoring from a version older than the announced one, typically one
    consumers are [pinned](blob-store.md#pinning) to, makes the next cycle
    publish a delta from that older version. Consumers that follow the new
    delta skip the states published after it. A consumer that did stay on
    one of those states can still be pinned back to the restored version
    along the reverse deltas, and then follow the new chain.

### Listening to a producer

A producer reports each stage of each cycle to *listeners*: the start of a
new delta chain, the start and end of a cycle, publishing, the integrity
check, validation, announcement and restore. A listener for the start of a
new delta chain deserves an alert in most deployments: it means consumers
that hold a state will need a double snapshot. A producer also reports
*metrics* after each cycle (cycles succeeded and failed, records in the last
state, the last announced version).

## The consumer

A consumer keeps a state in memory in step with the blob store. It
*refreshes* to a version along an [update plan](states-and-deltas.md#how-a-consumer-chooses-its-blobs):
usually to the announced version, which an *announcement watcher* reports,
or to a version you request.

* A consumer created with an announcement watcher follows the producer by
  itself: when the announced version changes, the watcher triggers a refresh.
* Refreshes are serialized. A blob is read and validated in full before it
  changes anything, so a failed refresh leaves the consumer on a complete
  state: the one it had, or the last one it reached on the way.
* *Refresh listeners* are told when a refresh starts, after a snapshot or
  each delta is applied, and when it succeeds or fails. A consumer also
  reports metrics: refreshes succeeded and failed, its current version and
  its record count. A gauge of the consumer's version against the announced
  version shows consumers that fall behind.

### Double snapshots

A consumer that holds a state loads a snapshot instead of deltas when no
delta path leads to the requested version, when the path is longer than a
configured maximum, after a failed refresh, or, if configured, when the
schema changed. It can also be configured never to do so: it then stays on
its delta chain, and a refresh it cannot complete with deltas leaves it at
the furthest version the deltas reach.

!!! differs "Differs from Java"
    A Go or Rust consumer with no state yet loads its first snapshot even when double
    snapshots are disallowed; Java's consumer stays empty in that case.

### Consistent reads

A reader that takes several values from the data set, say to answer one
request, must see them all from one version, even if the consumer moves on
in the middle. The implementations guarantee this differently:

* Java's consumer has a refresh lock, which a long task holds to keep the
  data from changing under it.
* The Go and Rust consumers need none. A state they hand out (in Rust, a
  bundle of the state and the indexes and views built for it) is immutable
  and stays valid however the consumer moves on, so a task takes the current
  state once and uses it throughout. Types a delta did not change are shared between
  versions, but every changed type exists twice for as long as a reader holds
  the old version, so a reader should not keep a state longer than its task
  needs it.

### Version holds

A *version hold* keeps a version readable by number, for a task that needs
it longer than a request, and lets you compute what changed between two held
versions. While a hold is open, a consumer limits how far it moves past the
oldest hold.

!!! differs "Differs from Java"
    A Go version hold can hold only the current version, a version an open
    hold already holds, or one it refreshes to. Versions the consumer passed
    through are not kept unless they are held, because keeping them would
    cost a copy of every type each delta changed. In Rust a hold is a bundle
    the task keeps: it never limits how far the consumer moves, and costs
    the memory of the version it keeps.

!!! go "In Go"
    [Produce](../go/produce.md) configures a producer, its listeners,
    metrics, restore, rollback and compaction, and the incremental producer;
    [Consume](../go/consume.md) configures a consumer, refresh listeners,
    double snapshots, consistent reads and version holds.

!!! rust "In Rust"
    [Produce](../rust/produce.md) configures a producer, its listeners,
    metrics, restore, rollback and compaction, and the incremental producer;
    [Consume](../rust/consume.md) configures a consumer, attaches indexes and
    typed views to each version, and covers refresh listeners, double
    snapshots, consistent reads and held versions.
