# Hollow for Go

The Go implementation of Hollow is a module with no dependencies outside the
Go standard library. It produces and consumes the same blobs as Java Hollow.
This page gives its status, its packages and their Java counterparts, and the
pages of this section. After it you know whether it covers what you need and
where to start.
{ .hn-lead }

New to Hollow? Read [What Hollow is](../concepts/index.md) first; the pages
of this section link to the concepts as they use them.

## Status

| | |
| --- | --- |
| Module | `github.com/shadow-technologies/hollow-native/go` |
| Requires | Go 1.23 or later; no other dependencies |
| Maturity | <span class="hn-status" data-status="alpha">alpha</span> Version 0: the API may change in a minor release, never in a patch release. |
| Compatibility with Java Hollow 7.17.0 | <span class="hn-status" data-status="parity">parity</span> The parity suite finds no difference; see [Status by area](../compatibility/status.md). |
| Performance against Java | At or below Java on every metric the suite measures; see [Measured performance](../compatibility/performance.md). |

The module covers the core of Java Hollow: the producer and the incremental
producer, the consumer, the read and write state engines, indexes, the
generated typed API, the validators Java ships, filters, checksums, and a set
of tools. Java's web UIs and format adapters are out of scope, and a few
features are not ported; [Not ported](../compatibility/not-ported.md) lists
them, and each page here says what to use instead where a Java feature has no
Go counterpart.

## Packages

Import paths are relative to the module, `github.com/shadow-technologies/hollow-native/go`.

<div class="hn-mapping" markdown>

| Java | Go package | Role |
| --- | --- | --- |
| `HollowProducer` | [`producer`][producer] | Runs cycles; publishes and announces states. |
| Producer validators | [`producer/validation`][validation] | The validators Java's producer ships. |
| `HollowConsumer` | [`consumer`][consumer] | Loads and follows published states. |
| `HollowAPIGenerator` | [`codegen`][codegen], `hollow-codegen` | Generates a typed API for a data model. |
| `HollowAPI`, typed indexes | [`api`][api] | Runtime of generated APIs: bindings to a consumer, typed indexes. |
| `HollowWriteStateEngine`, `HollowObjectMapper` | [`write`][write] | Builds states and writes blobs; maps structs to schemas. |
| `HollowReadStateEngine`, `HollowBlobReader` | [`read`][read] | Loads blobs and reads records generically; filters. |
| `HollowSchema`, `HollowSchemaParser` | [`schema`][schema] | Schemas and the schema language. |
| `HollowPrimaryKeyIndex`, `HollowHashIndex` | [`index`][index] | Indexes over any read state. |
| `HollowFieldMatchQuery` | [`query`][query] | Lookups without a kept index: scans and one-off keys. |
| `HollowChecksum` | [`checksum`][checksum] | State checksums equal to Java's. |
| `HollowDiff` | [`diff`][diff], [`history`][history] | Compare two states by primary key. |
| `HollowRecordStringifier` | [`stringifier`][stringifier] | Records as text or JSON. |
| `TransitiveSetTraverser` | [`traverse`][traverse] | Follow references from a record. |
| Blob metadata, compression | [`blob`][blob] | Blob descriptions and compressors. |

</div>

The command-line tools `hollow-codegen`, `hollow-query`, `hollow-checksum`,
`hollow-diff` and `hollow-history` are under `go/cmd`
([Tools](tools.md#command-line-tools)). [API reference](api-reference.md)
explains how to read the documentation of each package.

## The pages of this section

| Page | After it you can |
| --- | --- |
| [Install and first run](get-started.md) | Add the module and run a producer and a consumer in one program. |
| [Walkthrough](walkthrough.md) | Build the life of a data set step by step: model, publish, generate an API, consume, follow deltas, index, restore. |
| [Model your data](model-data.md) | Declare a data model as structs or schema text, and predict its schemas. |
| [Produce](produce.md) | Configure a producer, run cycles, restore, roll back and compact. |
| [Add records](add-records.md) | Get data into a cycle: structs, several goroutines, JSON, flat records, the low-level write API. |
| [Consume](consume.md) | Configure a consumer, follow refreshes, read consistently, hold versions, filter types. |
| [Read data](read-data.md) | Read records through the generated API or the generic one. |
| [Index and query](index-and-query.md) | Look records up by key, by hash index, inside sets and maps, or by scanning. |
| [Validate](validate.md) | Stop a bad state from being announced. |
| [Run in production](production.md) | Connect producers and consumers to your storage, pin consumers, alert and size. |
| [Test](testing.md) | Test code that reads Hollow data. |
| [Tools](tools.md) | Inspect, compare and check data, from Go and from the command line. |
| [Use the state engines](state-engines.md) | Work with snapshots and deltas below the producer and consumer. |
| [Migrate from Java](from-java.md) | Translate Java Hollow code to Go. |
| [API reference](api-reference.md) | Find the package and type behind each Hollow term. |

Every Go sample in this section is code that `go test` compiles and runs, and
every output shown is what it printed ([About these docs](../project/about-these-docs.md#code-samples-are-tested)).
