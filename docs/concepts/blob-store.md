# Blob store and announcements

Hollow runs no server. It needs two things from your environment: a *blob
store* where the producer puts blobs and consumers fetch them, and an
*announcement* mechanism that tells consumers which version to be on. This
page explains what each must do, how blobs are named and looked up, how to
pin consumers to a version, and how namespaces share one store between data
sets. After it you can choose storage for a deployment and know what an
adapter for it has to implement.
{ .hn-lead }

## Four roles

| Role | Side | Job |
| --- | --- | --- |
| Publisher | Producer | Write a blob to the blob store. |
| Announcer | Producer | Record the version consumers should move to. |
| Blob retriever | Consumer | Find blobs in the blob store and read them. |
| Announcement watcher | Consumer | Report the announced version, and trigger a refresh when it changes. |

Each implementation defines the four as small interfaces and ships
implementations over a local or shared filesystem, in the layout Java's
filesystem publisher writes. An object store such as S3, GCS or Azure Blob
Storage, or anything else that stores named byte strings, needs an adapter of
a few dozen lines per role.

!!! tip "Think local first"
    Make your adapters easy to point at any environment, production
    included, from a developer's machine (with the right credentials). Then
    you can load the exact data a production consumer had at a given version
    into a test or a debugging session, and inspect it with the tools.

## Storing the blobs

A producer publishes a snapshot, a delta, a reverse delta and a header blob
([States, snapshots and deltas](states-and-deltas.md#blobs)), and consumers
look them up in three ways:

* A **snapshot** is looked up by version. When the store has no snapshot of
  the requested version, the newest snapshot *before* it is used, and the
  consumer follows deltas from there.
* A **delta** is looked up by the version it starts from.
* A **reverse delta** is also looked up by the version it starts from (the
  later version of the two).

A snapshot, a delta and a reverse delta can involve the same version number,
so the store must keep them apart. The simplest way is to name blobs as the
filesystem layout does: `snapshot-<version>`, `delta-<from>-<to>`,
`reversedelta-<from>-<to>`, and `header-<version>`.

!!! tip "Finding snapshots"
    Finding the newest snapshot at or before a version by listing every
    snapshot is simple but slow on a store that lists slowly, or with many
    consumers starting at once. Keep an index of the snapshot versions (an
    object the producer updates) instead.

Any store works as long as it serves the number of consumers you have. When
announcements reach consumers quickly, all of them fetch the new blobs at
about the same time.

### Several deltas from one version

A blob store can hold more than one delta starting at the same version:

* A cycle that fails after publishing, for example in validation, leaves its
  blobs behind when the publisher cannot remove them (and always, with Java's
  producer). The producer returns to the last announced version, and its next
  cycle publishes another delta from that same version.
* A producer restored from an older, pinned version does the same.

Java's documentation asks publishers to overwrite blobs for this reason,
which works when a store keys deltas by their starting version alone. With
names that include both versions, nothing is overwritten, and the retriever
must choose: given the version a refresh is heading for, it takes the delta
with the highest to-version at or below it (for reverse deltas, the lowest at
or above it). A refresh then reaches the requested version whenever the store
leads there, and never lands on a rejected version on the way.

!!! differs "Differs from Java"
    The Go and Rust filesystem retrievers choose as described above, and a delta from
    version N must be named for exactly N. Java's filesystem retriever takes
    whichever matching file the directory lists first, with a prefix match
    that lets `delta-1` match `delta-10-11`; a Java consumer can therefore
    follow a failed cycle's delta. With double snapshots allowed it then
    falls back to a snapshot, and with double snapshots disallowed it stays
    on the rejected state.

### A local blob store

A consumer can keep a local copy of every blob it downloads, reading a blob
from local disk when it is there and from the remote store otherwise. A
process that restarts on the same machine then loads its snapshot from local
disk.

### Compression

A producer can compress the blobs it publishes. Its consumers must then be
configured with the same compression to read them.

### Cleaning the blob store

A producer publishes new blobs every cycle and never deletes old ones. Clean
the blob store with the storage's own tools (an object-store lifecycle rule
that expires objects after some days, for example), and keep enough history
for the versions you might pin consumers to. Java's filesystem blob storage
cleaner is not ported.

## Announcing a version

Once a cycle's blobs are published and the state has passed validation, the
producer announces the version. Announcing means recording the version in
one place that every consumer watches, and getting consumers to notice the
change quickly, by pushing a notification to them or by having them poll.

An object store is a simple place for announcements, though not the most
economical one for frequent polling by many consumers; a key-value store or a
notification service suits announcements better. Only the announcer and the
watcher need to change for that.

A watcher that polls only has to notice that the version changed: the refresh
it triggers moves the consumer to whatever the announced version is at that
moment.

## Pinning

Mistakes happen, and a bad state can be published and announced. *Pinning*
makes consumers go to a version you choose instead of the announced one,
which undoes the damage while you find the cause. A watcher that supports it
reads a pinned version (for example a `pinned.version` object next to
`announced.version`) and reports it in place of the announced one; consumers
then move to it, along reverse deltas when it is older than their current
version. Removing the pin returns them to the announced version.

Build a pinning mechanism before you need it. Being able to roll every
consumer back within seconds turns a data incident into a non-event.

!!! danger "Unpinning"
    After pinning because of bad data, do not simply unpin once the cause is
    fixed: the consumers would follow the deltas to the bad states again.
    Restart the producer, [restore](producers-and-consumers.md#restoring-at-startup)
    it from the pinned version, and let it run a cycle. It publishes a new
    delta from the pinned version, which a retriever that chooses as above
    prefers to the old one because it leads further, so the chain now skips
    the bad states. Unpin after that.

## Namespaces

Different data sets, or the same data set in different environments, can
share one blob store and announcement mechanism if each gets its own
*namespace*, typically a key prefix such as `movies/prod`. Namespaces also
let an old and a new producer run side by side when the data model changes in
a way old consumers cannot read (see [Evolving a data model](evolution.md)).

!!! go "In Go"
    [Run in production](../go/production.md) implements all four roles over
    a generic object store, with pinning and namespaces, and adds a local
    blob store; [Install and first run](../go/get-started.md) uses the
    filesystem implementations.

!!! rust "In Rust"
    [Run in production](../rust/production.md) implements all four roles
    over a generic object store, with pinning and namespaces, and adds a
    local blob store; [Install and first run](../rust/get-started.md) uses
    the filesystem implementations.
