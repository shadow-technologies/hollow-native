# Migrate from Java

This page is for engineers who know Java Hollow. It maps the Java classes and
methods you use to their Rust counterparts, area by area. After it you can
translate Java Hollow code to Rust, or read Rust code with a Java background.
{ .hn-lead }

The implementations read and write the same blobs: a Rust consumer can
follow a Java producer, a Java consumer can follow a Rust producer, and either
producer can continue a delta chain the other started.
[How compatibility is established](../compatibility/index.md) explains how
that is checked; [Deliberate differences](../compatibility/differences.md)
lists the behaviour that differs on purpose, and
[Not ported](../compatibility/not-ported.md#rust) the Java features with no
Rust counterpart. A migration can be gradual: move consumers or the producer
one at a time, since both sides read the same blob store.

Some general rules of the translation:

* Builders stay builders: `HollowProducer.withPublisher(p).withAnnouncer(a).build()`
  is `Producer::builder(p).announcer(a).build()?`. Options are methods named
  without `with`.
* Exceptions become `Result`s whose errors are enums (`producer::Error`,
  `consumer::Error`, ...) implementing `std::error::Error`; a corrupt blob or
  a bad key is an error or a miss, never a panic. An error's message
  describes its own layer, and `source()` is Java's `getCause()`: walk it
  to log the whole chain ([how](production.md#when-things-fail)).
* Null is `Option`: every read returns one, and lookups that can miss
  return `None` instead of null or `-1`. Ordinals are never `-1`.
* Getters drop the `get` prefix and use snake case (`release_year()`).
* Interfaces become traits with empty default methods for every event, so
  the `Abstract...Listener` classes are not needed.
* States are immutable values shared through `Arc`: a delta builds a new
  state, and a consumer publishes each version as a `Bundle` of the state
  and the values attached to it (indexes, typed views). This replaces the
  refresh lock, object longevity, and indexes that listen for delta updates.
* The derive macro replaces both the annotations read by reflection and the
  generated API: one `#[derive(Hollow)]` gives the schemas, the object
  mapper and typed handles.
* Everything is synchronous (`std::io`); there is no thread the crate starts
  on its own, except a `Follower` you spawn.

## Producing

<div class="hn-mapping" markdown>

| Java | Rust |
| --- | --- |
| `HollowProducer.withPublisher(p)...build()` | [`Producer::builder(p)...build()`][hollow_native::producer::Producer::builder]; every option is on [Produce](produce.md#creating-a-producer) |
| `...buildIncremental()`, `HollowProducer.Incremental` | `build_incremental()`, [`IncrementalProducer`][hollow_native::producer::IncrementalProducer] |
| `runCycle(state -> ...)`, `Populator` | `run_cycle` with a closure that receives a [`Cycle`][hollow_native::producer::Cycle] |
| `WriteState.add(obj)`, `getObjectMapper()` | `cycle.writer().add(&value)` |
| `WriteState.getStateEngine()`, `getPriorState()`, `getVersion()` | `cycle.state()`, `cycle.prior_state()`, `cycle.version()` |
| `initializeDataModel(Class...)` | `initialize_data_model_for::<T>()`, once per root type |
| `initializeDataModel(HollowSchema...)` | `initialize_data_model(&schemas)` |
| `restore(version, blobRetriever)` | [`Producer::restore(version, &retriever)`][hollow_native::producer::Producer::restore] (fails unless the store reaches that version; Java restores the nearest version below it), or `restore_from_state(version, &state)` for a state already loaded ([how](produce.md#restoring-at-startup)) |
| `runCompactionCycle(CompactionConfig)` | `run_compaction_cycle(&CompactionConfig)` |
| `getWriteEngine()`, `getMetrics()` | `write_state()`, `metrics()` |
| `addListener`, `removeListener` | `add_listener`, `add_validator`, `remove_listener` |
| `Incremental.runIncrementalCycle` | `IncrementalProducer::run_cycle` with a closure over an `IncrementalCycle` |
| `addOrModify`, `addIfAbsent`, `delete(obj)`, `delete(RecordPrimaryKey)` | `cycle.changes()`: [`Mutations`][hollow_native::write::Mutations]' `add_or_modify`, `add_if_absent`, `delete`, `delete_key(type, key)` |
| `Publisher`, `HollowFilesystemPublisher` | [`Publisher`][hollow_native::producer::Publisher], `FilesystemPublisher` |
| (none: Java leaves a failed cycle's blobs in the store) | `Publisher::withdraw`, which the producer calls to remove them |
| `Announcer`, `HollowFilesystemAnnouncer` | [`Announcer`][hollow_native::producer::Announcer], `FilesystemAnnouncer` |
| `BlobStager`, `HollowFilesystemBlobStager`, `HollowInMemoryBlobStager` | `BlobStager`, `FilesystemBlobStager`, `InMemoryBlobStager` |
| `HollowProducer.Blob`, `PublishArtifact`, `HeaderBlob` | [`StagedBlob`][hollow_native::producer::StagedBlob], identified by a [`Blob`][hollow_native::blob::Blob] |
| `BlobCompressor` | [`blob::Compressor`][hollow_native::blob::Compressor] |
| `VersionMinter`, `VersionMinterWithCounter` | `VersionMinter` (any `Fn() -> i64` closure), `VersionMinterWithCounter` |
| `HollowProducerListener` and its stage interfaces, `AbstractHollowProducerListener` | [`Listener`][hollow_native::producer::Listener], one trait with every event |
| `Status`, `ProducerStatus`, `RestoreStatus` | `Status`, `BlobStatus`, `RestoreStatus` |
| `HollowProducer.ReadState` | [`ProducedState`][hollow_native::producer::ProducedState] |
| `HollowMetricsCollector<HollowProducerMetrics>` | `producer::MetricsCollector`, `producer::Metrics` |
| `ChecksumValidationException` | `producer::Error::IntegrityCheck` |
| `VetoableListener`, `SingleProducerEnforcer` | Not ported: validators veto; run one producer per namespace |

</div>

### Object mapper and write records

<div class="hn-mapping" markdown>

| Java | Rust |
| --- | --- |
| `HollowObjectMapper.add(obj)` | [`Writer::add(&value)`][hollow_native::write::Writer::add], from `WriteState::writer` or `Cycle::writer` |
| `HollowObjectMapper.initializeTypeState(Class)` | `WriteState::register::<T>()`; [`Model::schemas`][hollow_native::model::Model::schemas] returns the schemas |
| `HollowObjectMapper.readHollowRecord` | `handle.read_owned()` |
| `HollowWriteStateEngine` | [`WriteState`][hollow_native::write::WriteState] (`WriteState::new`) |
| `HollowObjectWriteRecord` | [`RecordBuilder`][hollow_native::write::RecordBuilder] from `writer.object(&type)`, set by field position |
| `HollowList/Set/MapWriteRecord` | `writer.add_list`, `add_set`, `add_map` with element ordinals |
| `HollowBlobWriter.writeSnapshot`, `writeDelta`, `writeReverseDelta`, `writeHeader` | `WriteState::write_snapshot`, `write_delta`, `write_reverse_delta`, `write_header` |
| `prepareForNextCycle`, `resetToLastPrepareForNextCycle`, `addAllObjectsFromPreviousCycle` | the methods of the same names, in snake case |
| `restoreFrom(readEngine)`, `HollowWriteStateCreator.recreateAndPopulateUsingReadEngine` | `restore_from(&state)`, `WriteState::restored_from(&state)` |
| `FlatRecord`, `FlatRecordWriter` | internal; `Mutations::add_or_modify_with` builds one through a writer |
| `HollowIncrementalCyclePopulator`, `RecordPrimaryKey` | `WriteState::apply_mutations`, keys as [`read::Key`][hollow_native::read::Key] |
| `HollowCompactor`, `CompactionConfig` | `WriteState::compact`, [`CompactionConfig`][hollow_native::write::CompactionConfig] |
| `HollowSchemaParser.parseCollectionOfSchemas` | [`schema::parse_all`][hollow_native::schema::parse_all] |
| `HollowWriteStateCreator.createWithSchemas` | `WriteState::new()` and `add_type` per schema |

</div>

### Annotations

<div class="hn-mapping" markdown>

| Java annotation | Rust attribute |
| --- | --- |
| `@HollowPrimaryKey(fields={"id"})` | `#[hollow(key)]` on each key field (a typed key), or `#[hollow(primary_key = "a, b.c")]` on the struct (field paths) |
| `@HollowTypeName` on a class | `#[hollow(name = "Name")]` on the struct or enum |
| `@HollowTypeName` on a field | `#[hollow(type_name = "Name")]` |
| `@HollowCollectionTypeName(elementTypeName=...)` | `#[hollow(element_type_name = "Name")]` |
| `@HollowMapTypeName(keyTypeName=..., valueTypeName=...)` | `#[hollow(key_type_name = "K", value_type_name = "V")]` |
| `@HollowInline` | `#[hollow(inline)]` ([details](model-data.md#inlined-and-referenced-fields)) |
| `transient`, `@HollowTransient` | `#[hollow(skip)]` |
| `Set<T>`, `Map<K, V>` | `HashSet`, `BTreeSet`, `SetOf`; `HashMap`, `BTreeMap`, `MapOf` |
| `@HollowHashKey(fields=...)` | `#[hollow(hash_key = "a, b.c")]` ([details](model-data.md#hash-keys)) |
| `@HollowShardLargeType(numShards=N)` | `#[hollow(shards = N)]` on a struct or a collection field |
| `Integer`, `Long`, ... (boxed, nullable) | `Option<i32>`, `Option<i64>`, ... |
| an `enum` | a fieldless enum with `#[derive(Hollow)]` |
| `Date` | `SystemTime` |

</div>

Each Rust type maps by default as the corresponding Java type does, strings
included (a reference to `String` unless `inline`), so a Rust struct and the
corresponding annotated Java class map to the same schemas; the parity suite
checks this (`produce/object-mapper`). The full table, and the few values
the two mappers store differently, are in
[Model your data](model-data.md#field-types).

### Validation

<div class="hn-mapping" markdown>

| Java | Rust |
| --- | --- |
| `ValidatorListener` (`getName`, `onValidate`) | [`Validator`][hollow_native::producer::validation::Validator] (`name`, `validate`) |
| `ValidationResult.from(v)...passed()` | `ValidationResult::builder(name)...passed()` |
| `ValidationResultType` | `Outcome` |
| `ValidationStatus`, `ValidationStatusException` | `ValidationStatus`, `producer::Error::Validation` |
| `ValidationStatusListener` | `Listener::validation_started`, `validation_completed` |
| `DuplicateDataDetectionValidator`, `RecordCountVarianceValidator`, `RecordCountPercentChangeValidator`, `MinimumRecordCountValidator`, `NullPrimaryKeyFieldValidator`, `ObjectModificationValidator` | The same names in [`producer::validation`][hollow_native::producer::validation] |

</div>

## Consuming

<div class="hn-mapping" markdown>

| Java | Rust |
| --- | --- |
| `HollowConsumer.withBlobRetriever(r)...build()` | [`Consumer::builder(r)...build()`][hollow_native::consumer::Consumer::builder]; every option is on [Consume](consume.md#creating-a-consumer) |
| `triggerRefresh()`, `triggerRefreshTo(v)`, `triggerRefreshTo(VersionInfo)` | `refresh()`, `refresh_to(v)`, `refresh_with(target, &cancel)` |
| `triggerAsyncRefresh()`, `triggerAsyncRefreshWithDelay(ms)` | a [`Follower`][hollow_native::consumer::Follower], or a thread of yours calling `refresh` |
| `getCurrentVersionId()`, `getStateEngine()` | `consumer.current()`, then `bundle.version()`, `bundle.state()`; on a hot path of many threads, a [`BundleReader`][hollow_native::consumer::BundleReader] per thread (`consumer.reader()`) |
| `withGeneratedAPIClass(MovieAPI.class)`, `getAPI()` | `consumer.attach(Model::<Movie>::new()?)`, then `bundle.get(&attachment)` |
| `getInitialLoad()` | `wait_for_initial_load(timeout)` |
| `addRefreshListener`, `removeRefreshListener` | `add_listener`, `remove_listener` |
| `RefreshListener`, `TransitionAwareRefreshListener`, `AbstractRefreshListener` | [`RefreshListener`][hollow_native::consumer::RefreshListener], one trait with empty defaults |
| `BlobRetriever`, `HollowConsumer.Blob` | [`BlobRetriever`][hollow_native::consumer::BlobRetriever] (`snapshot`, `delta`, `reverse_delta`, `open`; the delta lookups also receive the requested version and choose with `choose_delta`), [`Blob`][hollow_native::blob::Blob] |
| `HollowFilesystemBlobRetriever`, `withLocalBlobStore(dir)` | [`FilesystemRetriever`][hollow_native::consumer::FilesystemRetriever], with `fallback` for a local store |
| `AnnouncementWatcher`, `subscribeToUpdates` | [`AnnouncementWatcher`][hollow_native::consumer::AnnouncementWatcher] (`latest`); a `Follower` polls it |
| `HollowFilesystemAnnouncementWatcher` | `FilesystemAnnouncementWatcher` |
| `HollowConsumer.VersionInfo` | `VersionInfo` |
| `DoubleSnapshotConfig`, `forceDoubleSnapshotNextUpdate` | [`DoubleSnapshotConfig`][hollow_native::consumer::DoubleSnapshotConfig], `force_double_snapshot_next_update` |
| `clearFailedTransitions` | `clear_failed_transitions` |
| Java 7.17.0 only · `holdVersion(v)`, `HollowVersionHold` | an `Arc<Bundle>` kept ([Version holds](consume.md#version-holds)) |
| Java 7.17.0 only · `HollowVersionDiff` | [`ReadState::changes_since`][hollow_native::read::ReadState::changes_since] |
| `withFilterConfig`, `HollowFilterConfig`, `TypeFilter` | `read_options(ReadOptions::new().filter(...))`, [`TypeFilter`][hollow_native::read::TypeFilter] |
| `getRefreshLock()`, object longevity | Not needed: take the bundle once ([why](consume.md#consistent-reads)) |
| `HollowConsumerMetrics`, `withMetricsCollector` | `consumer::Metrics`, `metrics_collector` |
| `HollowReadStateEngine` | [`ReadState`][hollow_native::read::ReadState] |
| `HollowBlobReader.readSnapshot`, `applyDelta` | [`ReadState::read_snapshot`][hollow_native::read::ReadState::read_snapshot], `ReadOptions::read_snapshot`, `apply_delta` (returns the next state) |
| `getTypeState(name).getPopulatedOrdinals()` | `state.type_state(name)`, then `populated_ordinals()` |

</div>

## The generated API

The derive generates the typed API from the Rust types, and
[`codegen`][hollow_native::codegen] generates the Rust types from schema text
([Read data](read-data.md)).

<div class="hn-mapping" markdown>

| Java | Rust |
| --- | --- |
| `HollowAPIGenerator` | [`codegen::generate`][hollow_native::codegen::generate] in a build script, then `#[derive(Hollow)]` |
| `MovieAPI` (a `HollowAPI`), `new MovieAPI(engine)` | [`View<Movie>`][hollow_native::model::View], `Model::<Movie>::new()?.bind(&state)` |
| `getMovie(ordinal)`, `getAllMovie()` | `view.get(ordinal)`, `view.all()` |
| `getMovieTypeAPI()` | the `View` itself |
| `Movie` (a `HollowObject`) | `MovieRef<'a>`, a `Copy` handle; `located()` to read several fields of one found by ordinal ([Record handles](read-data.md#record-handles)) |
| `movie.getTitle()`, boxed getters returning null | `movie.title()` returning an `Option` |
| `movie.getTitle().getValue()` (a referenced `String`) | `movie.title()` returns the text for a `String` field; for a generated `HString` reference, read its `value()` through the handle |
| `isTitleEqual(s)` | `movie.title() == Some(s)`, or `==` on the `HollowStr` |
| `HollowList`: `size()`, `get(i)`, iterator | [`ListRef`][hollow_native::model::ListRef]: `len()`, `get(i)`, `iter()` |
| `HollowSet`: iterator, `contains`, `findElement` | [`SetRef`][hollow_native::model::SetRef]: `iter()`, `contains`, `find` |
| `HollowMap`: `entrySet`, `get`, `findKey`, `findValue`, `findEntry` | [`MapRef`][hollow_native::model::MapRef]: `iter()`, `get`, `find` |
| `Movie.uniqueIndex(consumer)`, `MoviePrimaryKeyIndex` | [`PrimaryKeyIndex<Movie>`][hollow_native::model::PrimaryKeyIndex], attached with `consumer.attach(movies.primary_key_index())`; it indexes the model's key |
| `UniqueKeyIndex.from(...)`, `HashIndex.from(...)`, `HashIndexSelect` | `UniqueIndex<Movie>`, `model::HashIndex<Movie>`, `model::HashIndex<Movie, Actor>`, attached with `movies.unique_index(paths)`, `movies.hash_index(paths)`, `movies.hash_index_with_select(&actors, path, paths)` |
| `setGetterPrefix`, `setUseBooleanFieldErgonomics`, `withHollowPrimitiveTypes` | Not generated: getters are the snake-case field names |

</div>

## Indexes and the generic API

<div class="hn-mapping" markdown>

| Java | Rust |
| --- | --- |
| `HollowPrimaryKeyIndex(engine, type, fields...)` | [`UniqueKeyIndex::new(&state, type, paths)`][hollow_native::index::UniqueKeyIndex::new], or [`UniqueKeyIndex::primary_key`][hollow_native::index::UniqueKeyIndex::primary_key] for the schema's key |
| `getMatchingOrdinal(keys...)` | `find(key)` returning `Option<Ordinal>`; a compound key is a tuple |
| `containsDuplicates()`, `getDuplicateKeys()` | `contains_duplicates()`, `duplicate_keys()` |
| `HollowHashIndex(engine, type, "", match...)`, `HollowHashIndex(engine, type, select, match...)` | [`index::HashIndex::new(&state, type, match_paths)`][hollow_native::index::HashIndex::new], [`HashIndex::with_select(&state, type, select, match_paths)`][hollow_native::index::HashIndex::with_select] |
| `findMatches(...)`, `HollowHashIndexResult`, `HollowOrdinalIterator` | `find_matches(key)`, [`Matches`][hollow_native::index::Matches] (`len`, `iter`, `get`) |
| `listenForDeltaUpdates()`, `detachFromDeltaUpdates()` | `consumer.attach(model.primary_key_index())` for a typed index, `consumer.attach_index(...)` for any other, and dropping the `Attachment`; `updated(&next)` by hand |
| `approxHeapFootprintInBytes()` | `approx_heap_size()` |
| `GenericHollowObject`, `GenericHollowList`, ... | The type states of [`read`][hollow_native::read]: `ObjectState::read_str(ordinal, field)`, `SetState::record(ordinal)`, ... |
| `findElement`, `findKey`, `findValue`, `findEntry` | `SetRecord::find`, `MapRecord::find` |
| `HollowFieldMatchQuery` | Not ported: a scan over the generic API ([Scanning](index-and-query.md#scanning)) |

</div>

## Tools

<div class="hn-mapping" markdown>

| Java | Rust |
| --- | --- |
| `HollowChecksum` | [`ReadState::checksum`][hollow_native::read::ReadState::checksum], `checksum_with_common_schemas` |
| `HollowRecordStringifier`, `HollowRecordJsonStringifier` | `stringifier::object`, `stringifier::object_json`. See [Printing records](tools.md#printing-records) |
| `TransitiveSetTraverser` | Not ported |
| `HollowDiff` | `diff::objects`. See [Comparing two states](tools.md#comparing-two-states) |
| `HollowHistory` | Bounded state retention and per-type comparisons with `history::History`. See [Changes over time](tools.md#changes-over-time) |
| Command-line tools (Go's `hollow-query`, `hollow-diff`, ...) | Not ported yet ([Command-line tools](tools.md#command-line-tools)) |

</div>

[Tools](tools.md) has the full list, including what is not ported.
