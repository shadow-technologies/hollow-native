# States, snapshots and deltas

A Hollow data set changes over time as a sequence of *states*, and reaches
consumers as *blobs*: snapshots and deltas. This page defines states and
versions, the four kinds of blob, delta chains, and what happens when a chain
breaks. After it you can tell what a blob store holds and which blobs a
consumer needs to reach a version.
{ .hn-lead }

## States and versions

A *data state*, or *state*, is the complete data set at one point in time.
Each state is identified by a *version*, a number that increases from one
state to the next. The producer *mints* a version at the start of each cycle;
by default, in Java, Go and Rust, it is the UTC time of the cycle as
`yyyyMMddHHmmss` followed by a three-digit counter, such as
`20261209161515001`. In Go and Rust the timestamp can run ahead of
wall time if the counter fills or the clock moves backwards. This keeps
versions increasing within a process. Use a shared version source if
multiple processes mint versions for the same data set.

## Blobs

A producer publishes four kinds of *blob*, the files a consumer reads:

| Blob | Holds | Published |
| --- | --- | --- |
| **Snapshot** | The complete state. | For the first state of a chain, and then every cycle or every few cycles. |
| **Delta** | What changed from the previous state to this one: the ordinals of the removed records, and the added records. | For every state after the first of a chain. |
| **Reverse delta** | What changes from this state back to the previous one. | With every delta. |
| **Header** | The schemas and metadata of a state, without records. | For every state. |

A cycle whose data did not change publishes and announces nothing.

A consumer *loads* a snapshot to start, and then *applies* deltas to follow
the producer: an update costs in proportion to what changed, not to the size
of the data set. Reverse deltas move a consumer back to an earlier state, for
example when [pinning](blob-store.md#pinning).

In a blob store laid out as Java's filesystem publisher lays it out, the
three states of a short run look like this:

```text
announced.version
delta-20261209161515001-20261209161515002
delta-20261209161515002-20261209161516003
header-20261209161515001
header-20261209161515002
header-20261209161516003
reversedelta-20261209161515002-20261209161515001
reversedelta-20261209161516003-20261209161515002
snapshot-20261209161515001
snapshot-20261209161515002
snapshot-20261209161516003
```

`announced.version` holds the latest announced version (see
[Blob store and announcements](blob-store.md)).

## Delta chains

States connected by a single delta are *adjacent*, and a sequence of adjacent
states is a *delta chain*. A delta can only be applied to the state it was
computed from: each state carries a random tag, and a delta names the tag of
the state it starts from. A consumer refuses a delta whose origin is not its
current state, and validates every blob as it reads it, refusing corrupt and
truncated ones; after a refused blob it still holds the state it had.

A producer does not have to publish a snapshot every cycle. A consumer that
starts between two snapshots loads the latest snapshot before the version it
wants and follows the deltas from there. Publishing fewer snapshots saves
time and storage on the producer, at the cost of a few more deltas at
consumer start-up.

## Broken chains and double snapshots

A *broken delta chain* is a state that cannot be reached by deltas from the
state before it. It happens when a producer starts without
[restoring](producers-and-consumers.md#restoring-at-startup) the last
announced state, so that its first cycle can only publish a snapshot, or
when a delta is missing from the blob store.

A consumer that holds a state and cannot reach the next one through deltas
loads a snapshot of it instead: a *double snapshot*. It keeps serving its old
state while it loads the new one, so for that time it holds two copies of the
data set. [Memory, sharding and double snapshots](memory-and-sharding.md#double-snapshots)
explains the cost and how to avoid it.

## How a consumer chooses its blobs

To reach a version, a consumer builds an *update plan*:

* from no state, the nearest snapshot at or before the version, and the
  deltas after it;
* from a state, forward deltas to a later version and reverse deltas to an
  earlier one;
* a fresh snapshot when no delta path exists, or the path is longer than the
  consumer allows.

!!! go "In Go"
    [Use the state engines](../go/state-engines.md) writes and reads a
    snapshot, a delta and a reverse delta by hand, and shows a delta being
    refused; [Consume](../go/consume.md) configures the consumer's update
    plans.

!!! rust "In Rust"
    [Use the state engines](../rust/state-engines.md) writes and reads a
    snapshot, a delta and a reverse delta by hand, and shows a delta being
    refused; [Consume](../rust/consume.md) configures the consumer's update
    plans.
