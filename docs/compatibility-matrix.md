# Hollow Go Compatibility Matrix

Status values:

- `planned`: API or behavior is identified but not implemented.
- `in-progress`: implementation or test evidence exists but coverage is partial.
- `validated`: Java-to-Go and Go-to-Java parity tests cover the behavior.
- `deferred`: intentionally outside the current Go-native scope.

## Foundation

| Java area | Reference paths | Go target | Priority | Status | Required evidence |
| --- | --- | --- | --- | --- | --- |
| Public API markers | `hollow/src/main/java/com/netflix/hollow/PublicApi.java`, `PublicSpi.java` | `docs/reference-baseline.md`, `docs/release-readiness.md` | P0 | validated | Java baseline commit and compatibility contract are documented. |
| Consumer facade | `hollow/src/main/java/com/netflix/hollow/api/consumer/HollowConsumer.java` | `go/consumer` | P0 | validated | Snapshot/delta refresh, snapshot fallback when delta application fails, configurable double-snapshot refresh mode, configurable consumer-level type filter (`WithTypeFilter`) loaded through snapshot refreshes, opt-in engine-longevity refresh mode (delta applies to cloned state), async refresh, listener/metrics hooks, detailed transition listeners (`BlobLoaded`, snapshot-applied, delta-applied), detailed refresh-success callbacks carrying requested version, filesystem retrieval, and cached retrieval are tested. |
| Type filtering | `hollow/src/main/java/com/netflix/hollow/core/read/filter/TypeFilter.java` | `go/read` | P1 | validated | Type and logical object field filtering are tested, including Java-style include/exclude builder rules, recursive include/exclude traversal across object/list/set/map descendants, and field-recursive includes resolved against schema graphs. |
| Test consumer SPI | `hollow-test/src/main/java/com/netflix/hollow/test/consumer/TestHollowConsumer.java` | `go/hollowtest` | P1 | validated | Fixture manifest helpers and in-memory test patterns are implemented. |

## Core format

| Java area | Reference paths | Go target | Priority | Status | Required evidence |
| --- | --- | --- | --- | --- | --- |
| Schema model | `hollow/src/main/java/com/netflix/hollow/core/schema` | `go/schema` | P0 | validated | Binary/text schema round trips and Java schema fixtures are tested. |
| VarInt/VLong encoding | `hollow/src/main/java/com/netflix/hollow/core/memory/encoding/VarInt.java` | `go/internal/encoding` | P0 | validated | Boundary-value byte tests cover Java-compatible encodings. |
| Java data stream UTF | Java `DataInput.readUTF` / `DataOutput.writeUTF` use sites | `go/internal/javadata` | P0 | validated | Modified UTF-8 round trips for ASCII, NUL, Latin, and surrogate pairs are tested. |
| Blob headers | `HollowBlobHeader.java`, `HollowBlobHeaderReader.java`, `HollowBlobHeaderWriter.java` | `go/blob` | P0 | validated | Java snapshot/delta headers parse with tags, schemas, and transition tags. |
| Snapshot payloads | `core/read/engine/*TypeDataElements.java`, `core/write/*` | `go/read`, `go/write` | P0 | validated | Java-to-Go and Go-to-Java object/list/set/map snapshots are tested, including sharded snapshots. |
| Delta payloads | `*DeltaApplicator.java`, `GapEncodedVariableLengthIntegerReader.java` | `go/read`, `go/write` | P0 | validated | Object append/modify/remove, sharded object append/reverse, collection append/remove, sharded collection append/remove, and collection replacement transitions via object-reference moves to newly added collection ordinals are Java-verified, and Go read-state delta application is validated over the public S3 `hollow-fakedata` chain. |
| Checksums | `tools/checksum/HollowChecksum.java`, `HashCodes.java` | `go/checksum` | P1 | validated | Java checksum output matches covered object/string states, generated random object snapshots, and restored set/map physical bucket layouts. |

## SDK behavior

| Java area | Reference paths | Go target | Priority | Status | Required evidence |
| --- | --- | --- | --- | --- | --- |
| Producer cycle | `hollow/src/main/java/com/netflix/hollow/api/producer` | `go/producer` | P0 | validated | Populate, validate, publish, announce, validation rollback, cycle listener callbacks, cycle metrics hooks (snapshot and compaction publication cycles), restore-from-read-state seeding (`RestoreFromReadState`), optional forward/reverse delta publication across consecutive cycles, configurable snapshot cadence (`WithNumStatesBetweenSnapshots`, Java-style states-between-snapshots behavior), snapshot-only publisher fallback behavior when cadence is configured, and threshold-based compaction-cycle publication with logical no-record-change semantics are tested. |
| Consumer refresh | `hollow/src/main/java/com/netflix/hollow/api/client`, `api/consumer` | `go/consumer` | P0 | validated | Snapshot/delta refresh with snapshot fallback on delta-application failure, serialized concurrent refreshes with context-aware lock cancellation, no-op refresh when already at requested version, configurable double-snapshot refresh mode, configurable max-deltas-before-snapshot policy, configurable engine-longevity mode for delta transitions, configurable snapshot-based type-filter refresh mode, announcement watcher, async refresh, listener/metrics callbacks, transition listeners for blob and transition-type events, filesystem retrieval, and cached retrieval are tested. |
| Restore | `core/write/restore`, producer restore docs | `go/write` | P0 | validated | Object/string restore preserves checksum and set/map restore preserves exact physical bucket placement. |
| Incremental producer | `api/producer/Incremental*` | `go/producer` | P1 | validated | Primary-key add/modify/delete facade is tested through producer cycles, including schema-driven single/composite primary-key keying, constructor-time key-field validation, explicit add-if-absent and modify operations, no-op unchanged-cycle suppression (skip publish when staged records are unchanged), composite-key deletion by key tuple and by record, and optional forward/reverse delta publication when the publisher supports delta interfaces. |
| Generated API/codegen | `hollow/src/main/java/com/netflix/hollow/api/codegen`, generated `api/objects` delegates | `go/codegen`, `go/cmd/hollow-codegen` | P1 | validated | Generated APIs include object primitive/reference/bytes accessors, typed reference/list/set/map helpers, typed map-entry key/value helpers, dataset facade generation, per-type ordinal/record iteration helpers, generated field-match/unique-key and primary-key field/index/finder helpers (including typed per-field match helpers), generated per-object data-accessor wrappers with typed primary-key signatures when resolvable, generated per-type `TypeAPI` wrappers with ordinal-based typed reads, generated type-name constants, generated reference-chain scalar shortcut accessors, string-equality helper methods, and configurable facade/accessor naming plus boolean getter ergonomics via CLI/unit tests. |
| Indexes | `core/index`, `api/objects`, generated index tests | `go/index` | P1 | validated | Schema-aware primary-key indexes (`NewPrimaryKey`), unique-key indexes (including nested reference field paths and composite key tuples), direct field indexes, nested reference field indexes, collection/map-aware field-path resolution (`element`, `key`, `value` traversal), and hash-style query/selection indexes (including list/map path traversal and multi-value key combinations) are tested over Java fixtures and focused synthetic datasets; lifecycle hooks (`ListenForDeltaUpdates` / `DetachFromDeltaUpdates`) keep primary-key, unique-key, and hash indexes refreshed on consumer snapshot/delta transitions by default, and duplicate-key detection/reporting (`ContainsDuplicates`, `DuplicateKeys`), record-key extraction (`RecordKey`), and heap-footprint estimation are available on primary/unique/hash index APIs. |
| Diff/history/query tools | `hollow/src/main/java/com/netflix/hollow/tools` | `go/checksum`, `go/diff`, `go/history`, `go/stringifier`, `go/cmd` | P2 | validated | Checksum, object diff, object history, stringifier, query helpers (field/field-match/primary-key/unique/hash selection), and checksum/query/diff/history/codegen CLIs are tested, including `hollow-query` field-equals, field-match (all-types and type-scoped), primary-key, unique-key, and hash-selection modes. Java server/UI modules remain deferred in the dedicated deferred-modules section. |

## Deferred Java modules

| Java module | Go stance |
| --- | --- |
| `hollow-diff-ui`, `hollow-explorer-ui`, `hollow-ui-tools` | Defer until Go operational workflows require servers or UIs. |
| `hollow-jsonadapter`, `hollow-protoadapter`, `hollow-zenoadapter` | Treat as optional adapters after the core Go writer is stable. |
| `hollow-perf` | Use as a reference workload source; do not port wholesale initially. |
| `hollow-fakedata` | Consume the public S3 fake-data corpus in CI for delta-chain compatibility checks; do not port the Java generator module wholesale. |
