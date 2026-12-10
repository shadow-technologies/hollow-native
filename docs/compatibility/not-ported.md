# Not ported

Java Hollow is a large project with web UIs, adapters and tools around its
core. This page lists the Java features an implementation does not have,
with the reason, and what to use instead. After it you can tell whether a
Java deployment's features are all available, and plan around the ones that
are not.
{ .hn-lead }

## Go

### Producer and consumer

| Java feature | Why | Instead |
| --- | --- | --- |
| Single producer enforcer (`withSingleProducerEnforcer`) | Deployment plumbing a Go service supplies itself. | Run one producer per [namespace](../concepts/blob-store.md#namespaces), or elect one with your own coordination. |
| Asynchronous snapshot publishing (`withSnapshotPublishExecutor`) | Deployment plumbing. | Snapshots are published within the cycle. |
| Announcement metadata on the producer side | Deployment plumbing; the announcer is an interface. | A consumer can still receive metadata from a `consumer.VersionInfoWatcher` you write ([Consume](../go/consume.md#double-snapshots)). |
| Optional blob parts (`withOptionalPartConfig`) | Rarely used; not yet needed. | |
| Update plan blob verifier (`UpdatePlanBlobVerifier`, `withUpdatePlanVerifier`) | Not yet needed. | |
| Blob storage cleaner (`HollowFilesystemBlobStorageCleaner`, `withBlobStorageCleaner`) | Storage has its own retention tools. | [Cleaning the blob store](../go/production.md#cleaning-the-blob-store). |
| Partitioned ordinal map (`withPartitionedOrdinalMap`) | Not ported. It raises the records a type can hold from about 500 million (2^29) to about two billion. The Go producer writes the header tag `hollow.partitioned.ordinal.map` as `false`. | |
| Object longevity, stale reference detection, memory recycling modes, experimental read features, shared memory mode, memory pooling | Specific to the JVM's object model and garbage collector; Go's immutable states make them unnecessary. | [Consistent reads](../go/consume.md#consistent-reads). |
| Performance API, POJO caching | Not needed: generated record handles allocate nothing. | [Read data](../go/read-data.md#record-handles). |
| `__assigned_ordinal` memoization | Not ported. | Add a large shared value once with the [low-level write API](../go/add-records.md#memoizing-records). |
| `HollowStateDeltaPatcher` | Not ported. | Avoid broken chains ([Double snapshots](../concepts/memory-and-sharding.md#double-snapshots)). |

### Tools and adapters

| Java feature | Why | Instead |
| --- | --- | --- |
| Explorer, history and diff UIs (`hollow-explorer-ui`, `hollow-diff-ui`, `hollow-ui-tools`) | Out of scope for the core library. | [Tools](../go/tools.md): printing records, comparing states, `hollow-query`. |
| `HollowHistory` | Not ported. | Version holds' `DiffFrom`, and package `history` for one type ([Tools](../go/tools.md#changes-over-time)). |
| The upward half of `TransitiveSetTraverser` (`addReferencingOutsideClosure`) | Not ported. | The downward half is `traverse.References` ([Tools](../go/tools.md#following-references)). |
| `HollowCombiner`, `HollowSplitter` | Not ported. | |
| Heap footprint per type, usage tracking (`HollowSamplingDirector`) | Not ported. | Index footprints and Go's runtime memory statistics ([Memory use](../go/tools.md#memory-use)). |
| JSON, protobuf and Zeno adapters | Out of scope for the core library. | Decode into structs and add them ([JSON and other formats](../go/add-records.md#json-and-other-formats)). |
| `hollow-test` (`HollowReadStateEngineBuilder`, `TestHollowConsumer`, `HollowTestDataAPIGenerator`) | The producer, consumer and write engine are small enough to use directly. | [Test](../go/testing.md). |

## Rust

The Rust implementation is [planned](../rust/index.md).
