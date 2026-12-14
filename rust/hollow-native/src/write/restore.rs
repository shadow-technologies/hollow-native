// SPDX-License-Identifier: Apache-2.0

//! Restoring a write state from a read state (Java's
//! `HollowWriteStateEngine.restoreFrom`, `HollowTypeWriteState.restoreFrom`):
//! every populated ordinal of the read state is re-serialized and put back
//! under the same ordinal as a record of the previous cycle, so that the
//! next cycle's delta starts from the read state. A record identical to one
//! put before is stored but not indexed; holes stay holes, and new records
//! fill them first: largest first in the first cycle after the restore, as
//! Java's `FreeOrdinalTracker` hands them out then (refilled in ascending
//! order and not sorted), smallest first afterwards.
//!
//! An object type whose registered schema differs from the read state's is
//! restored field by field, by name: a field the read state lacks is null
//! (one it holds with another type was refused by `restore_from`, as Java
//! refuses it). Floats and doubles are copied as their bits,
//! never through the null sentinel or NaN canonicalisation, and strings as
//! their stored code units.
//!
//! # Keeping ordinals when the data model grew
//!
//! When the registered schema has fields the read state lacks, a record
//! added in the first cycle after the restore usually sets them, and so
//! differs from every restored record. Java
//! (`HollowTypeWriteState.reuseOrdinalFromRestoredState`) looks such a
//! record up among the restored records by the fields both schemas have,
//! and gives it the ordinal of the one it matches, if no record of the
//! cycle took it yet: the delta then leaves the record out (its ordinal is
//! populated before and after), and the records that refer to it do not
//! change. [`Restored`] does the same here: the restored records are stored
//! with null in the fields the read state lacks, so the record looked up is
//! the new one with those fields null, in the type's own ordinal map. A
//! record that takes over an ordinal supersedes the restored one in the map
//! (see [`super::ordinal_map`]). Adds to such a type are serialized during
//! that cycle; every other type, and every later cycle, keeps the map's
//! concurrent path untouched.

use std::sync::atomic::Ordering;
use std::sync::{Mutex, PoisonError};

use super::ordinal_map::{Frozen, Full, OrdinalMap};
use super::populated::Populated;
use super::record::{self, Kind};
use super::types::TypeState;
use crate::packed::bitset::BitSet;
use crate::read::{self, ObjectState};
use crate::schema::Schema;

/// The state of an object type restored under a schema with fields the
/// read state lacks, for the first cycle after the restore (see the module
/// documentation).
pub(super) struct Restored {
    /// Per field of the registered schema: whether the read state lacks it
    /// (null in every restored record).
    lacking: Box<[bool]>,
    claims: Mutex<Claims>,
}

/// What the cycle's adds did to the restored records.
#[derive(Default)]
struct Claims {
    /// The ordinals an add of this cycle took.
    claimed: BitSet,
    /// The restored records superseded by another record, by ordinal.
    superseded: Vec<(u32, Box<[u8]>)>,
    /// Scratch: a record with the lacking fields null.
    form: Vec<u8>,
}

impl Restored {
    /// Finds or assigns the ordinal of the object record `bytes`: the
    /// record's own if the map holds it, else that of the restored record
    /// it equals in the fields the read state has (when that ordinal held
    /// a record in the previous cycle and no add took it yet), else a new
    /// one. Marks it in `populated`; returns it and whether the record is
    /// new to the map.
    pub(super) fn assign(
        &self,
        map: &OrdinalMap,
        kinds: &[Kind],
        previous: &BitSet,
        bytes: &[u8],
        populated: &Populated,
    ) -> Result<(u32, bool), Full> {
        let mut claims = self.claims.lock().unwrap_or_else(PoisonError::into_inner);
        let claims = &mut *claims;
        if let Some(o) = map.get(bytes) {
            claims.claimed.set(o as usize);
            populated.insert(o);
            return Ok((o, false));
        }
        claims.form.clear();
        restored_form(&mut claims.form, bytes, kinds, &self.lacking);
        let form = &claims.form[..];
        if form != bytes {
            if let Some(o) = map.get(form) {
                if previous.get(o as usize)
                    && !claims.claimed.get(o as usize)
                    && map.supersede(form, o)
                {
                    claims.claimed.set(o as usize);
                    claims.superseded.push((o, form.into()));
                    let o = map.insert_at(bytes, o);
                    populated.insert(o);
                    return Ok((o, true));
                }
            }
        }
        map.assign(bytes, populated)
    }

    /// Undoes the cycle's adds after `map` was thawed from `frozen` with
    /// the previous cycle's records: every superseded record is stored
    /// under its ordinal again, as restored.
    pub(super) fn reset(&mut self, map: &OrdinalMap, frozen: &Frozen) {
        let claims = self
            .claims
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);
        for (o, old) in claims.superseded.drain(..) {
            if let Some(new) = frozen.record(o) {
                if map.supersede(new, o) {
                    map.insert_at(&old, o);
                }
            }
        }
        claims.claimed = BitSet::new();
    }
}

/// Appends `rec`, an object record of fields of `kinds`, with the fields
/// `lacking` marks null.
fn restored_form(out: &mut Vec<u8>, rec: &[u8], kinds: &[Kind], lacking: &[bool]) {
    let mut pos = 0;
    for (&kind, &lacks) in kinds.iter().zip(lacking) {
        let end = record::skip_field(rec, pos, kind);
        if lacks {
            record::push_null(out, kind);
        } else {
            out.extend_from_slice(&rec[pos..end]);
        }
        pos = end;
    }
}

/// Restores the records of `read` into `ts`, which holds none.
pub(super) fn restore_type(ts: &mut TypeState, read: &read::TypeState) {
    if *ts.num_shards.get_mut() == 0 && read.shard_count() > 0 {
        *ts.num_shards.get_mut() = read.shard_count();
        ts.reset_num_shards
            .store(read.shard_count(), Ordering::Relaxed);
    }
    let mut buf = Vec::new();
    let mut elements = Vec::new();
    let mut entries = Vec::new();
    match (read, &ts.info.schema) {
        (read::TypeState::Object(state), Schema::Object(schema)) => {
            let source: Vec<Option<usize>> = schema
                .fields()
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    if state.schema().fields().get(i) == Some(f) {
                        Some(i)
                    } else {
                        state.field_index(f.name())
                    }
                })
                .collect();
            let kinds = ts.info.kinds.clone();
            for o in state.populated_ordinals().iter() {
                buf.clear();
                encode_object(&mut buf, state, o, &kinds, &source);
                put(ts, o, &buf);
            }
            if source.iter().any(Option::is_none) && !state.populated_ordinals().is_empty() {
                ts.restored = Some(Box::new(Restored {
                    lacking: source.iter().map(Option::is_none).collect(),
                    claims: Mutex::default(),
                }));
            }
        }
        (read::TypeState::List(state), _) => {
            for rec in state.records() {
                elements.clear();
                elements.extend(rec.iter());
                buf.clear();
                record::push_list(&mut buf, &elements);
                put(ts, rec.ordinal(), &buf);
            }
        }
        (read::TypeState::Set(state), _) => {
            for rec in state.records() {
                elements.clear();
                elements.extend(rec.iter());
                buf.clear();
                record::push_set(&mut buf, &mut elements);
                put(ts, rec.ordinal(), &buf);
            }
        }
        (read::TypeState::Map(state), _) => {
            for rec in state.records() {
                entries.clear();
                entries.extend(rec.iter());
                buf.clear();
                record::push_map(&mut buf, &mut entries);
                put(ts, rec.ordinal(), &buf);
            }
        }
        _ => {}
    }
    ts.map.finish_puts();
    ts.map.free_largest_first();
    ts.fresh_restore = true;
}

fn put(ts: &mut TypeState, ordinal: u32, rec: &[u8]) {
    ts.map.put(ordinal, rec);
    ts.previous.set(ordinal as usize);
}

/// Serializes the record at `ordinal` of `state` into the write schema's
/// fields: `source[i]` is the read state's position of field `i`, if it has
/// one of the same type.
fn encode_object(
    out: &mut Vec<u8>,
    state: &ObjectState,
    ordinal: u32,
    kinds: &[Kind],
    source: &[Option<usize>],
) {
    let rec = state.record(ordinal);
    for (&kind, &j) in kinds.iter().zip(source) {
        let (Some(rec), Some(j)) = (rec.as_ref(), j) else {
            record::push_null(out, kind);
            continue;
        };
        let start = out.len();
        match kind {
            Kind::Int => {
                if let Some(v) = rec.read_int(j) {
                    record::push_var(out, u64::from(record::zigzag_encode_int(v)));
                }
            }
            Kind::Long => {
                if let Some(v) = rec.read_long(j) {
                    record::push_var(out, record::zigzag_encode_long(v));
                }
            }
            Kind::Reference => {
                if let Some(v) = rec.read_ref(j) {
                    record::push_var(out, u64::from(v));
                }
            }
            Kind::Boolean => {
                if let Some(v) = rec.read_bool(j) {
                    out.push(u8::from(v));
                }
            }
            Kind::Float => {
                if let Some(v) = rec.read_float(j) {
                    out.extend_from_slice(&v.to_bits().to_be_bytes());
                }
            }
            Kind::Double => {
                if let Some(v) = rec.read_double(j) {
                    out.extend_from_slice(&v.to_bits().to_be_bytes());
                }
            }
            Kind::String => {
                if let Some(v) = rec.read_str(j) {
                    let units = v.stored_bytes();
                    record::push_var(out, units.len() as u64);
                    out.extend_from_slice(units);
                }
            }
            Kind::Bytes => {
                if let Some(v) = rec.read_bytes(j) {
                    record::push_var(out, v.len() as u64);
                    out.extend_from_slice(v);
                }
            }
        }
        if out.len() == start {
            record::push_null(out, kind);
        }
    }
}
