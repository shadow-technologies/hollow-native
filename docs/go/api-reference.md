# API reference

The API reference of the Go implementation is its package documentation.
This page explains how to read it, lists every package with its role, and
maps each Hollow term to the Go type that represents it. After it you can
find the documentation of any identifier these pages mention.
{ .hn-lead }

## Reading the package documentation

The package documentation of each released version is on pkg.go.dev, at
`https://pkg.go.dev/github.com/shadow-technologies/hollow-native/go`. It can
also be read with `go doc`, from the `go` directory of a clone (or from any
module that requires it):

```bash
go doc ./read Engine
go doc ./consumer Consumer.Refresh
go doc -all ./producer
```

API links on this site, such as [`read.Engine`][read.Engine], open the
package's directory in the repository; the link text names the identifier to
look up with `go doc`. Every package has a package comment that describes
its role.

## Packages

<div class="hn-mapping" markdown>

| Java | Go package | Role |
| --- | --- | --- |
| `HollowProducer` | [`producer`][producer] | Producer cycles, publishers, announcers, listeners, the validator interface. |
| `com.netflix.hollow.api.producer.validation` | [`producer/validation`][validation] | The validators Java's producer ships. |
| `HollowConsumer` | [`consumer`][consumer] | The consumer, blob retrievers, announcement watchers, refresh listeners, version holds. |
| `HollowAPI`, typed indexes | [`api`][api] | Runtime of generated APIs: bindings to a consumer, typed indexes. |
| `HollowAPIGenerator` | [`codegen`][codegen] | Generates a typed API; the `hollow-codegen` command runs it. |
| `HollowWriteStateEngine`, `HollowObjectMapper`, `FlatRecord` | [`write`][write] | Write states, the struct mapping, write records, flat records, compaction, blob writing. |
| `HollowReadStateEngine`, `HollowBlobReader`, `TypeFilter` | [`read`][read] | Read states, blob reading, the generic API, filters. |
| `HollowSchema`, `HollowSchemaParser` | [`schema`][schema] | Schemas, the schema language. |
| `HollowPrimaryKeyIndex`, `HollowHashIndex` | [`index`][index] | Indexes over any read state. |
| `HollowFieldMatchQuery` | [`query`][query] | Scans and one-off lookups. |
| `HollowChecksum` | [`checksum`][checksum] | State checksums. |
| `HollowDiff` | [`diff`][diff] | Compares every object type of two states. |
| `HollowHistory` (in part) | [`history`][history] | Compares one type of two states. |
| `HollowRecordStringifier`, `HollowRecordJsonStringifier` | [`stringifier`][stringifier] | Records as text and JSON. |
| `TransitiveSetTraverser` (in part) | [`traverse`][traverse] | Follows references from a record. |
| Blob compression (`withBlobCompressor`) | [`blob`][blob] | Blob metadata and compressors. |
| `hollow-test`: `HollowReadStateEngineBuilder`, `TestHollowConsumer` | [`hollowtest`][hollowtest] | Test helpers: read states, producers and consumers over in-memory blobs. |

</div>

The commands under `go/cmd` are described in
[Tools](tools.md#command-line-tools). The packages `perf`,
`parity` and those under `internal` serve the module's own tests and the
parity suite; they are not for applications.

## Hollow terms and their Go types

The [Glossary](../reference/glossary.md) defines each term; this table gives
the Go type or function behind it.

| Term | Go |
| --- | --- |
| Announcement watcher | [`consumer.AnnouncementWatcher`][consumer.AnnouncementWatcher] |
| Announcer | [`producer.Announcer`][producer.Announcer] |
| Blob | [`producer.Blob`][producer.Blob] (published), [`consumer.Blob`][consumer.Blob] (retrieved) |
| Blob retriever | [`consumer.BlobRetriever`][consumer.BlobRetriever] |
| Consumer | [`consumer.Consumer`][consumer.Consumer] |
| Cycle | [`Producer.RunCycle`][producer.Producer.RunCycle] |
| Data model | `[]`[`schema.Schema`][schema.Schema], from [`write.StructSchemas`][write.StructSchemas] or [`schema.ParseAll`][schema.ParseAll] |
| Double snapshot | [`consumer.DoubleSnapshotConfig`][consumer.DoubleSnapshotConfig] |
| Filter | [`read.NewTypeFilter`][read.NewTypeFilter] |
| Flat record | [`write.FlatRecord`][write.FlatRecord] |
| Generated API | the package `hollow-codegen` writes; [`api.Binding`][api.Binding] binds it to a consumer |
| Hash index | [`index.HashIndex`][index.HashIndex], [`api.HashIndex`][api.HashIndex] |
| Incremental producer | [`producer.Incremental`][producer.Incremental] |
| Metrics | [`producer.Metrics`][producer.Metrics], [`consumer.Metrics`][consumer.Metrics] |
| Ordinal | `int32` |
| Primary key index | [`index.PrimaryKey`][index.PrimaryKey], and `New<Type>PrimaryKeyIndex` in a generated API |
| Producer | [`producer.Producer`][producer.Producer] |
| Publisher | [`producer.Publisher`][producer.Publisher] |
| Read state engine | [`read.Engine`][read.Engine] |
| Refresh listener | [`consumer.RefreshListener`][consumer.RefreshListener] |
| Schema | [`schema.Schema`][schema.Schema] |
| Unique key index | [`index.UniqueKey`][index.UniqueKey], [`api.UniqueKeyIndex`][api.UniqueKeyIndex] |
| Validator | [`producer.Validator`][producer.Validator] |
| Version hold | [`consumer.VersionHold`][consumer.VersionHold] |
| Write state engine | [`write.Engine`][write.Engine] |
