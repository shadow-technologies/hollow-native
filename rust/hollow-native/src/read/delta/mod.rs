// SPDX-License-Identifier: Apache-2.0

//! Applying a delta or reverse delta to a state ([`ReadState::apply_delta`],
//! Java's `HollowBlobReader.applyDelta`): building the next state, which
//! shares with the old one everything the delta did not change.
//!
//! # Two phases
//!
//! The delta is first read whole and checked ([`parse`]): its origin tag,
//! every type's records, the ordinals each shard removes and adds, and the
//! populated ordinals and max ordinals that result. Nothing is built until
//! the whole blob is known to be good, so a truncated or corrupt delta is an
//! error and nothing else; then the changed types are rebuilt, which cannot
//! fail but for memory ([`object`], [`collection`]).
//!
//! # Sharing
//!
//! Java changes its state engine in place, keeping removed records as
//! *ghost records* until the next delta so that readers of the old version
//! can finish. Here the old state is not touched at all: a type the delta
//! does not mention is the same [`Arc`] in both states, and within a
//! changed type, so is every shard whose records the delta neither removes
//! nor adds and whose max ordinal it keeps. Only the shards that change
//! are rebuilt, each into exact-size arrays.
//!
//! # Resharding
//!
//! A delta may split a type into another number of shards than the state's
//! (Java's type resharding, `HollowTypeReshardingStrategy`): the state's
//! records are first redistributed over the new shard count, and the delta
//! is then applied shard by shard.
//!
//! # Data model changes
//!
//! A state keeps the schemas it was loaded with. A delta's object fields are
//! matched to the state's by name and type: a field only the delta has is
//! dropped, and a field the delta lacks keeps its value in kept records and
//! reads null in added ones, except that floating-point fields read as
//! a present NaN. Types the state does not hold (left out by a
//! filter, or new in the data model) are skipped, so a filter given at the
//! snapshot keeps applying without being consulted again. A delta that
//! changes a type's kind is corrupt.
//!
//! # Threads
//!
//! The changed types, and the shards of a type, are rebuilt in parallel on
//! up to [`ReadOptions::max_threads`](super::ReadOptions::max_threads)
//! scoped threads, largest first ([`super::parallel`]). A piece of work
//! smaller than [`MIN_PARALLEL_WORK`](super::parallel::MIN_PARALLEL_WORK)
//! records runs on the calling thread, and so does the last piece of each
//! batch, since that thread would otherwise only wait; a delta all of whose
//! types are smaller starts no thread at all.
//!
//! The threshold was measured (December 2026, 4 CPUs, under a load of
//! about 40) on chains of three deltas applied to a 40,000-record catalog
//! state of eight types of 20,000 to 185,000 records: one with deltas of
//! about 610 KB, one with deltas of about 50 KB (a few hundred changed
//! records, every type still rebuilt). A scoped thread is not free: its
//! spawn and stack, and the pages of the arrays it builds, which another
//! thread faults in. At Go's threshold of
//! 4,096 records, 4 threads took 17% more CPU than 1 for 29% less wall
//! time on the large deltas (and 13% more CPU for 21% less wall time on
//! the small ones); at 65,536 records, 8% more CPU (10% on the small ones)
//! for the same wall time. Below 65,536 records a shard rebuilds in well
//! under a millisecond, too little to pay for a thread.

mod collection;
mod object;
mod parse;

use std::cmp::Reverse;
use std::collections::HashSet;
use std::io::Read;
use std::sync::Arc;
use std::thread::{self, Scope};

use self::parse::{ShardDeltas, TypeDelta};
use super::changes::{DeltaChanges, Lineage};
use super::collection::{CollShard, CollState, ListState, MapState, SetState};
use super::load::{EAGER_ENTRIES, read_shard_count};
use super::object::{ObjectShard, ObjectState};
use super::parallel::Threads;
use super::{Error, ReadState, TypeState};
use crate::blob::{BlobHeader, DecodeError};
use crate::encoding::BlobInput;
use crate::schema::Schema;

/// Applies the delta `reader` holds to `state`.
pub(super) fn apply_delta<R: Read>(state: &ReadState, reader: R) -> Result<ReadState, Error> {
    let mut input = BlobInput::new(reader);
    let header = BlobHeader::decode(&mut input)?;
    if header.origin_randomized_tag != state.randomized_tag() {
        return Err(Error::DeltaMismatch {
            state_tag: state.randomized_tag(),
            delta_origin_tag: header.origin_randomized_tag,
        });
    }
    let (mut deltas, filtered) = read_types(&mut input, state, &header)?;
    let changes = DeltaChanges::new(
        deltas
            .iter_mut()
            .map(|d| {
                let name = state.types()[d.index].name().into();
                (name, std::mem::take(&mut d.touched))
            })
            .collect(),
    );
    let types = rebuild(state, deltas)?;

    // A set or map state whose hash key reads a type this delta replaced is
    // rebound to that type's new state, as a copy that shares its shards;
    // when nothing a key reads changed, this is a few pointer comparisons.
    let mut types = types;
    super::bind_hash_keys(&mut types);

    let lineage = Lineage::record(state.lineage(), header.destination_randomized_tag, changes);
    Ok(state.next(header, types, lineage, filtered))
}

/// Phase one: reads every type of the delta, keeping the deltas of the
/// types `state` holds and skipping the others.
fn read_types<R: Read>(
    input: &mut BlobInput<R>,
    state: &ReadState,
    header: &BlobHeader,
) -> Result<(Vec<TypeDelta>, bool), DecodeError> {
    let mut filtered = state.is_filtered();
    let limit = state.options().ordinal_limit(&header.tags);
    let count = input.read_count("negative type count")?;
    let mut deltas = Vec::with_capacity(count.min(state.types().len()));
    let mut names = HashSet::with_capacity(count.min(EAGER_ENTRIES));
    for _ in 0..count {
        let schema = Schema::decode(input)?;
        if !names.insert(schema.name().to_owned()) {
            return Err(DecodeError::Corrupt("a type appears twice"));
        }
        let shards = read_shard_count(input).map_err(|err| err.in_type(schema.name(), None))?;
        let index = state
            .types()
            .binary_search_by(|t| t.name().cmp(schema.name()));
        match index {
            Ok(index) => {
                let old = &state.types()[index];
                let (delta, dropped_fields) =
                    parse::read_type(input, index, old, &schema, shards, limit)?;
                filtered |= dropped_fields;
                deltas.push(delta);
            }
            Err(_) => {
                filtered = true;
                parse::skip_type(input, &schema, shards)
                    .map_err(|err| err.in_type(schema.name(), None))?;
            }
        }
    }
    Ok((deltas, filtered))
}

/// The number of bits needed to hold `value` (0 for 0).
pub(super) fn bits_needed(value: u64) -> u32 {
    u64::BITS - value.leading_zeros()
}

/// The error of an allocation the next state needs and cannot have: only a
/// corrupt delta, or one far larger than memory, asks for one.
pub(super) fn out_of_memory() -> DecodeError {
    DecodeError::Corrupt("the delta's next state is larger than the memory available")
}

/// The work of rebuilding a type: the records its shards will hold.
fn work(delta: &TypeDelta) -> u64 {
    delta.max_ordinal.map_or(0, |m| u64::from(m) + 1)
}

/// Phase two: the types of the next state, the changed ones rebuilt on up
/// to the state's thread bound, largest first.
fn rebuild(state: &ReadState, mut deltas: Vec<TypeDelta>) -> Result<Box<[TypeState]>, DecodeError> {
    let threads = Threads::new(state.options().threads());
    deltas.sort_by_key(|d| Reverse(work(d)));
    let mut types: Vec<TypeState> = state.types().to_vec();
    let parallel = deltas
        .first()
        .is_some_and(|d| threads.worth_spawning(work(d)));
    let built: Vec<(usize, Result<TypeState, DecodeError>)> = if parallel {
        thread::scope(|scope| {
            let threads = &threads;
            let jobs: Vec<_> = deltas
                .into_iter()
                .map(|d| {
                    let (index, size) = (d.index, work(&d));
                    let old = &state.types()[index];
                    let job = move || (index, rebuild_type(old, d, threads, Some(scope)));
                    (size, job)
                })
                .collect();
            threads.run_all(Some(scope), jobs)
        })
    } else {
        deltas
            .into_iter()
            .map(|d| {
                (
                    d.index,
                    rebuild_type(&state.types()[d.index], d, &threads, None),
                )
            })
            .collect()
    };
    for (index, result) in built {
        types[index] = result.map_err(|err| err.in_type(state.types()[index].name(), None))?;
    }
    Ok(types.into_boxed_slice())
}

/// The number of an old type's records that may be populated in shard
/// `shard` of `shard_count`: those up to the last populated ordinal. The
/// records after it are holes, which a rebuild need not copy (and whose
/// count, for records of 0 bits, the old state's data does not bound).
fn cover(delta: &TypeDelta, shard: usize, shard_count: usize) -> u32 {
    let shift = shard_count.trailing_zeros();
    delta.old_last.map_or(0, |last| {
        let s = shard as u32;
        if last >= s {
            ((last - s) >> shift) + 1
        } else {
            0
        }
    })
}

/// Rebuilds one type: its shards (resharded first when the delta has
/// another shard count), its populated ordinals and max ordinal. A type the
/// delta leaves as it was is the old state, shared.
fn rebuild_type<'scope, 'env>(
    old: &'env TypeState,
    delta: TypeDelta,
    threads: &'env Threads,
    scope: Option<&'scope Scope<'scope, 'env>>,
) -> Result<TypeState, DecodeError> {
    if parse::is_noop(&delta, old) {
        return Ok(old.clone());
    }
    let n = delta.shards.len();
    let covers: Vec<u32> = (0..n).map(|i| cover(&delta, i, n)).collect();
    let TypeDelta {
        shards,
        max_ordinal,
        populated,
        ..
    } = delta;
    match (old, shards) {
        (TypeState::Object(state), ShardDeltas::Object(deltas)) => {
            let base = if state.shards().len() == n {
                state.shards().to_vec()
            } else {
                object::reshard(state, state.populated_ordinals(), n)?
            };
            let shards = rebuild_shards(base, deltas, covers, threads, scope)?;
            Ok(TypeState::Object(Arc::new(ObjectState::new(
                state.schema().clone(),
                shards,
                populated,
                max_ordinal,
            ))))
        }
        (_, ShardDeltas::Coll(deltas)) => {
            let coll = match old {
                TypeState::List(s) => s.coll(),
                TypeState::Set(s) => s.coll(),
                TypeState::Map(s) => s.coll(),
                TypeState::Object(_) => unreachable!("the kinds were checked when reading"),
            };
            let base = if coll.shards().len() == n {
                coll.shards().to_vec()
            } else {
                collection::reshard(coll, coll.populated(), n)?
            };
            let shards = rebuild_shards(base, deltas, covers, threads, scope)?;
            let coll = CollState::new(coll.schema().clone(), shards, populated, max_ordinal);
            Ok(match old {
                TypeState::List(_) => TypeState::List(Arc::new(ListState::new(coll))),
                TypeState::Set(_) => TypeState::Set(Arc::new(SetState::new(coll))),
                _ => TypeState::Map(Arc::new(MapState::new(coll))),
            })
        }
        (_, ShardDeltas::Object(_)) => {
            unreachable!("the kinds were checked when reading")
        }
    }
}

/// A shard delta: what [`rebuild_shards`] needs of an object or collection
/// shard delta.
trait ShardDelta: Send {
    /// The shard it applies to.
    type Shard: Send + Sync;

    /// The shard's record count after the delta: the work of applying it.
    fn records(&self) -> u32;

    /// Applies the delta to `old`, of whose records the first `cover` may
    /// be populated.
    fn apply(&self, old: &Arc<Self::Shard>, cover: u32) -> Result<Arc<Self::Shard>, DecodeError>;
}

impl ShardDelta for parse::ObjectDelta {
    type Shard = ObjectShard;

    fn records(&self) -> u32 {
        self.records
    }

    fn apply(&self, old: &Arc<ObjectShard>, cover: u32) -> Result<Arc<ObjectShard>, DecodeError> {
        object::apply(old, self, cover)
    }
}

impl ShardDelta for parse::CollDelta {
    type Shard = CollShard;

    fn records(&self) -> u32 {
        self.records
    }

    fn apply(&self, old: &Arc<CollShard>, cover: u32) -> Result<Arc<CollShard>, DecodeError> {
        collection::apply(old, self, cover)
    }
}

/// Applies each shard delta to its base shard, in parallel where it pays.
fn rebuild_shards<'scope, 'env, D>(
    base: Vec<Arc<D::Shard>>,
    deltas: Vec<D>,
    covers: Vec<u32>,
    threads: &'env Threads,
    scope: Option<&'scope Scope<'scope, 'env>>,
) -> Result<Box<[Arc<D::Shard>]>, DecodeError>
where
    D: ShardDelta + 'scope,
{
    let jobs: Vec<_> = base
        .into_iter()
        .zip(deltas)
        .zip(covers)
        .map(|((old, delta), cover)| {
            let size = u64::from(delta.records());
            (size, move || delta.apply(&old, cover))
        })
        .collect();
    threads.run_all(scope, jobs).into_iter().collect()
}

#[cfg(test)]
mod model_tests;
#[cfg(test)]
mod tests;
