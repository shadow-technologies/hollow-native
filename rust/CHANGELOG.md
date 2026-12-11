# Changelog

All notable changes to the Rust crates `hollow-native` and
`hollow-native-derive` are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the crates use
[semantic versioning](https://semver.org/spec/v2.0.0.html) with tags of the
form `rust/vX.Y.Z`. While the major version is 0, a minor release may change
the API; a patch release never does. The release policy is in
[RELEASING.md](https://github.com/shadow-technologies/hollow-native/blob/main/RELEASING.md).

## [Unreleased]

The Rust implementation has not been released yet.

### Added

- `schema`: the data model of Hollow types (`Schema`, `ObjectSchema`,
  `ListSchema`, `SetSchema`, `MapSchema`, `Field`, `FieldType`,
  `SchemaKind`), valid by construction (`SchemaError`); the schema language
  (`Schema::parse`, `parse_all`, `Display` as Java's `HollowSchema.toString`,
  `ParseError` with line and column); the binary form inside blobs
  (`Schema::read_binary`, `Schema::write_binary`); and the common and union
  of two object schemas (`ObjectSchema::common`, `ObjectSchema::union`).
- `blob`: the blob header (`BlobHeader::read_from`, `BlobHeader::write_to`,
  `HEADER_VERSION`), `DecodeError`, blob kinds and file names (`BlobKind`,
  `local_name`, `local_path`), compression hooks (`Compressor`,
  `CompressWriter`, `NoCompression`) and the announcement file
  (`ANNOUNCEMENT_FILE`, `read_announcement`, `write_announcement`).
- `read`, `index`, `consumer`: the consumer-side API, as a draft for review:
  every item is declared and documented, and the functions that do the work
  panic with `todo!()` until they are implemented. The examples under
  `hollow-native/examples` show its use.
- `read`: reading snapshots works. `ReadState::read_snapshot` and
  `ReadOptions::read_snapshot` load a snapshot, validating everything the
  reads rely on (a corrupt or truncated blob is a `DecodeError`, never a
  panic); `TypeFilter` leaves types and fields out as Java's does,
  recursive rules included; `ReadState::empty`, `types`, `type_state`,
  `object_type`, `list_type`, `set_type`, `map_type`, `header_tags` and
  `randomized_tag` give the state's contents. `ObjectState` reads fields by
  position (`read_int`, `read_str`, ..., `read_value`, `is_null`,
  `field_index`), and the new `ObjectRecord` (`ObjectState::record`,
  `ObjectState::records`) reads several fields of one record located once;
  `Column` reads a field with a static type. `ListState`, `SetState` and
  `MapState` read records through `ListRecord`, `SetRecord` and
  `MapRecord`, whose iterators allocate nothing and follow Java's bucket
  order; `SetRecord::contains` and `MapRecord::get` probe by ordinal.
  `HollowStr` gains `code_point_count`, `len_utf16` and `is_empty`.
  `ReadState::checksum` and `checksum_with_common_schemas` compute Java's
  `HollowChecksum`. Still `todo!()`: applying deltas, `changes_since`, and
  hash-key lookups (`find`, `hash_key_types`).
- `write`, `producer`, `model`, `codegen`: the producer side and the typed
  layer, as a draft for review in the same form: the write state with
  per-thread writers and by-position records, incremental mutations, the
  producer and incremental producer with listeners and Java's validators,
  the traits `#[derive(Hollow)]` implements and the runtime it calls
  (schemas, object mapper, typed handles, typed indexes, a consumer
  attachment), and the schema-to-struct generator. The examples
  `derive_movie.rs` and `derive_mapped.rs` write out the derive's expansion.
- `producer`: producing works. `Producer` runs Java's cycle stages
  (populate, no-delta, header tags, publish in Java's order, the integrity
  check with its two halves in parallel, validation, announcement), rolls
  the write state back and withdraws a failed cycle's blobs
  (`Publisher::withdraw`) unless announcing failed; `restore` fails unless
  the store reaches the version exactly; `run_compaction_cycle`;
  `IncrementalProducer`; `FilesystemPublisher` (links staged files into
  place), `InMemoryPublisher` (also a `BlobRetriever`),
  `FilesystemAnnouncer`, `FilesystemBlobStager`, `InMemoryBlobStager`,
  `VersionMinterWithCounter`; the six shipped validators with Java's names,
  messages and details. Mapped values (`initialize_data_model_for`,
  `ObjectModificationValidator`) wait for the typed layer.
- `write`: `Mutations` (keyed by canonical primary-key bytes, with flat
  records a `Writer` builds for a mutation), `WriteState::apply_mutations`
  (the removal closure follows the prior read state when the data model
  changed), compaction (`needs_compaction`, `compact`, `CompactionConfig`
  with a byte budget), `Mutations::counts`, and the error
  `Error::MutationReference`.
- `model`: the typed layer works, on hand-written expansions of
  `#[derive(Hollow)]` (`examples/models/`; the derive comes next).
  `Model::new` describes a Rust type and every type it references with
  Java's `HollowObjectMapper` rules (names, boxed types, inline fields,
  collection names from the default element names, default and declared
  hash keys, key paths checked, shard pins, name and shard conflicts,
  invalid options naming the field); the object-mapper model of the parity
  suite gives Java's schemas. `write::Writer::add` adds a value and what it
  references, depth first, deterministically (`HashSet` and `HashMap` in
  `Ord` order), refusing `i32::MIN`, `i64::MIN`, a `u64` above `i64::MAX`
  and sub-millisecond times with `write::Error::Value` naming the field;
  the first add of a type through a state registers it
  (`WriteState::register` does it ahead), and each writer keeps the plan
  it resolved, so that adds look nothing up by name and, once the
  writer's buffers have grown, allocate nothing but what the stored
  records need. `Model::bind` and `View` read a state through `Copy`
  handles, with no per-read lookup or allocation, `View::updated` (and
  `Attach for Model`) keeping the bound views of the types a delta did not
  change; `PrimaryKeyIndex`, `UniqueIndex` and `HashIndex` return
  handles and follow consumers; `read_owned` reads values back.
- `#[derive(Hollow)]`, the new crate `hollow-native-derive`, re-exported
  as `hollow_native::Hollow` by the new optional feature `derive` (off by
  default: without it the library still has no dependency). It implements
  the typed layer for a struct with named fields or a fieldless enum, with
  every option of the grammar in `model` (`name`, `primary_key`, `shards`,
  `handle`, `crate` on a struct; `name`, `key`, `inline`, `type_name`,
  `element_type_name`, `key_type_name`, `value_type_name`, `hash_key`,
  `shards`, `skip` on a field; `name` on an enum and its variants), and
  refuses at compile time, with a message on the offending option or
  field, what the grammar does not allow, the shapes it does not map
  (generics, lifetimes, tuple and unit structs, unions, variants with
  fields), a field named `ordinal` or `read_owned`, and a struct that
  refers to itself. The examples' models, the tests and the parity driver
  use it; the hand-written expansions are gone.
- `model`: the part options `element(...)`, `map_key(...)` and
  `map_value(...)` (`FieldOptions::with_element`, `with_map_key`,
  `with_map_value`) give a collection nested in a collection its name,
  hash key and shard count, which the flat options cannot reach; field
  paths can be given as a list of strings (`primary_key = ["a,b"]`) for
  names with commas or spaces.
- `codegen`: `generate` turns schemas into Rust structs annotated for the
  derive that map back to exactly those schemas, for any valid data model
  (every object type a struct, `HString` included; every field an
  `Option`; options only where the default mapping differs; documented,
  collision-free naming rules; names only in escaped string literals).
  `names` reports what each type and field is called. `Config` gains
  `visibility`, `header` and `allow_missing_types` (a type the schemas
  reference but do not hold becomes a struct without fields, for a
  filtered state), and its default derive path is the re-export
  `::hollow_native::Hollow`. `Error::InvalidKeyPath` replaces
  `Error::Unsupported`: nothing is unsupported any more.

- Documentation: the crate-level page gives what Hollow is, the modules
  with their Java counterparts, a first example and the `derive` feature;
  the repository's documentation site has a Rust section (install and
  first run, a walkthrough, modelling, producing, consuming, reading,
  indexing, validating, running in production, testing, tools, the state
  engines, migrating from Java), whose code samples are the tested crate
  `hollow-docsite` (unpublished). The site's production page explains why
  glibc's default allocator settings cost a consumer time on every state
  it replaces, with measurements, and what to set.

### Changed

- `model` (the typed layer's draft, as measured on the performance
  dataset, where a typed read now costs no more than a by-position one):
  `Field::get` takes the `read::ObjectRecord` the handle's getter
  located, instead of an ordinal; an inline field binds to an
  `InlineView` (its position) instead of an `Option<Column>` holding its
  own `Arc`; a struct handle holds its bound view and a `RecordAt` (the
  record located by `View::all`, or the ordinal a reference holds,
  located when read), four words instead of two, built with
  `ObjectView::at` and `ObjectView::all` and read with
  `ObjectView::record`; collection handles hold their record located or
  their ordinal, so `ListRef::record`, `SetRef::record` and
  `MapRef::record` return an `Option`; `HollowType::all` (with a default)
  lets structs and collections iterate located records; `RefView::get`
  reads a reference as its type's value. `FieldOptions`
  implements `Hash`. A derived type that references itself does not
  compile; `Error::CircularReference` reports cycles of hand-written
  implementations.
- `model`: a struct, enum or collection handle keeps its ordinal when
  the read state does not hold its type (a reference to a filtered-out
  type), and reads as absent, as Java's generated API reads a missing
  type: `HollowType::get` of a struct or collection is always `Some`,
  `ObjectView::at` returns a `RecordAt`, and `ListView::get`,
  `SetView::get` and `MapView::get` return the handle itself.
- `blob::Blob` (moved from `consumer`, which re-exports it) identifies a
  blob for producers and consumers alike, header blobs included; its
  `Display` is the filesystem name, and `Blob::local_path` and
  `Blob::from_local_name` replace `blob::local_name` and `blob::local_path`.
- `blob::Compressor` takes and returns boxed streams it owns, `Send`, so
  that compressed streams can cross threads; `CompressWriter` is `Send`.
  `HollowChecksum`. Still `todo!()`: applying deltas and `changes_since`.
- `read`: hash-key lookups inside sets and maps work (Java's `findElement`,
  `findKey`, `findValue`, `findEntry`). `SetRecord::find` and
  `MapRecord::find` probe from the bucket Java's `SetMapKeyHasher` hash
  selects (Java's `String.hashCode` over UTF-16 units, surrogate pairs
  included) and allocate nothing, for non-ASCII string keys too;
  `SetState::hash_key_types` and `MapState::hash_key_types` report the
  bound key; `SetRecord::contains` and `MapRecord::get` probe by the
  element's hash key, and scan when the key cannot be bound (a filter
  removed a type it reads). A set or map state holds the object states its
  key reads. Every probe is bounded by the bucket count, so a corrupt table
  whose buckets are all full ends the search. `KeyValue` documents that an
  `Int` or `Long` key for a reference converts within `i32`'s range, -1
  standing for a null reference, as in Java.
- `index`: `UniqueKeyIndex` (Java's `HollowPrimaryKeyIndex`) and
  `HashIndex` (Java's `HollowHashIndex`) work. The unique key index is one
  bit-packed open-addressed table within Java's memory budget, with
  fingerprints in the room Java leaves empty; the hash index is four packed
  arrays, and `Matches` reads them in place. Lookups are generic over `Key`
  and allocate nothing. `updated` shares the tables when every type state
  the index reads is unchanged and rebuilds otherwise (the incremental
  update from a delta's changes comes with `changes_since`).
  `UniqueKeyIndex::contains_duplicates` scans once and remembers the
  answer, rather than counting during the build. New
  `index::Error::TooManyMatches`, for a hash index of more than 2^32 - 1
  matches. Field paths, nulls, NaN and duplicates behave as Java's indexes
  on Go's Java-verified edge cases.
  `HollowChecksum`. Still `todo!()`: hash-key lookups (`find`,
  `hash_key_types`).
- `read`: applying deltas works. `ReadState::apply_delta` applies a delta
  or reverse delta and returns the next state, leaving the state it was
  called on untouched: the whole delta is read and checked before anything
  is built (a delta of another origin is `Error::DeltaMismatch`, a
  truncated or corrupt one a `DecodeError`, and neither leaves anything
  behind), then only the shards the delta changes are rebuilt, in parallel
  on up to `ReadOptions::max_threads` scoped threads; every other type and
  shard is shared with the old state (`TypeState::ptr_eq`). Resharded types
  and data model changes are followed as Java follows them, and the
  snapshot's filter keeps applying. `ReadState::changes_since` reports the
  ordinals removed and added between a state and an older state of its
  chain; a state retains that record of the deltas applied after it only
  while it is alive.
- `write`: the write state works (Java's `HollowWriteStateEngine` and
  `HollowBlobWriter`). `WriteState` registers types (`add_type`,
  `add_type_with_shards`), takes records from any number of threads through
  per-thread `Writer`s (`object` with `RecordBuilder`'s setters, `add_list`,
  `add_set`, `add_map`), carries records over (`add_all_objects_from_previous_cycle`,
  `add_ordinal_from_previous_cycle`, `remove_ordinal_from_this_cycle`),
  writes snapshots, deltas, reverse deltas and header blobs that Java reads,
  byte for byte the size of Java's and Go's, runs the cycle
  (`prepare_for_next_cycle`, `reset_to_last_prepare_for_next_cycle`,
  `has_changed_since_last_cycle`, header tags and randomized tags), chooses,
  pins and reshards shard counts, and restores from a read state
  (`restore_from`, `restored_from`). Adds go through a striped concurrent
  ordinal map without `unsafe` whose ordinals stay dense under any
  interleaving; blobs are encoded shard by shard on several threads, with
  the same bytes whatever their number. Still `todo!()`: the object mapper
  (`Writer::add`, `WriteState::register`), `Mutations` and
  `apply_mutations`, and compaction.
- `write`: `Writer::add_set` stores an element given twice twice, as Java's
  `HollowSetWriteRecord` does (the draft said once). New
  `Error::InvalidHashKey`, which a write returns for a set or map whose hash
  key names a field path that does not lead to a value, as Java fails it.
  `RecordBuilder::set_ref` refuses an ordinal above 2^29 - 1 with
  `Error::OrdinalOutOfRange`.
- `index`: `UniqueKeyIndex::updated` updates a copy of its table with the
  records removed and added since the index's state
  (`ReadState::changes_since`, across one delta or several, reverse deltas
  included), as Java's delta update of a listening index does, and
  rebuilds after a snapshot or when that is not worthwhile or not sound:
  more than a tenth of the records removed, more than a fifth removed and
  added together, or more than half as many keys to read as a rebuild reads
  (a rebuild is then cheaper), the table outside a load of 0.3 to 0.85 or larger than a fresh
  table may be, the ordinals needing
  another width, or a record that a key reaches through a reference
  replaced by another at its ordinal. The result answers every lookup, the
  duplicate keys included, as a fresh build does. `UniqueKeyIndex::updated`
  and `HashIndex::updated` also keep their tables, bound to the new type
  states, when the records they read did not change but their type states
  did (a set or map type whose hash key reads a type a delta changed is
  rebound with the same records); the hash index rebuilds otherwise, as
  Java's does.
- `consumer`: a refresh checks its cancel token once more after its last
  blob is read, before building the attachments: a refresh cancelled by
  then publishes nothing, builds nothing, and a snapshot it was forced to
  load stays forced. The documentation now says that attachments are built
  in parallel on scoped threads when there are several (not in
  registration order on the refreshing thread).

- `write::ObjectRecord`, the builder of an object record, is now
  `write::RecordBuilder`: `read::ObjectRecord`, a view of a stored record,
  had the same name with the opposite role.
- `consumer::Blob` is gone: `blob::Blob` is the one path to the type.
- `Mutations::counts` returns a `MutationCounts` with named fields
  (`deleted`, `added_or_modified`) instead of a pair.
- `index::HashIndex::new(state, type, match_paths)` indexes the matching
  records themselves, and `HashIndex::with_select(state, type, select_path,
  match_paths)` selects through a path: `new` took a select path that was
  `""` for "the matched record itself".
- `consumer::BundleReader` (`Consumer::reader`): a per-thread reader of
  the current bundle whose `current` reads one shared counter and takes the
  lock only after a new bundle was published, for hot paths on many
  threads, where `Consumer::current`'s lock and reference count contend.

- `model`, `hollow-native-derive` (second review of the typed layer):
  `HollowEnum` no longer requires `Copy` (`name` takes `&self`; the
  derive implements the new `NAMES` and `from_index`, and `from_name` has
  a default); a derived enum binds to the new `EnumView`
  (`BindContext::enumeration`), which finds each record's variant once,
  so that `EnumRef::get` is a lookup (a 50-variant enum: 142 to 6 ns per
  read) and `EnumRef::new` takes an `EnumView`. The typed `HashIndex`
  follows the untyped API: `HashIndex::new(model, state, match_paths)`
  indexes the type itself, `HashIndex::with_select(model, selected,
  state, select_path, match_paths)` selects through a path, and
  `HashIndex::model` is gone. `Model::primary_key_index`, `unique_index`,
  `hash_index` and `hash_index_with_select` return an `AttachIndex`, the
  consumer attachment of the index (`consumer.attach(movies.primary_key_index())`).
  Struct handles gain `located()` (`ObjectView::locate`), which
  `read_owned` and `Debug` use (`read_owned` of a referenced struct 12%
  faster), and a field cannot be named `located`. Each getter takes its
  field's visibility. `model::Error::Field` displays the field only, its
  cause being its `source()`.
- `read::Key` is implemented for tuples of up to twelve keys (six
  before), and a typed primary key has up to twelve `key` fields.
- `codegen`: `Config::max_depth` (default `Config::DEFAULT_MAX_DEPTH`,
  24) bounds the chains of references a data model may have, refused with
  the new `Error::TooDeep`, and `Error::TooLarge` refuses a Rust type of
  more than 256 nested collections; a key of more than twelve fields is
  declared with `primary_key`.
- `write`: blobs are written as their shards are encoded, with a bounded
  look-ahead (two shards per thread, 32 MiB), instead of after encoding
  them all: writing a 93.5 MiB snapshot raised the peak resident set by
  about 80 MiB, now by 0 to 9 MiB.

### Fixed

Defects found by an independent review of the library:

- Key paths (set and map hash keys, primary and unique keys, `Mutations`)
  are resolved by one iterative, budgeted resolver on the read and write
  sides: a hash key that expands forever (a type that refers to itself, or
  two single-field primary keys naming each other) is
  `write::Error::InvalidHashKey` (it looped allocating without bound, or
  overflowed the stack), and a snapshot declaring a chain of 100,000
  single-field primary keys loads (it overflowed the stack).
- Nothing recurses once per type of a blob's data model: the type filter's
  recursive rules and the write side's dependency order walk with
  worklists (a header with a chain of 100,000 types aborted the process).
- A type's max ordinal is limited, as Java's: above 2^29 - 1 (2^31 - 1 for
  a blob whose header tag `hollow.partitioned.ordinal.map` is `true`) a
  snapshot or delta is refused with the new `DecodeError::MaxOrdinalLimit`;
  `ReadOptions::max_ordinal` lowers or raises the limit for the snapshot
  and every state derived from it. The documentation of `ReadState`,
  `read_snapshot` and `apply_delta` says what bounds a state's memory (its
  max ordinals times its record widths, which a producer chooses). A
  sparse delta costs what its data holds: a 103-byte delta adding ordinal
  2^29 - 1 to an empty type took 6.6 s and 1.2 GB, now 0.3 ms and 3 MB.
  Memory the allocator refuses for the next state's populated ordinals is
  a `DecodeError` instead of an abort.
- Decoding errors in a type's data name the type and shard
  (`DecodeError::InType`; `DecodeError::root` is what was wrong).
- `Producer`: a listener that panics leaves the producer consistent with
  what it published and announced. The producer moves to the announced
  version and closes its cycle before `announcement_completed`, and
  updates its metrics before `cycle_completed` (it stayed one version
  behind its consumers and published `delta-1-3` after announcing 2); a
  panic between the first published blob and the announcement withdraws
  what the cycle published. `Listener` documents each event's case.
- `Producer`: records added through `write_state()` outside a cycle are
  discarded when the next cycle starts; they leaked into the next version.
- `Producer`: the schema hash (header tag `hollow.schema.hash`) orders type
  names by UTF-16 code units, as Java's `HollowSchemaHash` and the
  consumer do; for names mixing U+E000 to U+FFFF with characters above
  U+FFFF the producer wrote a hash neither computes.
- Every error prints its cause once: an error's `Display` describes its own
  layer when `source()` returns the cause, and a transparent wrapper
  (`read::Error::Decode`, `producer::Error::Write` and `Validation`,
  `write::Error::Mapping`) delegates both. To print a whole chain, walk
  `source()`.
- `WriteState::restore_from` (and so `Producer::restore`) refuses a state
  holding a record at an ordinal above 2^29 - 1 (Java's partitioned ordinal
  map produces them) with `Error::PriorState`: the write state allocated
  gigabytes for it, and a record added again at such an ordinal vanished
  from the next version.
- Durability: `blob::write_announcement` writes a temporary file of a
  unique name and syncs it before renaming it (two announcers raced on one
  fixed name, and a crash could leave an empty announcement), then syncs
  the directory; `FilesystemPublisher` syncs a hard-linked blob and the
  directory; `FilesystemRetriever`'s cache syncs a blob saved from its
  fallback before giving it the blob's name, so a file under a blob's
  name is always complete.
- `Follower`: a failing announcement watcher (a corrupt announcement file)
  is reported at every check through the new
  `RefreshListener::watch_failed` and `Metrics::failed_watches` (as is a
  failing watcher in `Consumer::refresh`); the follower dropped the error
  and stopped updating without telling anyone. A panic in a refresh is
  counted in the new `Metrics::follower_panics` and the follower keeps
  following, as its documentation now says.
- Costs bounded by the input: applying a delta maps its fields to the
  state's in linear time (it compared every pair, 5 x 10^8 comparisons for
  a 32,767-field schema); `Consumer` reads a blob's stream at most 64 KiB
  past its data (it drained every stream to its end, so a stream that did
  not end hung the refresh); a record whose encoding passes 4 GiB is the
  new `write::Error::RecordTooLarge` (its spans were truncated).

Defects found by a second independent review (the typed layer, the
derive and the generator):

- `model::PrimaryKeyIndex` indexes the key the model declares, as Java's
  generated index does, and refuses a state whose key fields differ from
  the model's; it indexed the state's key, so a producer keying `Pair` by
  `b, a` made `find((1, 2))` return the record `a = 2, b = 1`.
- Key paths: a single-field primary key ending in `!`, reached by an
  expansion, stops it (Java's `FieldPaths`); the read side walked `c!` as
  a field name. The model and the generator resolve key paths by the same
  rules (their copies had drifted).
- `#[derive(Hollow)]`: a field named after a trait method (`clone`,
  `fmt`, `into`, ...) is read by its getter (`Debug` on a handle with a
  field `clone` overflowed the stack, `fmt` did not compile); the
  expansion compiles under `#![no_implicit_prelude]`; deprecated fields
  and types do not warn from it; a thirteenth `key` field and a
  `#[repr(packed)]` struct are refused with the derive's own message; a
  private field's getter is private; names reach the generated
  documentation as text (Markdown and HTML in a name are inert).
- `codegen::generate` is linear and does not recurse: 100,000 chained
  types or nested lists aborted with a stack overflow, a 4,000-type chain
  took ten seconds; a data model too deep to compile is refused.
- A collection type the data holds with other element, key or value
  types than the model's reads as absent (a `List<Person>` named
  `ListOfActor` was read as `Actor` records).
- `model::Error` chains name each cause once.
- `Producer`: the metrics are updated before `announcement_completed`, as
  documented (a listener panicking there skipped them).
- Binding a model finds field positions in linear time; an element that
  cannot be read is reported under its type's name in the data;
  `Describe::one_field` refuses a reference.
