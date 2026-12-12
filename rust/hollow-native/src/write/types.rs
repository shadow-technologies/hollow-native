// SPDX-License-Identifier: Apache-2.0

//! The registered types of a write state: each type's state (Java's
//! `HollowTypeWriteState`) and the append-only table they are kept in.
//!
//! Types are registered while other threads add records, and an add must
//! reach its type's ordinal map without a lock or a lookup by name. The
//! table therefore never moves a type: its slots are `OnceLock`s in
//! segments that double in size, each allocated once. A writer holding
//! `&'a WriteState` reads a type as `&'a TypeState`, valid for as long as
//! it can add; the cycle-level operations, which take `&mut WriteState`,
//! reach every type mutably through `OnceLock::get_mut`, without locking
//! anything. A type handle carries only the immutable [`TypeInfo`].

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use super::ordinal_map::{Frozen, Full, OrdinalMap};
use super::plan::Plan;
use super::populated::Populated;
use super::record::{self, Kind};
use super::restore::Restored;
use crate::packed::bitset::BitSet;
use crate::schema::Schema;

/// What never changes about a registered type, shared with its handles.
pub(super) struct TypeInfo {
    /// The write state's identity, which handles are checked against.
    pub(super) state_id: u64,
    /// The type's place in the table, in registration order.
    pub(super) index: usize,
    pub(super) schema: Schema,
    /// The kinds of an object type's fields; empty for other kinds.
    pub(super) kinds: Box<[Kind]>,
}

impl TypeInfo {
    pub(super) fn new(state_id: u64, index: usize, schema: Schema) -> TypeInfo {
        let kinds = match &schema {
            Schema::Object(o) => record::kinds(o),
            _ => Box::default(),
        };
        TypeInfo {
            state_id,
            index,
            schema,
            kinds,
        }
    }

    pub(super) fn name(&self) -> &str {
        self.schema.name()
    }
}

/// One type's records and settings.
pub(super) struct TypeState {
    pub(super) info: Arc<TypeInfo>,
    /// Every record of this cycle and the previous one, while records are
    /// added; empty while the cycle is frozen.
    pub(super) map: OrdinalMap,
    /// The ordinals this cycle populates.
    pub(super) current: Populated,
    /// The ordinals the previous cycle populated. Changed only through
    /// `&mut`.
    pub(super) previous: BitSet,
    /// The records, once the cycle's first blob was written.
    pub(super) frozen: Option<Frozen>,
    /// This cycle's populated ordinals, as of its first blob.
    pub(super) current_set: BitSet,
    /// The write plans of the cycle's snapshot and delta, and of its
    /// reverse delta, once the first blob was written.
    pub(super) plan: Option<Plan>,
    pub(super) rev_plan: Option<Plan>,
    /// Whether the shard count was given at registration.
    pub(super) pinned: AtomicBool,
    /// The shard count of the state being produced; 0 until chosen. Set by
    /// registration (`&self`) or by the cycle-level operations.
    pub(super) num_shards: AtomicU32,
    /// The shard count the last `prepare_for_next_cycle` left, which a reset
    /// returns to.
    pub(super) reset_num_shards: AtomicU32,
    /// The shard count of the previous state, which the reverse delta is
    /// written with; 0 until a blob was written. It keeps its value until
    /// the next write, as Java's `revNumShards` does, so the cycle after a
    /// reshard counts as changed.
    pub(super) rev_num_shards: u32,
    /// Set from a restore under a schema with fields the read state lacks
    /// until the next cycle (see [`super::restore`]).
    pub(super) restored: Option<Box<Restored>>,
    /// Set by a restore until the next cycle: a reset hands the free
    /// ordinals out largest first again, as Java's does (it restores again).
    pub(super) fresh_restore: bool,
}

impl TypeState {
    pub(super) fn new(info: TypeInfo, shards: u32) -> TypeState {
        TypeState {
            info: Arc::new(info),
            map: OrdinalMap::default(),
            current: Populated::default(),
            previous: BitSet::new(),
            frozen: None,
            current_set: BitSet::new(),
            plan: None,
            rev_plan: None,
            pinned: AtomicBool::new(shards != 0),
            num_shards: AtomicU32::new(shards),
            reset_num_shards: AtomicU32::new(shards),
            rev_num_shards: 0,
            restored: None,
            fresh_restore: false,
        }
    }

    /// Finds or assigns the ordinal of the serialized record `bytes`, and
    /// marks it populated in this cycle; returns it and whether the record
    /// is new to the map.
    ///
    /// # Errors
    ///
    /// [`Full`] when the record is new and every ordinal is taken.
    #[inline]
    pub(super) fn assign(&self, bytes: &[u8]) -> Result<(u32, bool), Full> {
        match &self.restored {
            None => self.map.assign(bytes, &self.current),
            Some(restored) => restored.assign(
                &self.map,
                &self.info.kinds,
                &self.previous,
                bytes,
                &self.current,
            ),
        }
    }

    pub(super) fn name(&self) -> &str {
        self.info.name()
    }

    pub(super) fn shards(&self) -> u32 {
        self.num_shards.load(Ordering::Relaxed)
    }

    pub(super) fn is_pinned(&self) -> bool {
        self.pinned.load(Ordering::Relaxed)
    }

    /// The records of the cycle, frozen (the cycle's first blob was
    /// written, or the state is being changed exclusively).
    pub(super) fn freeze(&mut self) {
        if self.frozen.is_none() {
            self.current_set = self.current.to_bitset();
            self.frozen = Some(self.map.freeze());
        }
    }

    /// Whether the type must be part of the cycle's deltas: its records
    /// changed, or its shard count did (`hasChangedSinceLastCycle`). A
    /// delta has to carry a reshard even when no record changed, so that a
    /// consumer following the chain ends with the snapshot's shard count.
    pub(super) fn has_changed(&self) -> bool {
        let current = if self.frozen.is_some() {
            &self.current_set
        } else {
            &self.current.to_bitset()
        };
        if *current != self.previous {
            return true;
        }
        self.rev_num_shards != 0 && self.shards() != self.rev_num_shards
    }

    /// Ends the cycle: the records of this cycle become the previous
    /// cycle's, every other record is dropped and its ordinal freed.
    pub(super) fn prepare_for_next_cycle(&mut self) {
        self.freeze();
        let frozen = self.frozen.take().unwrap_or_default();
        self.previous = std::mem::take(&mut self.current_set);
        self.map.thaw(&frozen, &self.previous);
        self.restored = None;
        self.fresh_restore = false;
        self.current = Populated::default();
        *self.reset_num_shards.get_mut() = *self.num_shards.get_mut();
        self.plan = None;
        self.rev_plan = None;
    }

    /// Discards what this cycle added, back to the previous cycle's records.
    pub(super) fn reset_to_last_prepare_for_next_cycle(&mut self) {
        self.freeze();
        let frozen = self.frozen.take().unwrap_or_default();
        self.current_set = BitSet::new();
        self.map.thaw(&frozen, &self.previous);
        if let Some(restored) = &mut self.restored {
            restored.reset(&self.map, &frozen);
        }
        if self.fresh_restore {
            self.map.free_largest_first();
        }
        self.current = Populated::default();
        *self.num_shards.get_mut() = *self.reset_num_shards.get_mut();
        self.plan = None;
        self.rev_plan = None;
    }

    /// The heap the type holds, in bytes, for tests of its idle cost.
    #[cfg(test)]
    pub(super) fn heap_size(&self) -> usize {
        std::mem::size_of::<TypeState>()
            + self.map.heap_size()
            + self.current.heap_size()
            + self.previous.words().len() * 8
            + self.frozen.as_ref().map_or(0, Frozen::heap_size)
    }
}

/// Segments of the table: slot `i` is in segment `log2(i + 1)`.
const SEGMENTS: usize = 32;

/// A segment of the table: slots set once.
type Segment = Box<[OnceLock<Box<TypeState>>]>;

/// The append-only table of a write state's types (see the module
/// documentation).
#[derive(Default)]
pub(super) struct TypeTable {
    segments: [OnceLock<Segment>; SEGMENTS],
}

fn locate(index: usize) -> (usize, usize) {
    let k = (usize::BITS - 1 - (index + 1).leading_zeros()) as usize;
    (k, index + 1 - (1 << k))
}

impl TypeTable {
    /// The type at `index`, if registered.
    #[inline]
    pub(super) fn get(&self, index: usize) -> Option<&TypeState> {
        let (k, i) = locate(index);
        self.segments.get(k)?.get()?.get(i)?.get().map(|b| &**b)
    }

    /// The type at `index`, mutably.
    pub(super) fn get_mut(&mut self, index: usize) -> Option<&mut TypeState> {
        let (k, i) = locate(index);
        self.segments
            .get_mut(k)?
            .get_mut()?
            .get_mut(i)?
            .get_mut()
            .map(|b| &mut **b)
    }

    /// Stores a type at `index`, which the caller (holding the
    /// registration lock) reserved. Returns it.
    pub(super) fn insert(&self, index: usize, state: TypeState) -> &TypeState {
        let (k, i) = locate(index);
        let segment =
            self.segments[k].get_or_init(|| (0..1usize << k).map(|_| OnceLock::new()).collect());
        segment[i].get_or_init(|| Box::new(state))
    }

    /// The types `0..len`, in registration order.
    pub(super) fn iter(&self, len: usize) -> impl Iterator<Item = &TypeState> {
        (0..len).filter_map(|i| self.get(i))
    }

    /// Every registered type, mutably, in registration order.
    pub(super) fn iter_mut(&mut self) -> impl Iterator<Item = &mut TypeState> {
        self.segments
            .iter_mut()
            .filter_map(OnceLock::get_mut)
            .flat_map(|segment| segment.iter_mut().filter_map(OnceLock::get_mut))
            .map(|b| &mut **b)
    }
}
