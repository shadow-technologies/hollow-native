// SPDX-License-Identifier: Apache-2.0

//! The write state: types, records of this cycle and the previous one,
//! header tags, configuration and the cycle-level operations.

use std::collections::BTreeMap;
use std::fmt;
use std::io::Write;

use super::{Error, ListType, MapType, Mutations, ObjectType, Ordinal, SetType, Writer};
use crate::model::HollowType;
use crate::read::ReadState;
use crate::schema::Schema;

/// The data state a producer builds, cycle after cycle: Java's
/// `HollowWriteStateEngine` together with its `HollowBlobWriter`.
///
/// A write state holds the records of the state being produced (*this
/// cycle*) and of the state produced before (*the previous cycle*), and
/// writes a snapshot of the first and the delta and reverse delta between
/// the two. See the [module documentation](super) for the cycle and for
/// how adds and cycle-level operations share it between threads.
///
/// # Adding (`&self`)
///
/// Every method that adds or carries over records, registers types or
/// reads what was added takes `&self` and may run on any number of threads
/// at once; records are added through a [`Writer`] per thread
/// ([`writer`](WriteState::writer)). Identical records are stored once and
/// share an ordinal, a record keeps the ordinal it had in the previous
/// cycle, and the ordinals of removed records are reused only from the
/// cycle after they were removed. The data a state holds never depends on
/// the order records are added in; from one thread, its ordinals do not
/// either.
///
/// # Cycle-level operations (`&mut self`)
///
/// Writing blobs, ending or discarding a cycle, restoring, compacting and
/// applying mutations take `&mut self`, so the borrow checker rules out what
/// Java and Go detect at run time: an add that overlaps them. A writer
/// borrows the state, so every writer is dropped before one of them runs.
///
/// Writing a cycle's first blob closes the cycle to records: an add after
/// it, before [`prepare_for_next_cycle`](WriteState::prepare_for_next_cycle),
/// fails with [`Error::CycleWritten`], as in Java, so that the snapshot and
/// the deltas of one cycle always describe the same state.
///
/// # Example
///
/// ```no_run
/// use hollow_native::schema;
/// use hollow_native::write::WriteState;
///
/// let state = WriteState::new();
/// for s in schema::parse_all("Actor @PrimaryKey(id) { long id; string name; }")? {
///     state.add_type(s)?;
/// }
/// let actor = state.object_type("Actor")?;
/// let (id, name) = (actor.field_index("id").unwrap(), actor.field_index("name").unwrap());
/// let mut writer = state.writer();
/// let mut record = writer.object(&actor);
/// record.set_long(id, 1).set_str(name, "Keanu Reeves");
/// let ordinal = record.add()?;
/// # let _ = ordinal;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct WriteState {
    inner: StateInner,
}

/// The type registry (shared with writers and mutations through an `Arc`),
/// the type states with their concurrent ordinal maps, the header tags, the
/// randomized tags, the configuration and the cycle's phase. Designed by
/// the implementation.
struct StateInner {}

impl WriteState {
    /// An empty write state: no types, no records, no previous state, every
    /// type in one shard until a target shard size is set (Java's `new
    /// HollowWriteStateEngine()`). A [`Producer`](crate::producer::Producer)
    /// creates its own, with Java's 16 MiB target.
    pub fn new() -> WriteState {
        todo!()
    }

    /// A write state holding `state` as its previous state, with every type
    /// of `state` registered with its schema and shard count: Go's
    /// `RestoreFromRead`. The next cycle continues `state`'s delta chain;
    /// see [`restore_from`](WriteState::restore_from).
    ///
    /// # Errors
    ///
    /// As [`restore_from`](WriteState::restore_from).
    pub fn restored_from(state: &ReadState) -> Result<WriteState, Error> {
        todo!()
    }

    // ---------------------------------------------------------------- //
    // Configuration

    /// Sets the size, in bytes, each shard of a type should stay under
    /// (Java's `setTargetMaxTypeShardSize`): a type whose shard count is
    /// not pinned gets the smallest power of two of shards that keeps each
    /// under it, chosen when the type is first written and kept for the
    /// rest of the delta chain (unless [resharding](WriteState::set_type_resharding)
    /// is allowed). The default is no target: one shard per type. `0` is
    /// ignored.
    pub fn set_target_max_type_shard_size(&mut self, bytes: u64) {
        todo!()
    }

    /// The target shard size, `None` when none is set (see
    /// [`set_target_max_type_shard_size`](WriteState::set_target_max_type_shard_size)).
    pub fn target_max_type_shard_size(&self) -> Option<u64> {
        todo!()
    }

    /// Allows each cycle to double or halve a type's shard count, one step
    /// per cycle, to keep its shards near the target size (Java's
    /// `allowTypeResharding`, experimental there as here). Pinned counts are
    /// resharded too, as in Java. The snapshot and delta of a cycle that
    /// reshards use the new count and the reverse delta the old one, and the
    /// state's header tag `hollow.type.resharding.invoked` records the
    /// change. Consumers must support resharded deltas; a producer requires
    /// its integrity check with resharding.
    pub fn set_type_resharding(&mut self, allow: bool) {
        todo!()
    }

    /// Whether resharding is allowed.
    pub fn type_resharding(&self) -> bool {
        todo!()
    }

    // ---------------------------------------------------------------- //
    // Types

    /// Registers a type whose shard count the state chooses (Java's
    /// `addTypeState`, `HollowWriteStateCreator.createWithSchemas`).
    /// Registering a type again with an equal schema does nothing; types
    /// may be registered in any order, before or after the types they refer
    /// to, and while other threads add records.
    ///
    /// # Errors
    ///
    /// [`Error::SchemaConflict`] when a type of that name is registered with
    /// another schema.
    pub fn add_type(&self, schema: Schema) -> Result<(), Error> {
        todo!()
    }

    /// Registers a type with a pinned shard count (Java's
    /// `@HollowShardLargeType`, and a type state created with `numShards`),
    /// which must be a positive power of two. Registering a type again with
    /// an equal schema and count does nothing.
    ///
    /// # Errors
    ///
    /// As [`add_type`](WriteState::add_type), and [`Error::ShardCount`] for
    /// a count that is not a power of two or differs from the registered
    /// type's.
    pub fn add_type_with_shards(&self, schema: Schema, shards: u32) -> Result<(), Error> {
        todo!()
    }

    /// Registers the types a Rust type maps to, with the shard counts its
    /// mapping pins (Java's `HollowObjectMapper.initializeTypeState`), as
    /// the first [`Writer::add`] of the type would. See [`crate::model`].
    ///
    /// # Errors
    ///
    /// [`Error::Mapping`] when the type's mapping is not valid, and the
    /// errors of [`add_type_with_shards`](WriteState::add_type_with_shards)
    /// when it conflicts with registered types.
    pub fn register<T: HollowType>(&self) -> Result<(), Error> {
        todo!()
    }

    /// The registered schemas, in registration order (Java's
    /// `getSchemas`).
    pub fn schemas(&self) -> Vec<Schema> {
        todo!()
    }

    /// The schema registered under `type_name`, if any (Java's
    /// `getSchema`).
    pub fn schema(&self, type_name: &str) -> Option<Schema> {
        todo!()
    }

    /// The shard count of a type: its pinned count, or the count chosen when
    /// it was first written; `None` for an unknown type or one not chosen
    /// yet.
    pub fn shard_count(&self, type_name: &str) -> Option<u32> {
        todo!()
    }

    /// The handle of the object type `type_name`, through which a
    /// [`Writer`] adds its records by field position. Look a type up once
    /// and keep the handle: it is cheap to clone, `Send + Sync`, and valid
    /// for the life of this state.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownType`], or [`Error::WrongKind`] for a type of another
    /// kind.
    pub fn object_type(&self, type_name: &str) -> Result<ObjectType, Error> {
        todo!()
    }

    /// The handle of the list type `type_name`, as
    /// [`object_type`](WriteState::object_type).
    ///
    /// # Errors
    ///
    /// As [`object_type`](WriteState::object_type).
    pub fn list_type(&self, type_name: &str) -> Result<ListType, Error> {
        todo!()
    }

    /// The handle of the set type `type_name`, as
    /// [`object_type`](WriteState::object_type).
    ///
    /// # Errors
    ///
    /// As [`object_type`](WriteState::object_type).
    pub fn set_type(&self, type_name: &str) -> Result<SetType, Error> {
        todo!()
    }

    /// The handle of the map type `type_name`, as
    /// [`object_type`](WriteState::object_type).
    ///
    /// # Errors
    ///
    /// As [`object_type`](WriteState::object_type).
    pub fn map_type(&self, type_name: &str) -> Result<MapType, Error> {
        todo!()
    }

    // ---------------------------------------------------------------- //
    // Adding

    /// A writer that adds records to this cycle from the calling thread.
    /// Each thread that adds takes its own: a writer owns the scratch
    /// buffers records are encoded in and caches what it resolved, so that
    /// adds share nothing but the state's concurrent ordinal maps. Creating
    /// one is cheap; keep it for many records.
    pub fn writer(&self) -> Writer<'_> {
        todo!()
    }

    /// Empty mutations of this state's previous state, which
    /// [`apply_mutations`](WriteState::apply_mutations) applies: the
    /// changes of an incremental cycle, keyed by primary key.
    pub fn mutations(&self) -> Mutations {
        todo!()
    }

    /// The number of records of `type_name` in this cycle so far, `None`
    /// for an unknown type. Adds on other threads may change it as it is
    /// read.
    pub fn populated_count(&self, type_name: &str) -> Option<usize> {
        todo!()
    }

    /// Adds every record of the previous cycle to this one, each keeping
    /// its ordinal (Java's `addAllObjectsFromPreviousCycle`): the start of
    /// a cycle that changes the previous state rather than adding a whole
    /// one.
    ///
    /// # Errors
    ///
    /// [`Error::CycleWritten`] after the cycle's first blob was written.
    pub fn add_all_objects_from_previous_cycle(&self) -> Result<(), Error> {
        todo!()
    }

    /// Adds the record a type held at `ordinal` in the previous cycle to
    /// this one, keeping its ordinal (Java's `addOrdinalFromPreviousCycle`);
    /// an ordinal that held no record adds nothing. The records it refers to
    /// are not added with it.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownType`], [`Error::CycleWritten`].
    pub fn add_ordinal_from_previous_cycle(
        &self,
        type_name: &str,
        ordinal: Ordinal,
    ) -> Result<(), Error> {
        todo!()
    }

    /// Removes the record at `ordinal` from this cycle (Java's
    /// `removeOrdinalFromThisCycle`); an ordinal that holds no record is
    /// left alone. The records it refers to stay.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownType`], [`Error::CycleWritten`].
    pub fn remove_ordinal_from_this_cycle(
        &self,
        type_name: &str,
        ordinal: Ordinal,
    ) -> Result<(), Error> {
        todo!()
    }

    // ---------------------------------------------------------------- //
    // Header tags

    /// Sets a header tag of this cycle's state (Java's `addHeaderTag`):
    /// written into the header of every blob of the state, and read by
    /// consumers with [`ReadState::header_tags`]. Tags are kept from cycle
    /// to cycle until removed.
    pub fn set_header_tag(&self, name: impl Into<String>, value: impl Into<String>) {
        todo!()
    }

    /// Removes a header tag, returning its value.
    pub fn remove_header_tag(&self, name: &str) -> Option<String> {
        todo!()
    }

    /// The header tags of this cycle's state, by name (Java's
    /// `getHeaderTags`).
    pub fn header_tags(&self) -> BTreeMap<String, String> {
        todo!()
    }

    // ---------------------------------------------------------------- //
    // The cycle

    /// Whether this cycle's state holds other records than the previous
    /// one, in any type (Java's `hasChangedSinceLastCycle`). A producer
    /// publishes nothing for a cycle that did not change.
    pub fn has_changed_since_last_cycle(&mut self) -> bool {
        todo!()
    }

    /// Writes this cycle's state as a snapshot blob (Java's
    /// `HollowBlobWriter.writeSnapshot`). The first blob a cycle writes
    /// closes it to records (see [`WriteState`]) and fixes the shard counts
    /// still to be chosen.
    ///
    /// The output is not buffered by this method: give it a buffered or
    /// in-memory writer. The same state always gives the same bytes.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownType`] when a registered type refers to a type that
    /// is not registered, and [`Error::Io`] when `out` fails; either way the
    /// state is unchanged and the write can be retried.
    pub fn write_snapshot<W: Write>(&mut self, out: W) -> Result<(), Error> {
        todo!()
    }

    /// Writes the delta from the previous cycle's state to this one (Java's
    /// `writeDelta`). With no previous state it holds every record, as
    /// Java's does.
    ///
    /// # Errors
    ///
    /// As [`write_snapshot`](WriteState::write_snapshot).
    pub fn write_delta<W: Write>(&mut self, out: W) -> Result<(), Error> {
        todo!()
    }

    /// Writes the reverse delta, from this cycle's state back to the
    /// previous one (Java's `writeReverseDelta`).
    ///
    /// # Errors
    ///
    /// As [`write_snapshot`](WriteState::write_snapshot).
    pub fn write_reverse_delta<W: Write>(&mut self, out: W) -> Result<(), Error> {
        todo!()
    }

    /// Writes the header of this cycle's state alone: its tags and schemas,
    /// without records (Java's `writeHeader`, the producer's header blob).
    ///
    /// # Errors
    ///
    /// As [`write_snapshot`](WriteState::write_snapshot).
    pub fn write_header<W: Write>(&mut self, out: W) -> Result<(), Error> {
        todo!()
    }

    /// Ends a cycle whose blobs were written: this cycle's state becomes the
    /// previous state, the records it does not hold are dropped and their
    /// ordinals freed for the cycle after next, and the state accepts the
    /// next cycle's records (Java's `prepareForNextCycle`). Does nothing
    /// when no blob was written since the last call.
    pub fn prepare_for_next_cycle(&mut self) {
        todo!()
    }

    /// Discards everything added since the last
    /// [`prepare_for_next_cycle`](WriteState::prepare_for_next_cycle),
    /// returning to the previous state with no record added (Java's
    /// `resetToLastPrepareForNextCycle`): how a producer rolls back a cycle
    /// that failed or did not change anything.
    pub fn reset_to_last_prepare_for_next_cycle(&mut self) {
        todo!()
    }

    /// Seeds a state that holds no records with `state` as its previous
    /// state (Java's `restoreFrom`), so that the next cycle writes a delta
    /// from it: every record keeps its ordinal, holes included, and new
    /// records fill the holes first.
    ///
    /// Only registered types are restored; types `state` has and this one
    /// does not are ignored. An object type whose registered schema differs
    /// from `state`'s is restored field by field, by name. A pinned shard
    /// count must equal `state`'s.
    ///
    /// # Errors
    ///
    /// [`Error::PriorState`] when this state holds records or wrote a blob,
    /// [`Error::ShardCount`] for a pinned count that differs from `state`'s.
    pub fn restore_from(&mut self, state: &ReadState) -> Result<(), Error> {
        todo!()
    }

    /// Populates this cycle incrementally (Java's
    /// `HollowIncrementalCyclePopulator`): every record of the previous
    /// cycle is carried over; the records whose keys `mutations` names are
    /// removed together with every record that only they referenced; then
    /// the added and modified records are added, in the order their keys
    /// were first changed, so that ordinals do not depend on scheduling.
    ///
    /// `prior` is the read state of the previous cycle (the state the last
    /// cycle published, or the one this state was restored from), through
    /// which the records only the removed ones referenced are found when the
    /// data model changed since it was written; `None` traverses this
    /// state's own previous records, which is equivalent when the data model
    /// did not change.
    ///
    /// Call it at the start of a cycle, instead of adding the whole state.
    ///
    /// # Errors
    ///
    /// [`Error::ForeignHandle`] for mutations of another state,
    /// [`Error::PriorState`] for a `prior` that does not hold the previous
    /// state, [`Error::CycleWritten`].
    pub fn apply_mutations(
        &mut self,
        mutations: Mutations,
        prior: Option<&ReadState>,
    ) -> Result<(), Error> {
        todo!()
    }

    /// Whether a type of the previous state is a compaction candidate a
    /// cycle can make progress on (Java's `HollowCompactor.needsCompaction`);
    /// `prior` is the previous state's read state.
    pub fn needs_compaction(&self, prior: &ReadState, config: &CompactionConfig) -> bool {
        todo!()
    }

    /// Populates this cycle with the previous state compacted (Java's
    /// `HollowCompactor.compact`): the same data, with the records of
    /// candidate types moved from their highest ordinals into the lowest
    /// holes, and the records that refer to a moved record, directly or
    /// not, rewritten (and so moved too). Returns whether anything moved.
    /// Write and publish the cycle as usual afterwards; the delta carries
    /// the relocation. A compaction may need several cycles to converge.
    ///
    /// Call it at the start of a cycle, instead of adding records, with
    /// `prior` the read state of the previous state.
    ///
    /// # Errors
    ///
    /// [`Error::PriorState`] when `prior` does not hold the previous state
    /// or records were added in this cycle, [`Error::CycleWritten`].
    pub fn compact(&mut self, prior: &ReadState, config: &CompactionConfig) -> Result<bool, Error> {
        todo!()
    }
}

impl Default for WriteState {
    /// [`WriteState::new`].
    fn default() -> WriteState {
        WriteState::new()
    }
}

impl fmt::Debug for WriteState {
    /// A summary: each type's name, kind, record count and shard count, and
    /// the cycle's phase. Records are not printed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// When a type is compacted ([`WriteState::compact`]): Java's
/// `HollowCompactor.CompactionConfig`.
///
/// A type is a candidate when the fixed-length bytes its ordinal holes cost
/// exceed [`min_candidate_hole_cost_in_bytes`](CompactionConfig::min_candidate_hole_cost_in_bytes)
/// and the holes make up more than
/// [`min_candidate_hole_percentage`](CompactionConfig::min_candidate_hole_percentage)
/// percent of its ordinals. The default makes every type with a hole a
/// candidate and compacts every candidate at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct CompactionConfig {
    /// The cost, in bytes of fixed-length data, a type's holes must exceed.
    pub min_candidate_hole_cost_in_bytes: u64,
    /// The percentage of a type's ordinals its holes must exceed.
    pub min_candidate_hole_percentage: u32,
    /// Caps the approximate size of a compaction's delta: each compaction
    /// then moves only as many records of the type with the costliest holes
    /// as fit, and compaction converges over several cycles (Go's
    /// `ApproxDeltaBytesPerCycle`). `None` compacts every candidate at once.
    pub approx_delta_bytes_per_cycle: Option<u64>,
}

impl CompactionConfig {
    /// Java's `new CompactionConfig(minCandidateHoleCostInBytes,
    /// minCandidateHolePercentage)`, with no cap on the delta.
    pub fn new(min_candidate_hole_cost_in_bytes: u64, min_candidate_hole_percentage: u32) -> Self {
        CompactionConfig {
            min_candidate_hole_cost_in_bytes,
            min_candidate_hole_percentage,
            approx_delta_bytes_per_cycle: None,
        }
    }
}
