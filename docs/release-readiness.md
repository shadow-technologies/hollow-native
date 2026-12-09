# Go Hollow Release Readiness

This document tracks the current compatibility contract for the Go implementation
against the Java Hollow reference at `third_party/hollow-java`.

## Validated compatibility

- Java-produced schema binaries parse in Go.
- Go reads and writes object primitive fields including int, long, boolean,
  float, double, string, bytes, and references for covered object states.
- Go-produced object, list, set, and map snapshots are readable by Java.
- Go-produced object snapshots support one shard and power-of-two sharding.
- Go-produced list, set, and map snapshots support one shard and power-of-two
  sharding.
- Java-produced object, list, set, and map snapshots are readable by Go.
- Go-produced object deltas support append, modification, and removal semantics
  for one-shard object types and are readable by Java.
- Go-produced object deltas support append semantics for power-of-two sharded
  object types and are readable by Java.
- Go-produced reverse deltas support power-of-two sharded object types and are
  readable by Java.
- Go-produced list, set, and map deltas support append semantics for one-shard
  and power-of-two sharded collection types and are readable by Java.
- Go-produced list, set, and map deltas support removal semantics for one-shard
  and power-of-two sharded collection types and are readable by Java.
- Go-produced collection replacement transitions are Java-readable for one-shard
  and power-of-two sharded collection types when replacements follow Hollow
  collection identity semantics (object references move to newly added
  collection ordinals).
- Go applies supported object, list, set, and map deltas for one-shard and
  power-of-two sharded types.
- Go-produced reverse deltas are Java-readable for supported object, sharded
  object, and append/removal collection transitions.
- Go checksums match Java checksums for the covered object/string states.
- Go supports type filtering and logical object field filtering, including
  Java-style include/exclude recursive type-filter builder semantics over
  object/list/set/map schema descendants.
- Go consumer refresh supports configurable double-snapshot mode for forcing
  snapshot-based transitions instead of delta application.
- Go consumer refresh supports opt-in engine-longevity mode where delta
  application occurs on cloned state so prior engine views remain stable.
- Go consumer refresh falls back to snapshots when retrieved delta blobs are
  unreadable or otherwise fail delta application.
- Go consumer refresh supports configurable snapshot type-filter loading via
  Java-style type-filter rules on the consumer options.
- Go consumer refresh serializes concurrent refresh operations and no-ops when
  already at the requested version, with context cancellation support while
  waiting for refresh lock acquisition.
- Go consumer refresh supports a configurable max-deltas-before-snapshot
  threshold policy.
- Go consumer listeners include transition-detail hooks for blob-loaded,
  snapshot-applied, and delta-applied notifications, plus detailed refresh
  success callbacks that include the requested version.
- Go consumers can cache retrieved blobs locally and reuse cached snapshots.
- Go supports unique-key indexes (including nested reference paths and
  composite tuples), schema-aware primary-key indexes, direct field indexes,
  nested reference field indexes, collection/map-aware field-path traversal,
  and hash-style query/selection indexes.
- Go index lifecycles support Java-style reuse semantics via
  `ListenForDeltaUpdates` and `DetachFromDeltaUpdates` on primary-key,
  unique-key, and hash indexes so long-lived index instances can follow
  consumer snapshot/delta refreshes without manual rebuild calls.
- Go index inspection APIs include duplicate-key detection/reporting
  (`ContainsDuplicates`, `DuplicateKeys`), record-key extraction
  (`RecordKey`), and approximate heap-footprint estimates on
  primary-key/unique-key/hash index types.
- Go supports text and JSON read-state stringification plus object diff/history
  and reference traversal utilities for covered states.
- Go includes checksum, codegen, query, diff, and history CLI tools for covered
  snapshot inspection workflows, with `hollow-query` supporting field-equals,
  field-match (all types and type-scoped), primary-key, unique-key, and
  hash-style selection query modes.
- Go generated APIs include object primitive/reference/bytes accessors, typed
  list/set/map traversal helpers, typed map-entry key/value helpers, generated
  per-type ordinal/record iteration helpers, generated field-match/unique-key
  and primary-key field/index/finder helpers (including typed per-field match
  helpers), generated per-object data-accessor wrappers (including typed
  primary-key signatures when resolvable), generated per-type `TypeAPI`
  wrappers with ordinal-based typed reads, generated type-name constants,
  generated reference-chain scalar shortcut accessors, string-equality helper
  methods, and a generated dataset facade with configurable API naming,
  accessor-prefix, and boolean getter-ergonomics controls.
- Go applies a generated larger Java snapshot/delta chain and validates changed
  records by primary key against the follow-up Java snapshot.
- Go validates the public S3 `hollow-fakedata` chain by applying forward deltas
  from the first snapshot and reverse deltas back to baseline with structural
  state-signature parity checks at snapshot checkpoints.
- Go producer compaction cycles support Java-style candidate thresholds and
  publish compacted snapshots with remapped references while preserving logical
  record content for covered object/list/set/map states.
- Go producer snapshot cycles can also publish Java-compatible forward and
  reverse deltas between consecutive states when the publisher supports delta
  publication interfaces.
- Go producer supports configurable Java-style snapshot cadence via
  `WithNumStatesBetweenSnapshots`, including snapshot-only fallback behavior
  when cadence is configured against non-delta publishers.
- Go incremental producer add/modify/delete cycles are validated for snapshot
  publication plus forward/reverse delta publication through the same producer
  delta interfaces, including schema primary-key-driven single/composite key
  semantics, constructor-time primary-key field validation, explicit
  add-if-absent/modify operations, unchanged-cycle publish suppression, and
  record-based composite-key deletion.
- Go producer cycle options include listener callbacks and metrics hooks for
  cycle begin/success/failure events across snapshot and compaction publication
  paths.
- Go producer cycle state can be seeded from existing read snapshots via
  `RestoreFromReadState`, enabling delta publication continuity after restart.
- Go restore preserves object/string checksums and set/map physical bucket
  placement for covered restored snapshots.
- Go has fuzz regression targets for schema text/binary round trips and object
  snapshot round trips.

## Still unsupported

- Full Java tools/UI parity is not implemented.

## Release bar

Before a `v1` claim, the remaining unsupported items above must either be
implemented and Java-verified or explicitly excluded from the public compatibility
contract.
