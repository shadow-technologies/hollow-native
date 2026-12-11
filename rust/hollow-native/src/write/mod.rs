// SPDX-License-Identifier: Apache-2.0

//! Building Hollow data states and writing them as blobs: the producer side
//! of the format, below the [`producer`](crate::producer).
//!
//! A [`WriteState`] holds the records of the state being produced and of
//! the state produced before it, and writes a snapshot of the first and the
//! delta and reverse delta between the two. A
//! [`Producer`](crate::producer::Producer) drives one through its cycles;
//! this module is for code that manages blobs itself (tests, tools,
//! pipelines) and for the pieces producers hand out: the [`Writer`] records
//! are added through, the low-level [`ObjectRecord`] and type handles, and
//! [`Mutations`].
//!
//! Three parts are declared and documented here but built by later work,
//! and panic with `todo!()` until then: the object mapper's
//! [`Writer::add`] and [`WriteState::register`] (the typed layer of
//! [`crate::model`]), [`Mutations`] and [`WriteState::apply_mutations`]
//! (the incremental producer), and compaction
//! ([`WriteState::needs_compaction`], [`WriteState::compact`]).
//!
//! # Hollow concepts
//!
//! - A *state* is the complete data set at one version: for each type of the
//!   data model, the records it holds. A *cycle* produces the next state:
//!   every record of the new state is added again, and a record that is not
//!   added again is removed.
//! - Identical records are stored once and share an *ordinal*, which a
//!   record keeps from state to state for as long as it is added in each.
//!   Referenced records are added first, since a reference holds the
//!   referenced record's ordinal.
//! - Writing blobs: a snapshot holds a whole state; a delta turns the
//!   previous state into the new one, a reverse delta turns it back; a
//!   header holds a state's tags and schemas alone. Each state has a random
//!   *randomized tag*, which deltas name to apply to the right state.
//! - A type's records are split into *shards*, a power of two of them,
//!   which bounds the memory a consumer needs to apply a delta: pinned per
//!   type, or chosen from a target shard size.
//!
//! # A cycle
//!
//! ```text
//!  add records (&self, any threads) ──► write_snapshot / write_delta /
//!  write_reverse_delta / write_header (&mut self) ──► prepare_for_next_cycle
//!  (&mut self), or reset_to_last_prepare_for_next_cycle to discard
//! ```
//!
//! # Adding records from several threads
//!
//! Adding takes `&self`: a `WriteState` is shared by reference with as many
//! threads as there is work for, typically scoped threads, and each adds
//! through a [`Writer`] of its own ([`WriteState::writer`]), which owns its
//! encoding buffers and caches the types it resolved. Records are
//! deduplicated into dense ordinals by a concurrent ordinal map, so threads
//! adding to the same type proceed in parallel, and no add takes a global
//! lock or looks a type up by name per record. Types can be registered
//! while other threads add (the object mapper registers a Rust type's types
//! on first use).
//!
//! ```
//! use std::thread;
//!
//! use hollow_native::write::{Error, WriteState};
//!
//! # #[derive(Clone)] struct Movie;
//! # impl Movie { fn add(&self, _: &mut hollow_native::write::Writer<'_>) -> Result<(), Error> { Ok(()) } }
//! # fn movies() -> Vec<Movie> { Vec::new() }
//! let mut state = WriteState::new();
//! let movies = movies();
//! thread::scope(|scope| {
//!     let workers: Vec<_> = movies
//!         .chunks(movies.len().div_ceil(4).max(1))
//!         .map(|chunk| {
//!             let state = &state;
//!             scope.spawn(move || -> Result<(), Error> {
//!                 let mut writer = state.writer();
//!                 for movie in chunk {
//!                     movie.add(&mut writer)?; // writer.add(movie) for a mapped type
//!                 }
//!                 Ok(())
//!             })
//!         })
//!         .collect();
//!     workers.into_iter().try_for_each(|w| w.join().expect("worker panicked"))
//! })?;
//! let mut snapshot = Vec::new();
//! state.write_snapshot(&mut snapshot)?; // &mut: no writer can still be adding
//! # Ok::<(), Error>(())
//! ```
//!
//! Everything that must not overlap adds takes `&mut self` and therefore
//! waits, at compile time, for every writer to be dropped: writing blobs,
//! [`prepare_for_next_cycle`](WriteState::prepare_for_next_cycle),
//! [`reset_to_last_prepare_for_next_cycle`](WriteState::reset_to_last_prepare_for_next_cycle),
//! [`restore_from`](WriteState::restore_from),
//! [`apply_mutations`](WriteState::apply_mutations),
//! [`compact`](WriteState::compact) and the configuration setters. Go needs
//! a phase counter and two error values to detect adds that overlap a write;
//! here they cannot compile.
//!
//! From one thread, ordinals are assigned exactly as they would be without
//! concurrency; from several, in an order that depends on the interleaving,
//! which changes ordinals but never the data a state holds.
//!
//! # How adds run in parallel
//!
//! Each type keeps its records in an ordinal map (Java's
//! `ByteArrayOrdinalMap`) made of stripes chosen by a record's hash. A
//! stripe is a `Mutex` around everything it indexes: its hash table, the
//! arena pages its records are stored in and the ordinal of each, so an add
//! holds one stripe's lock for the probe and, for a new record, the copy of
//! its bytes; serialization and hashing happen before, in the writer's own
//! buffers. A map starts with one stripe, so that a small type or one
//! populated from a single thread costs what a plain hash table costs, and
//! splits into 32 the first time two threads meet on it. Ordinals come from
//! an atomic counter, or from the free ordinals of removed records,
//! smallest first; an ordinal is taken only under the lock of the stripe
//! that stores the record, so it is always used and ordinals stay dense
//! however adds interleave. The ordinals a cycle populates are marked in a
//! bit set whose words never move, so marking takes no lock.
//!
//! Nothing reads a record by its ordinal while records are added. When the
//! cycle's first blob is written, which takes `&mut WriteState`, each type's
//! map is frozen into an index of its records by ordinal, which every blob
//! of the cycle reads; [`prepare_for_next_cycle`](WriteState::prepare_for_next_cycle)
//! rebuilds the map from the records the next cycle keeps. None of this
//! needs `unsafe`: the borrow checker separates the phases, and locks and
//! atomics the threads within one.
//!
//! Writing a blob encodes each shard of each type into a buffer of its own,
//! from several threads (as many as the machine has cores), and writes the
//! buffers in order: the bytes do not depend on the number of threads.
//!
//! # Null sentinels
//!
//! Hollow reserves the minimum `int` and `long` values as null and has a
//! null bit pattern for `float` and `double`. The low-level setters follow
//! Java's `HollowObjectWriteRecord`: `i32::MIN` and `i64::MIN` set a field
//! to null, and NaN is stored as Java's canonical NaN, a value. The object
//! mapper ([`Writer::add`]) refuses `i32::MIN` and `i64::MIN` instead; see
//! [`ObjectRecord`] and [`crate::model`].
//!
//! # Limits
//!
//! A type holds at most 2^29 records (Hollow's 29-bit ordinals): adding a
//! new record to a full type fails with [`Error::TooManyRecords`] and
//! stores nothing. Java's partitioned ordinal map, which lifts the limit, is
//! not ported; producers write the header tag
//! `hollow.partitioned.ordinal.map` as `false`.
//!
//! # Coming from Java
//!
//! | Java | Rust |
//! | --- | --- |
//! | `HollowWriteStateEngine` | [`WriteState`] |
//! | `HollowBlobWriter.writeSnapshot`, `writeDelta`, `writeReverseDelta`, `writeHeader` | [`WriteState::write_snapshot`], [`write_delta`](WriteState::write_delta), [`write_reverse_delta`](WriteState::write_reverse_delta), [`write_header`](WriteState::write_header) |
//! | `prepareForNextCycle`, `resetToLastPrepareForNextCycle`, `hasChangedSinceLastCycle` | the methods of the same names |
//! | `addAllObjectsFromPreviousCycle`, `addOrdinalFromPreviousCycle`, `removeOrdinalFromThisCycle` | the methods of the same names |
//! | `restoreFrom(readEngine)`, `HollowWriteStateCreator.recreateAndPopulateUsingReadEngine` | [`WriteState::restore_from`], [`WriteState::restored_from`] |
//! | `setTargetMaxTypeShardSize`, `allowTypeResharding`, `@HollowShardLargeType`, `numShards` | [`WriteState::set_target_max_type_shard_size`], [`set_type_resharding`](WriteState::set_type_resharding), [`add_type_with_shards`](WriteState::add_type_with_shards) |
//! | `addHeaderTag`, `getHeaderTags` | [`WriteState::set_header_tag`], [`header_tags`](WriteState::header_tags) |
//! | `addTypeState`, `HollowWriteStateCreator.createWithSchemas` | [`WriteState::add_type`] |
//! | `HollowObjectMapper.add`, `initializeTypeState` | [`Writer::add`], [`WriteState::register`] |
//! | `HollowObjectWriteRecord` | [`ObjectRecord`] from [`Writer::object`] |
//! | `HollowList/Set/MapWriteRecord` | [`Writer::add_list`], [`add_set`](Writer::add_set), [`add_map`](Writer::add_map) with ordinals |
//! | `HollowIncrementalCyclePopulator`, `RecordPrimaryKey` | [`Mutations`], [`WriteState::apply_mutations`], keys as [`read::Key`](crate::read::Key) |
//! | `FlatRecord`, `FlatRecordWriter` | internal: [`Mutations::add_or_modify_with`] builds one through a [`Writer`] |
//! | `HollowCompactor`, `CompactionConfig` | [`WriteState::compact`], [`CompactionConfig`] |
//!
//! There is no separate blob writer: the state writes its own blobs. There
//! are no ghost records, no partitioned ordinal map, and no hash code
//! finder (deprecated in Java).

mod blob;
mod compact;
mod error;
mod flat;
mod hash_key;
mod mutations;
mod ordinal_map;
mod plan;
mod populated;
mod record;
mod restore;
mod state;
mod traverse;
mod types;
mod writer;

pub use error::Error;
pub use mutations::Mutations;
pub use state::{CompactionConfig, WriteState};
pub use writer::{ListType, MapType, ObjectRecord, ObjectType, SetType, Writer};

/// The identifier of a record within its type, as in [`crate::read`]: a
/// write state assigns them, and references and collections hold them.
pub use crate::read::Ordinal;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod send_sync {
    use super::*;

    /// The state is shared between adding threads; writers move between
    /// threads but are not shared; handles and mutations are shared.
    #[test]
    fn types_are_send_and_sync() {
        fn shared<T: Send + Sync>() {}
        fn sent<T: Send>() {}
        shared::<WriteState>();
        shared::<ObjectType>();
        shared::<ListType>();
        shared::<SetType>();
        shared::<MapType>();
        shared::<Mutations>();
        shared::<Error>();
        sent::<Writer<'static>>();
    }
}
