// SPDX-License-Identifier: Apache-2.0

//! Restoring a write state from a read state (Java's
//! `HollowWriteStateEngine.restoreFrom`, `HollowTypeWriteState.restoreFrom`):
//! every populated ordinal of the read state is re-serialized and put back
//! under the same ordinal as a record of the previous cycle, so that the
//! next cycle's delta starts from the read state. A record identical to one
//! put before is stored but not indexed; holes stay holes, and new records
//! fill them first.
//!
//! An object type whose registered schema differs from the read state's is
//! restored field by field, by name: a field the read state lacks, or holds
//! with another type, is null. Floats and doubles are copied as their bits,
//! never through the null sentinel or NaN canonicalisation, and strings as
//! their stored code units.

use std::sync::atomic::Ordering;

use super::record::{self, Kind};
use super::types::TypeState;
use crate::read::{self, ObjectState};
use crate::schema::Schema;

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
                .map(|f| {
                    let j = state.field_index(f.name())?;
                    (state.schema().fields()[j].field_type() == f.field_type()).then_some(j)
                })
                .collect();
            let kinds = ts.info.kinds.clone();
            for o in state.populated_ordinals().iter() {
                buf.clear();
                encode_object(&mut buf, state, o, &kinds, &source);
                put(ts, o, &buf);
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
