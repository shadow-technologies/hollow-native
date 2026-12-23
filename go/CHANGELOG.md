# Changelog

All notable changes to the Go module
`github.com/shadow-technologies/hollow-native/go` are recorded here. The
format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and
the module uses [semantic versioning](https://semver.org/spec/v2.0.0.html)
with tags of the form `go/vX.Y.Z`. While the major version is 0, a minor
release may change the API; a patch release never does. The release policy
is in
[RELEASING.md](https://github.com/shadow-technologies/hollow-native/blob/main/RELEASING.md).

## [Unreleased]

## [0.1.3] - 2026-12-23

This patch fixes consumer refresh and producer restore issues without
changing the public API. Requires Go 1.23 or later. Verified against
[the pinned Java Hollow commit](https://github.com/Netflix/hollow/commit/b1410e64a0ff30031b4aa4961e31931cb852531e),
two commits after **Java Hollow 7.17.1**.

### Changed

Building a unique key index on a single `INT` or `LONG` field of the indexed
type now uses the integer value directly. Null handling and lookups are
unchanged.

### Fixed

- Serialize announcement lookups with refreshes and keep the loaded
  version when the watcher reports no announcement.
- Check up to 32 earlier snapshots when the nearest snapshot cannot
  reach a requested version. Count only successful states toward the
  snapshot interval and publish a snapshot on schema changes.
- Refuse producer restore after a delta skipped a new type or field.
- Keep default versions increasing within the process when the counter
  fills or the system clock moves backwards.
- Keep previously published producer read states stable through later
  cycles, and rebuild the incremental duplicate index after a skipped
  validation. Sample the incremental policy once per validated cycle.
- Signal initial load before success listeners and metrics collectors run.
- Bound initial shard allocations and reject inconsistent collection
  sizes and ordinal ranges when reading snapshots and deltas.

## [0.1.2] - 2026-12-21

This patch reduces consumer overhead without changing the public API.
Verified in strict mode against **Java Hollow 7.17.1** and the
[pinned commit](https://github.com/Netflix/hollow/commit/b1410e64a0ff30031b4aa4961e31931cb852531e)
two commits later. Requires Go 1.23 or later.

### Changed

Consumers now allocate version-hold tracking only on the first hold for
a snapshot. Ordinary refreshes skip the associated locks until then.
Go retains `HoldVersion` after Java Hollow removed version holds in 7.17.1.

## [0.1.1] - 2026-12-14

This patch fixes producer restores, incremental updates, integrity checks
and record comparisons. Filesystem consumers can now find a requested
delta directly. When restoring a producer, load the whole state without
filtering. Give a field a new name if its type changes, and use a new
collection type name if its element, key, value or hash key changes.

Verified against **Java Hollow 7.17.0** with the strict parity suite.
Requires Go 1.23 or later and only the standard library.

### Added

- **Parity suite** (`parity`) now supports comparisons between Java, Go
  and Rust.
  - `ExecDriver.Timeout` and the `TimeoutDriver` interface
    (`RunTimeout`), which `ExecDriver` implements. `Suite` now kills an
    external driver's command, with every process it started (its process
    group, on Unix), when `CommandTimeout` expires. Before, it reported the
    hang and left the process running. A driver in a group of its own no
    longer receives the terminal's Ctrl-C, so a run that is interrupted or
    terminated kills the external drivers it is running before it ends.
  - A baseline implementation in the performance comparison:
    `PerfOptions.BaselineName` and `BaselineCommand` run a second driver
    on every workload, alternating with the reference and the
    implementation run by run. The baseline's results are reported in
    `PerfReport.Baseline`, `PerfReport.WorseThanBaseline`,
    `PerfWorkload.BaselineError` and `BaselineResultsMatch`, and
    `PerfMetric.Baseline`, `BaselineRatio` and `WorseThanBaseline`. The
    baseline is informational: `PerfReport.Complete` and the ratios to
    Java do not depend on it.
  - `PerfOptions.SourceDirs` and `PerfEnvironment.BaselineToolchain`. The
    new JSON fields are omitted when empty, so a report without a baseline
    is serialized exactly as before.
  - `TestPerformance` and `TestPublicFakeData` select the implementation
    with `-parity.impl`, as `TestParity` already did. Use
    `-parity.fakedata.also` to check two native implementations against
    the same Java digests on Netflix's public catalog.
  - `TestRefreshPerformance` measures sustained consumer refreshes on a
    generated catalog or an existing store. It checks every transition
    and the final digest, and reports p50, p95 and p99 latency and
    allocation counters with their runtime-specific scope.
- `read.Engine.Filtered` reports whether an engine was read with a filter
  that left out a type or a field.
- `checksum.ForEngineWithCommonSchemas` and `checksum.ForTypeWithSchema`:
  the checksum of a state over what it has in common with another state
  whose data model differs (Java's
  `HollowChecksum.forStateEngineWithCommonSchemas` and
  `HollowTypeReadState.getChecksum(withSchema)`).

### Changed

- `consumer.FilesystemRetriever` checks for the exact forward or reverse
  delta before listing the store. Requests for the latest version and
  refreshes without a direct delta still use the usual selection rules.

### Fixed

- `history.DiffObjects` and `diff.Objects` now match duplicate keys in
  ordinal order and distinguish null key fields from NaN. Reordering
  fields or adding null fields no longer changes a record's content,
  including when another record refers to it.
- `stringifier.ObjectJSON` now preserves the type and ordinal of a
  filtered-out collection element, map key or map value, as it does for
  direct references. Previously it silently omitted the element or side
  of the map entry.
- The performance comparison now checks the digest and phase counts in
  every process, including the optional baseline. The producer benchmark
  folds the number of distinct records in each cycle into its digest.
  Previously all drivers reported zero for that workload, and only the
  first process of each workload was checked. External drivers should
  follow the updated `bench` protocol in `parity/README.md`.
- On Unix, interrupting a parity run now stops the driver group and
  terminates the caller even when the driver exits immediately. Previously
  the caller could return success before the interrupt was delivered.
- Restoring a write engine or a producer from a state in which a field has
  the same name as in the data model and another type (an `int` that became
  a `long`, a reference to another type) is refused, with an error wrapping
  the new `write.ErrIncompatibleSchema`, as Java refuses it
  (`IncompatibleSchemaException`). Before, the field was restored as null,
  so every record of the type differed from the one added next, and the
  first delta removed and added the whole type. Give a field whose type
  changes a new name.
- If a type changed kind (for example, from an object to a list),
  `write.Engine.RestoreFrom` now rejects the change before restoring any
  records. You can retry with a compatible snapshot on the same engine.
- A producer or write engine no longer accepts a read state that was read
  with a type filter when restoring (`Producer.RestoreState`,
  `Incremental.RestoreState`, `write.Engine.RestoreFrom`,
  `write.RestoreFromRead`). It returns an error wrapping the new
  `write.ErrFilteredState`. Before, the restore succeeded, and the next
  cycle published a delta that added the records of a filtered-out type
  again from ordinal 0 without removing the old ones: consumers of the
  whole state that followed the delta, Java ones in particular, ended up
  with wrong records. Restore from an unfiltered state instead, as
  `Producer.Restore` does.
- The incremental producer refuses a record whose type's primary key ends
  at a reference (a key field path with a trailing `!`): `AddOrModify`,
  `AddIfAbsent` and `Delete` of `producer.IncrementalWriteState`, and
  `AddOrModify`, `AddIfAbsent` and `DeleteRecord` of `write.Mutations`,
  return an error. Before, such a record was keyed by a position in the
  record rather than by the referenced ordinal, so it never matched the
  record it meant: "add or modify" added a duplicate and kept the old
  record, "add if absent" always added, and a delete did nothing, or
  matched an unrelated record. Java refuses such a key too. Key the type by
  a field of the referenced type instead (`field.subfield`, or the field
  name without `!` when the referenced type has a single field), or delete
  with `DeleteKey`, which takes the referenced ordinal as a `write.Ref`.
- Reading a snapshot or a delta refuses a set whose element width, or a
  map whose key width, is 0 bits, with an error wrapping `read.ErrCorrupt`.
  Before, such a blob was accepted: every bucket of the set or map read as
  empty, and turned into a phantom entry once a later delta or a change of
  the shard count widened the field. Java never writes a width of 0, so
  only a corrupt or hand-made blob is affected.
- In the first cycle after a restore (`Producer.Restore`,
  `write.Engine.RestoreFrom`, `write.RestoreFromRead`), new records fill the
  holes of the restored state largest first, as Java does, also after
  `ResetToLastPrepareForNextCycle`. Before, they filled them smallest first,
  so a Go producer that restored assigned other ordinals than a Java one
  would, and wrote different (equally valid) blobs. Later cycles still fill
  holes smallest first. Nothing to change in code that uses ordinals only
  as Hollow hands them out.
- After a restore under a data model that added fields to an object type
  (a producer redeployed with a grown model), a record that equals a
  restored one in the fields both schemas have keeps the restored ordinal,
  as in Java. Before, every such record got a new ordinal in the first
  cycle: the first delta removed and added the whole type again, together
  with every record referring to it, and left the old ordinals as holes
  (in the parity scenario `references-model-grows`, a delta of 2,873 bytes
  instead of Java's 2,171). Consumers ended up with the same data either
  way; the delta is now as small as Java's. In that first cycle the adds to
  such a type are serialized, so they do not scale across goroutines; later
  cycles, and other types, are unaffected.
- `validation.RecordCountPercentChangeValidator` fails a validation whose
  threshold is NaN, as Java's does, with no change named in the message.
  Before, it passed. To leave a change unchecked, leave its threshold
  function nil.
- The incremental check of `validation.DuplicateDataDetectionValidator`
  (`WithIncremental`) lists the keys that duplicate a record of the
  previous state in the order Java's `HashMap` iterates them, as Java's
  validator does. Before, they came in the order first seen, so with two or
  more such keys the message differed from Java's, and with more than ten
  it could name other keys. The null primary key validator, which already
  followed that order, now also follows the resize Java makes when nine
  keys fall in one bucket of a small table. Alerts that match these
  messages exactly may see the keys in another order.
- When a cycle changes the data model, the producer's integrity check
  compares an object type whose schema changed over the fields both
  schemas have, as Java's does. Before, it left such a type out of the
  check altogether, so a delta that got its unchanged fields wrong would
  have passed.
- After restore, the default producer integrity check now rejects a changed
  list or set element type, map key or value type, or set or map hash key
  (including its field order), even on empty collections. The first cycle
  that publishes a change fails with an error wrapping
  `producer.ErrIntegrityCheck`, as Java's integrity check also fails.
  Use a new type name for the changed collection.

## [0.1.0] - 2026-12-10

The first release of the Go implementation of Hollow, a native port of
Netflix's Java Hollow: producers and consumers written with it read and
write the same blobs as Java Hollow, and can be mixed with Java ones.

Verified against **Java Hollow 7.17.0** (the reference recorded in
`docs/compatibility/reference-baseline.md`): the parity suite passes in
strict mode, with no known gap, consuming Java's data, producing data Java
consumes, and continuing each other's delta chains. Requires Go 1.23 or
later; no dependencies outside the standard library.

### Added

- **Producer** (`producer`, Java's `HollowProducer`): cycles that populate,
  publish, check integrity, validate and announce a state; snapshots,
  deltas and reverse deltas; restoring at startup from a published state;
  rolling back; version minters; listeners and metrics; blob stagers and
  compression; filesystem and in-memory publishers and announcers. The
  incremental producer (`HollowProducer.Incremental`) is fed changes keyed
  by primary key, and compaction cycles fill the ordinal holes removed
  records leave.
- **Validators** (`producer/validation`): the validators Java ships
  (duplicate data detection, minimum record count, record count variance,
  object modification).
- **Consumer** (`consumer`, Java's `HollowConsumer`): loads a state and
  follows it by deltas, planning refreshes as Java does (forward and reverse
  deltas, double snapshots); announcement watchers, including the
  filesystem one; a filesystem blob retriever that can sit in front of a
  remote store (Java's local blob store); refresh listeners
  and metrics; version holds; type and field filters. `Engine()` never locks,
  and a state it returned stays valid and unchanged after later refreshes.
- **Read state engine** (`read`, `HollowReadStateEngine`): loads snapshots
  and applies deltas, sharded types included, reads records generically,
  finds elements and entries of sets and maps by hash key, and refuses
  truncated or corrupt blobs and deltas from another state with an error.
- **Write state engine** (`write`, `HollowWriteStateEngine` and
  `HollowObjectMapper`): builds states and writes blobs; maps Go structs to
  schemas with `hollow` struct tags; flat records; mutations; compaction.
  Adding records is safe from any number of goroutines.
- **Generated typed API** (`codegen`, `cmd/hollow-codegen`, runtime in
  `api`; Java's `HollowAPIGenerator`): generated from a `.hollow` schema or
  from Go structs; record handles that allocate nothing; lists, sets and
  maps; typed primary key, unique key and hash indexes; bindings that follow
  a consumer. `--license` (`codegen.Config.License`) adds an SPDX line to
  the generated file.
- **Indexes** (`index`): primary key, unique key and hash indexes over any
  read state, which can follow a consumer's deltas.
- **Schemas** (`schema`): schemas, the schema language parser and printer,
  and the binary schema encoding.
- **Tools**: `query` and `cmd/hollow-query` (lookups without a kept index),
  `checksum` and `cmd/hollow-checksum` (checksums equal to
  `HollowChecksum`'s), `diff`, `history` and `cmd/hollow-diff`,
  `cmd/hollow-history` (comparing states), `stringifier` (records as text or
  JSON), `traverse` (following references), `blob` (blob headers, file
  names, compression and the announcement file).
- **Test helpers** (`hollowtest`, Java's `hollow-test`): `ReadEngine` builds
  a read state from structs in one call, `RoundTrip` reads back a write
  engine's snapshot, `Producer` publishes data sets into memory and creates
  consumers over them, and `Records` passes a slice of structs as a data
  set.

### Changed

These changes were made before the first release, while preparing it; they
matter only to code written against an untagged commit.

- `read.ObjectState.ReadInt`, `ReadLong`, `ReadBool`, `ReadFloat`,
  `ReadDouble`, `ReadString`, `ReadBytes` and `ReadOrdinal`, the by-name
  readers, report `ok=false` for a field of another type instead of
  reinterpreting its bits. The by-index readers (`ReadIntByIndex` and so on)
  do not check the type, as before, and are documented as such. The by-name
  readers find the field through a lookup built once per type when a
  snapshot is loaded (and kept across deltas), and check its type with an
  integer comparison: they are as fast as before the check for a type of a
  few fields, and several times faster for a type of many fields.
- `stringifier.Object` and `stringifier.ObjectJSON` render BYTES fields as
  Java does, as the signed byte values (`[1, 2, -3]`, and the JSON array
  `[1,2,-3]`), instead of `<unsupported>` and `null`.
- `write.Engine`: adding a new record to a type that already holds 2^29
  records (Hollow's ordinal limit) fails before anything is stored; before,
  the record was stored and marked populated first. An add that overlaps
  writing a blob, `PrepareForNextCycle` or `ResetToLastPrepareForNextCycle`
  (a misuse) now fails with `write.ErrNotAcceptingRecords` instead of racing
  with it, and the cycle's blob writes then return the new
  `write.ErrAddDuringWrite`, so that a producer does not publish a state
  missing those records. `write.AddStruct` adds every record a struct
  references in the cycle it started in, never splitting a struct over two
  cycles.
- `codegen.Generate` and `codegen.NamesOf` (and `hollow-codegen`) refuse a
  schema with a name that holds a non-printable character, such as a line
  break: names are written into comments of the generated file, so such a
  name in a schema read from an untrusted blob could inject code.
- The module's `go` directive is `go 1.23.0` (it was `go 1.25.4`), the
  oldest Go version the code needs: Go 1.23 and every later release are
  supported, not only the two most recent ones. With Go 1.23, a `for range`
  loop over a generated API's iterators allocates its loop body; Go 1.24 and
  later allocate nothing.
- `read.TypeState.PopulatedOrdinals` returns a type's populated ordinals
  whatever its kind (Java's `getPopulatedOrdinals`), replacing a switch
  over `Object`, `List`, `Set` and `Map` that callers had to write.
- Package `hollowtest` is now the test helpers above; the fixture manifest
  reader it held is removed.

### Removed

- `blob.FilesystemAnnouncer`, `producer.AnnouncementFileName` and
  `producer.ReadAnnouncedVersion`, which duplicated the announcement file
  API. Use `producer.FilesystemAnnouncer` (or `blob.WriteAnnouncement`) to
  announce, `blob.AnnouncementFile` for the file name and
  `blob.ReadAnnouncement` (or `consumer.FilesystemAnnouncementWatcher`) to
  read it.
- `hollowtest.LoadManifest`, `Manifest`, `Fixture` and `Manifest.MustFind`.
- API nothing used, left over from earlier designs: `write.Engine.Clone`,
  `read.ReadDelta` (the schemas of a delta without applying it),
  `blob.OptionalPartVersion` (optional blob parts are not ported),
  `blob.ChecksumBytes`, `producer.ValidationStatus.Failed` (use `!Passed()`)
  and `api.Binder.TypeState`.
- `write.Engine.WriteDeltaFrom` and `WriteReverseDeltaTo`, which wrote a
  delta between two independently built engines. Only tests used them; a
  delta is written by one engine across cycles (`PrepareForNextCycle`,
  then `WriteDelta` or `WriteReverseDelta`), as Java does.
- `write.Option`, `write.WithTargetMaxTypeShardSize` and
  `write.WithTypeResharding`, which duplicated the engine's setters:
  `write.New()` takes no options; use `Engine.SetTargetMaxTypeShardSize`
  and `Engine.SetTypeResharding` (Java's `setTargetMaxTypeShardSize` and
  `allowTypeResharding`).

[Unreleased]: https://github.com/shadow-technologies/hollow-native/compare/go/v0.1.3...HEAD
[0.1.3]: https://github.com/shadow-technologies/hollow-native/compare/go/v0.1.2...go/v0.1.3
[0.1.2]: https://github.com/shadow-technologies/hollow-native/compare/go/v0.1.1...go/v0.1.2
[0.1.1]: https://github.com/shadow-technologies/hollow-native/compare/go/v0.1.0...go/v0.1.1
[0.1.0]: https://github.com/shadow-technologies/hollow-native/releases/tag/go/v0.1.0
