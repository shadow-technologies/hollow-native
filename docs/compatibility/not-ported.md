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

The Rust crate is not yet released; this is what it does not have today.

### Producer and consumer

| Java feature | Why | Instead |
| --- | --- | --- |
| Single producer enforcer (`withSingleProducerEnforcer`, `enablePrimaryProducer`) | Deployment plumbing a service supplies itself. | Run one producer per [namespace](../concepts/blob-store.md#namespaces), or elect one with your own coordination. |
| Vetoable listeners (`VetoableListener`), `CycleSkipReason` | Validators decide whether a state is announced. | A [validator](../rust/validate.md). |
| Asynchronous snapshot publishing (`withSnapshotPublishExecutor`) | Deployment plumbing. | Snapshots are published within the cycle. |
| Optional blob parts (`withOptionalPartConfig`) | Rarely used; not yet needed. | |
| Update plan blob verifier (`withUpdatePlanVerifier`) | Not yet needed. | |
| Blob storage cleaner (`HollowFilesystemBlobStorageCleaner`, `withBlobStorageCleaner`) | Storage has its own retention tools. | [Cleaning the blob store](../rust/production.md#cleaning-the-blob-store). |
| Partitioned ordinal map (`withPartitionedOrdinalMap`, `withIgnoreSoftLimits`) | Not ported. It raises the records a type can hold from about 500 million (2^29) to about two billion. The Rust producer writes the header tag `hollow.partitioned.ordinal.map` as `false`. | |
| `withFocusHoleFillInFewestShards` | Experimental in Java, and not needed by immutable read states. | |
| A blob compression codec | The crate has no dependencies; the `Compressor` trait is ported. | Implement [`Compressor`](../rust/production.md#other-settings) over the codec you use. |
| An async API | Synchronous by design: cycles and refreshes block the calling thread. | Run them on blocking threads ([Synchronous by design](../rust/consume.md#synchronous-by-design)). |
| Object longevity, stale reference detection, memory recycling modes, experimental read features, shared memory mode, memory pooling | Specific to the JVM's object model and garbage collector; immutable states make them unnecessary. | [Consistent reads](../rust/consume.md#consistent-reads). |
| Performance API, POJO caching | Not needed: typed handles allocate nothing. | [Read data](../rust/read-data.md#record-handles). |
| `__assigned_ordinal` memoization | Not ported. | Add a large shared value once and refer to its ordinal ([Memoizing records](../rust/add-records.md#memoizing-records)). |
| `FlatRecord`, `FlatRecordWriter` as public types | Internal to mutations. | `Mutations::add_or_modify_with` ([Mutations](../rust/add-records.md#mutations-for-the-incremental-producer)). |
| `HollowStateDeltaPatcher` | Not ported. | Avoid broken chains ([Double snapshots](../concepts/memory-and-sharding.md#double-snapshots)). |

### Tools and adapters

| Java feature | Why | Instead |
| --- | --- | --- |
| Command-line tools (Go has `hollow-query`, `hollow-checksum`, `hollow-diff`, `hollow-history`) | Not ported yet; planned after the first release. | The library calls on [Tools](../rust/tools.md#command-line-tools), or Go's tools, which read any blob store. |
| Explorer, history and diff UIs (`hollow-explorer-ui`, `hollow-diff-ui`, `hollow-ui-tools`) | Out of scope for the core library. | [Tools](../rust/tools.md). |
| Java-specific record formatting options | The Rust inspection formats follow the Go tools. | `stringifier::object` and `stringifier::object_json` ([Printing records](../rust/tools.md#printing-records)). |
| `HollowDiff` field statistics and custom match paths | The Rust comparison reports changed fields and matches by schema key or content. | `diff::objects` ([Comparing two states](../rust/tools.md#comparing-two-states)). |
| `HollowHistory` compact historical storage | Rust retains a bounded number of immutable states. | `history::History` and `ReadState::changes_since` ([Changes over time](../rust/tools.md#changes-over-time)). |
| `TransitiveSetTraverser` | Not ported. | Follow references with the generic API ([Following references](../rust/tools.md#following-references)). |
| `HollowFieldMatchQuery` | Not ported. | A scan over the generic API ([Scanning](../rust/index-and-query.md#scanning)). |
| `HollowCombiner`, `HollowSplitter` | Not ported. | |
| Heap footprint per type, usage tracking (`HollowSamplingDirector`) | Not ported. | Index footprints and the process's memory ([Memory use](../rust/tools.md#memory-use)). |
| JSON, protobuf and Zeno adapters | Out of scope for the core library. | Decode into Rust types and add them ([JSON and other formats](../rust/add-records.md#json-and-other-formats)). |
| `hollow-test` (`HollowReadStateEngineBuilder`, `TestHollowConsumer`, `HollowTestDataAPIGenerator`) | The write and read states, the in-memory publisher and the consumer are small enough to use directly. | [Test](../rust/testing.md). |
| The generator's ergonomic options (`withHollowPrimitiveTypes`, `withErgonomicShortcuts`, getter prefixes) | The derive gives one typed API. | [Structs generated from schemas](../rust/read-data.md#structs-generated-from-schemas). |
