# Migrate from Java

This page is for engineers who know Java Hollow. It maps the Java classes and
methods you use to their Go counterparts, area by area. After it you can
translate Java Hollow code to Go, or read Go code with a Java background.
{ .hn-lead }

The two implementations read and write the same blobs: a Go consumer can
follow a Java producer, a Java consumer can follow a Go producer, and either
producer can continue a delta chain the other started.
[How compatibility is established](../compatibility/index.md) explains how
that is checked; [Deliberate differences](../compatibility/differences.md)
lists the behaviour that differs on purpose, and
[Not ported](../compatibility/not-ported.md) the Java features with no Go
counterpart. A migration can be gradual: move consumers or the producer one
at a time, since both sides read the same blob store.

Some general rules of the translation:

* Builders become functional options: `HollowProducer.withPublisher(p).withAnnouncer(a).build()`
  is `producer.New(p, producer.WithAnnouncer(a))`.
* Methods that block take a `context.Context` and return an `error` instead
  of throwing.
* Lookups that can miss return `(value, ok)` instead of null or `-1`.
* Iteration uses `iter.Seq` (`for x := range ...`), and getters drop the
  `get` prefix.
* Reads never lock. A state, once handed out, is immutable, which replaces
  Java's refresh lock and object longevity.

## Producing

<div class="hn-mapping" markdown>

| Java | Go |
| --- | --- |
| `HollowProducer.withPublisher(p)...build()` | [`producer.New(p, opts...)`][producer.New] |
| `...buildIncremental()`, `HollowProducer.Incremental` | [`producer.NewIncremental`][producer.NewIncremental], `*producer.Incremental` |
| `runCycle(state -> ...)` | `Producer.RunCycle(ctx, func(*producer.WriteState) error)` |
| `WriteState.add(obj)` | `WriteState.Add(v)` |
| `WriteState.getStateEngine()`, `getPriorState()` | `WriteState.Engine()`, `PriorState()` |
| `initializeDataModel(Class...)` | `InitializeDataModelFromStructs(prototypes...)` |
| `initializeDataModel(HollowSchema...)` | `InitializeDataModel(schemas...)` |
| `restore(version, blobRetriever)` | [`Producer.Restore(ctx, version, retriever)`][producer.Producer.Restore] (fails unless the store reaches that version; Java restores the nearest version below it), or `Producer.RestoreState(version, engine)` for a state already loaded ([how](produce.md#restoring-at-startup)) |
| `runCompactionCycle(CompactionConfig)` | `Producer.RunCompactionCycle(ctx, write.CompactionConfig)` |
| `getWriteEngine()` | `Producer.WriteEngine()` |
| `Incremental.runIncrementalCycle` | `Incremental.RunIncrementalCycle` |
| `addOrModify`, `addIfAbsent`, `delete(obj)`, `delete(RecordPrimaryKey)` | `AddOrModify`, `AddIfAbsent`, `Delete`, `DeleteKey(write.RecordKey)` |
| `Publisher`, `HollowFilesystemPublisher` | [`producer.Publisher`][producer.Publisher], `producer.NewFilesystemPublisher` |
| (none: Java leaves a failed cycle's blobs in the store) | [`producer.Withdrawer`][producer.Withdrawer], an optional publisher method the producer calls to remove them |
| `Announcer`, `HollowFilesystemAnnouncer` | [`producer.Announcer`][producer.Announcer], `producer.NewFilesystemAnnouncer` |
| `HollowFilesystemBlobStager`, `HollowInMemoryBlobStager` | `producer.NewFilesystemBlobStager`, `producer.NewInMemoryBlobStager` |
| `VersionMinter`, `VersionMinterWithCounter` | `producer.VersionMinter`, `producer.VersionMinterWithCounter` |
| `HollowProducerListener` and its stage interfaces | `producer.CycleListener`, `PublishListener`, `IntegrityCheckListener`, `ValidationStatusListener`, `AnnouncementListener`, `RestoreListener`, ... |
| `HollowMetricsCollector<HollowProducerMetrics>` | `producer.MetricsCollector`, `producer.Metrics` |
| Builder methods | See the [option table](produce.md#creating-a-producer) |

</div>

### Object mapper and write records

<div class="hn-mapping" markdown>

| Java | Go |
| --- | --- |
| `HollowObjectMapper.add(obj)` | [`write.AddStruct(engine, v)`][write.AddStruct], or `WriteState.Add` |
| `HollowObjectMapper.initializeTypeState(Class)` | `InitializeDataModelFromStructs`; [`write.StructSchemas`][write.StructSchemas] returns the schemas |
| `HollowWriteStateEngine` | [`write.Engine`][write.Engine] (`write.New`) |
| `HollowObjectWriteRecord` | [`write.ObjectRecord`][write.ObjectRecord] |
| `HollowList/Set/MapWriteRecord` | `Engine.AddList`, `AddSet`, `AddMap` with `[]write.Ref` / `[]write.MapEntry` |
| `HollowBlobWriter.writeSnapshot`, `writeDelta`, `writeReverseDelta` | `Engine.WriteSnapshot`, `WriteDelta`, `WriteReverseDelta` |
| `prepareForNextCycle`, `addAllObjectsFromPreviousCycle` | `PrepareForNextCycle`, `AddAllObjectsFromPreviousCycle` |
| `FlatRecord`, `FlatRecordWriter` | [`write.FlatRecord`][write.FlatRecord], [`write.FlatRecordWriter`][write.FlatRecordWriter] |
| `HollowCompactor` | `write.Compactor` |
| `HollowSchemaParser.parseCollectionOfSchemas` | [`schema.ParseAll`][schema.ParseAll] |
| `HollowWriteStateCreator.createWithSchemas` | `write.New()` and `Engine.AddType` per schema |

</div>

### Annotations

<div class="hn-mapping" markdown>

| Java annotation | Go struct tag or method |
| --- | --- |
| `@HollowPrimaryKey(fields={"id"})` | `hollow:"id,key"` on each key field, or a method `HollowPrimaryKey() []string` (field paths) |
| `@HollowTypeName` on a class | a method `HollowTypeName() string` |
| `@HollowTypeName` on a field | `hollow:"name,type=TypeName"` |
| `@HollowCollectionTypeName(elementTypeName=...)` | `hollow:"name,elemtype=TypeName"` |
| `@HollowMapTypeName(keyTypeName=..., valueTypeName=...)` | `hollow:"name,keytype=KeyType,valuetype=ValueType"` |
| `@HollowInline` | `hollow:"name,inline"`; `reference` is the opposite, for a scalar ([details](model-data.md#inlined-and-referenced-fields)) |
| `transient`, `@HollowTransient` | `hollow:"-"`, or an unexported field |
| `Set<T>` | a slice with the `set` option: `hollow:"name,set"` |
| `@HollowHashKey(fields=...)` | `hollow:"name,set,hash=a+b.c"` ([details](model-data.md#hash-keys)) |
| `@HollowShardLargeType(numShards=N)` | a method `HollowNumShards() int` on a struct, or `hollow:"name,shards=N"` on a slice or map field |
| an `enum` | a string type with a method `HollowEnum()` |
| `Date` | `time.Time` |

</div>

Each Go type maps by default as the corresponding Java type does, strings
included (a reference to `String` unless `inline`), so a Go struct and the
corresponding annotated Java class map to the same schemas; the parity suite
checks this (`produce/object-mapper`). The full table, and the few values the
two mappers store differently, are in
[Model your data](model-data.md#field-types).

### Validation

<div class="hn-mapping" markdown>

| Java | Go |
| --- | --- |
| `ValidatorListener` | [`producer.Validator`][producer.Validator] (`Name`, `Validate`) |
| `ValidationResult.from(v)...passed()` | `producer.NewValidationResult(name)...Passed()` |
| `ValidationStatusException` | `*producer.ValidationStatusError` |
| `DuplicateDataDetectionValidator`, `RecordCountVarianceValidator`, `RecordCountPercentChangeValidator`, `MinimumRecordCountValidator`, `NullPrimaryKeyFieldValidator`, `ObjectModificationValidator` | The same names in package [`validation`][validation] |

</div>

## Consuming

<div class="hn-mapping" markdown>

| Java | Go |
| --- | --- |
| `HollowConsumer.withBlobRetriever(r)...build()` | [`consumer.New(r, opts...)`][consumer.New] |
| `triggerRefresh()`, `triggerRefreshTo(v)` | `Refresh(ctx)`, `RefreshTo(ctx, v)` |
| `triggerAsyncRefresh()`, `triggerAsyncRefreshWithDelay(ms)` | `TriggerAsyncRefresh(ctx)`, `TriggerAsyncRefreshWithDelay(ctx, d)` |
| `getCurrentVersionId()` | `Version()` |
| `getStateEngine()` | `Engine()`, a [`read.Engine`][read.Engine] |
| `withGeneratedAPIClass(MovieAPI.class)`, `getAPI()` | `movieapi.BindMovieAPI(c)`, then `Current()` |
| `getInitialLoad()` | `InitialLoad()`, a channel |
| `addRefreshListener`, `removeRefreshListener` | `AddRefreshListener`, `RemoveRefreshListener` |
| `RefreshListener`, `AbstractRefreshListener` | [`consumer.RefreshListener`][consumer.RefreshListener], `consumer.BaseRefreshListener` |
| `TransitionAwareRefreshListener` | `consumer.TransitionAwareRefreshListener` |
| `BlobRetriever`, `HollowConsumer.Blob` | [`consumer.BlobRetriever`][consumer.BlobRetriever] (three lookups and `OpenBlob`; the delta lookups also receive the requested version and choose with [`consumer.ChooseDelta`][consumer.ChooseDelta]), [`consumer.Blob`][consumer.Blob] |
| `HollowFilesystemBlobRetriever`, `withLocalBlobStore(dir)` | [`consumer.FilesystemRetriever`][consumer.FilesystemRetriever], with `Fallback` for a local store |
| `AnnouncementWatcher`, `subscribeToUpdates` | [`consumer.AnnouncementWatcher`][consumer.AnnouncementWatcher] (`Latest`), [`consumer.AnnouncementSubscriber`][consumer.AnnouncementSubscriber] |
| `HollowFilesystemAnnouncementWatcher` | `consumer.NewFilesystemAnnouncementWatcher` |
| `DoubleSnapshotConfig`, `forceDoubleSnapshotNextUpdate` | [`consumer.DoubleSnapshotConfig`][consumer.DoubleSnapshotConfig], `ForceDoubleSnapshotNextUpdate` |
| Java 7.17.0 only · `holdVersion(v)`, `HollowVersionHold`, `HeldVersionsConfig` | `HoldVersion(ctx, v)`, [`consumer.VersionHold`][consumer.VersionHold], `WithHeldVersionsConfig` |
| `withFilterConfig`, `HollowFilterConfig`, `TypeFilter` | `WithTypeFilter`, [`read.NewTypeFilter`][read.NewTypeFilter] |
| `getRefreshLock()` | Not needed: take `Engine()` or `Current()` once ([why](consume.md#consistent-reads)) |
| `HollowUpdatePlan` | `consumer.UpdatePlan` |
| `HollowReadStateEngine` | [`read.Engine`][read.Engine] |
| `HollowBlobReader.readSnapshot`, `applyDelta` | [`read.ReadSnapshot`][read.ReadSnapshot], `Engine.ApplyDelta` |
| `getTypeState(name).getPopulatedOrdinals()` | `Engine.Type(name)`, then `PopulatedOrdinals()` |

</div>

## The generated API

<div class="hn-mapping" markdown>

| Java | Go |
| --- | --- |
| `HollowAPIGenerator` | [`codegen.Generate`][codegen.Generate], the `hollow-codegen` command |
| `MovieAPI` (a `HollowAPI`), `new MovieAPI(engine)` | `*movieapi.MovieAPI`, `movieapi.NewMovieAPI(engine)` |
| `getMovie(ordinal)`, `getAllMovie()` | `Movie(ordinal)`, `AllMovie()` |
| `getMovieTypeAPI()` | `MovieTypeAPI()` |
| `movie.getTitle()`, boxed getters returning null | `movie.Title()` returning `(value, ok)` |
| `movie.getTitle().getValue()` (a referenced `String`) | `movie.TitleAsString()` |
| `isTitleEqual(s)` | `IsTitleEqual(s)` |
| `HollowList`: `size()`, `get(i)`, iterator | `Len()`, `Get(i)`, `All()`, `Values()` |
| `HollowSet`: iterator, `contains`, `findElement` | `All()`, `Contains`, `Find` |
| `HollowMap`: `entrySet`, `get`, `findKey`, `findValue`, `findEntry` | `All()`, `Get`, `FindKey`, `FindValue`, `FindEntry` |
| `Movie.uniqueIndex(consumer)`, `MoviePrimaryKeyIndex` | `movieapi.NewMoviePrimaryKeyIndex(binding)` |
| `UniqueKeyIndex.from(...)`, `HashIndex.from(...)` | `movieapi.NewMovieUniqueKeyIndex(binding, paths...)`, `NewMovieHashIndex(binding, paths...)` |
| `setGetterPrefix`, `setUseBooleanFieldErgonomics` | `--getter-prefix`, `--boolean-is-prefix` (`codegen.Config.GetterPrefix`, `BooleanIsPrefix`) |

</div>

## Indexes and the generic API

<div class="hn-mapping" markdown>

| Java | Go |
| --- | --- |
| `HollowPrimaryKeyIndex(engine, type, fields...)` | [`index.NewUniqueKey`][index.NewUniqueKey], or [`index.NewPrimaryKey`][index.NewPrimaryKey] for the schema's key |
| `getMatchingOrdinal(keys...)` | `Find(keys...)` returning `(ordinal, ok)` |
| `getDuplicateKeys()` | `DuplicateKeys(max)`, `ContainsDuplicates()` |
| `HollowHashIndex(engine, type, select, match...)` | [`index.NewHashIndex`][index.NewHashIndex] |
| `HollowHashIndexResult`, `HollowOrdinalIterator` | `index.HashMatches` (`All()`, `Len()`, `At(i)`) |
| `listenForDeltaUpdates()`, `detachFromDeltaUpdates()` | `ListenForDeltaUpdates(consumer)`, `DetachFromDeltaUpdates()` |
| `GenericHollowObject`, `GenericHollowList`, ... | The type states of package [`read`][read]: `ObjectState.ReadString(ordinal, "title")`, `SetState.Values`, ... |
| `HollowFieldMatchQuery` | Package [`query`][query] |

</div>

## Tools

<div class="hn-mapping" markdown>

| Java | Go |
| --- | --- |
| `HollowChecksum` | [`checksum.ForEngine`][checksum.ForEngine], `hollow-checksum` |
| `HollowRecordStringifier`, `HollowRecordJsonStringifier` | [`stringifier.Object`][stringifier.Object], [`stringifier.ObjectJSON`][stringifier.ObjectJSON] |
| `TransitiveSetTraverser.addTransitiveMatches` | [`traverse.References`][traverse.References] (one record at a time) |
| `HollowDiff` | [`diff.Objects`][diff.Objects], matching records by primary key ([details](tools.md#comparing-two-states)) |
| `HollowHistory` | Not ported; version holds' `DiffFrom` covers part of it |

</div>

[Tools](tools.md) has the full list, including what is not ported.
