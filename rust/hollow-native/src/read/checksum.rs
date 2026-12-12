// SPDX-License-Identifier: Apache-2.0

//! Hollow's checksum of a state: Java's `HollowChecksum`, bit for bit.
//!
//! It is a fold of hashed values, so it depends on their order, and Java's
//! order has traps that this module reproduces (Go's `checksum` package
//! documents the same):
//!
//! - types are folded in name order, each as its own checksum;
//! - within a type, shards are folded in shard order, each over its
//!   populated ordinals in ascending order (not the type's ordinals in
//!   ascending order);
//! - an object's fields are folded in field *name* order, restricted to the
//!   fields both states have; a fixed-length field folds its raw bits as a
//!   `long`, or `Integer.MAX_VALUE` when they are all ones (which includes
//!   no `float` or `double` null: those fold their raw bits); a `string` or
//!   `bytes` field folds the hash of its bytes, or -1 for null;
//! - a set or map folds the position of each non-empty bucket with its
//!   contents, so the physical layout of the hash tables counts, over
//!   `HashCodes.hashTableSize(size)` buckets.

use std::sync::Arc;

use super::collection::{CollShard, CollState};
use super::object::{FieldLayout, ObjectShard, ObjectState};
use super::{OrdinalSet, ReadState, TypeState};
use crate::encoding::hash::{hash_bytes, hash_int, hash_long, hash_table_size};

/// A running checksum (Java's `HollowChecksum`).
#[derive(Clone, Copy, Debug, Default)]
struct Checksum(i32);

impl Checksum {
    fn apply_int(&mut self, value: i32) {
        self.0 = hash_int(self.0 ^ hash_int(value));
    }

    fn apply_long(&mut self, value: i64) {
        self.0 = hash_int(self.0 ^ hash_long(value));
    }
}

/// The checksum of `state` over the types and fields it has in common with
/// `other` (Java's `HollowChecksum.forStateEngineWithCommonSchemas`).
///
/// The rule is Java's for what is covered, but what Java refuses to
/// compare is left out instead (as Go's integrity check leaves out a type
/// whose schema differs):
///
/// - a type is covered when both states have it, with the same kind;
/// - a list, set or map type only when its schema is the same in both
///   states: element type, key and value types, hash key (Java's
///   `applyToChecksum` throws "cannot calculate checksum with unequal
///   schemas");
/// - an object type over the fields both states have with the same type,
///   and for a reference, to the same type (Java's
///   `HollowObjectSchema.findCommonSchema` throws for a field of the same
///   name with another type or referring to another type).
pub(crate) fn checksum(state: &ReadState, other: &ReadState) -> i32 {
    let mut total = Checksum::default();
    // Types are sorted by name in both states.
    for t in state.types() {
        let Some(theirs) = other.type_state(t.name()) else {
            continue;
        };
        let type_checksum = match (t, theirs) {
            (TypeState::Object(ours), TypeState::Object(theirs)) => object_checksum(ours, theirs),
            (TypeState::List(ours), TypeState::List(theirs))
                if ours.schema() == theirs.schema() =>
            {
                list_checksum(ours.coll())
            }
            (TypeState::Set(ours), TypeState::Set(theirs)) if ours.schema() == theirs.schema() => {
                hashed_checksum(ours.coll(), false)
            }
            (TypeState::Map(ours), TypeState::Map(theirs)) if ours.schema() == theirs.schema() => {
                hashed_checksum(ours.coll(), true)
            }
            _ => continue,
        };
        total.apply_int(type_checksum);
    }
    total.0
}

/// Calls `f` with each populated ordinal of each shard, shard by shard,
/// each shard's in ascending order, with its shard and shard ordinal.
///
/// It costs O(shards + bits of the populated set) whatever the max
/// ordinal: with at most 64 shards, each shard's ordinals are picked out of
/// each word by a mask; with more, each shard's are visited by stride.
fn for_each_by_shard<S>(populated: &OrdinalSet, shards: &[S], mut f: impl FnMut(&S, u32, u32)) {
    let words = populated.words();
    let count = shards.len() as u64;
    let shift = shards.len().trailing_zeros();
    for (s, shard) in shards.iter().enumerate() {
        let s = s as u64;
        if count <= 64 {
            // The bits of shard s in a word: every count-th from bit s.
            let mut mask = 0u64;
            let mut bit = s;
            while bit < 64 {
                mask |= 1 << bit;
                bit += count;
            }
            for (i, &word) in words.iter().enumerate() {
                let mut bits = word & mask;
                while bits != 0 {
                    // A loaded set has fewer than 2^32 bits.
                    let ordinal = (i as u32) << 6 | bits.trailing_zeros();
                    bits &= bits - 1;
                    f(shard, ordinal, ordinal >> shift);
                }
            }
        } else {
            let mut ordinal = s;
            while ordinal < words.len() as u64 * 64 {
                if populated.contains(ordinal as u32) {
                    f(shard, ordinal as u32, (ordinal >> shift) as u32);
                }
                ordinal += count;
            }
        }
    }
}

fn object_checksum(ours: &ObjectState, theirs: &ObjectState) -> i32 {
    // The common fields, in name order, by their position in our schema.
    let their_fields = theirs.schema().fields();
    let mut fields: Vec<(&str, usize)> = ours
        .schema()
        .fields()
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            their_fields
                .iter()
                .any(|t| t.name() == f.name() && t.field_type() == f.field_type())
        })
        .map(|(i, f)| (f.name(), i))
        .collect();
    fields.sort_unstable();
    let mut c = Checksum::default();
    for_each_by_shard(
        ours.populated_ordinals(),
        ours.shards(),
        |shard, ordinal, so| {
            c.apply_int(ordinal as i32);
            let base = u64::from(so) * shard.bits_per_record;
            for &(_, f) in &fields {
                let layout = &shard.fields[f];
                if layout.kind.is_var() {
                    c.apply_int(var_hash(shard, f, layout, base));
                } else {
                    let v = shard.fixed.get(base + layout.offset, layout.width);
                    if v == layout.mask {
                        c.apply_int(i32::MAX);
                    } else {
                        c.apply_long(v as i64);
                    }
                }
            }
        },
    );
    c.0
}

/// The hash of a variable-length field's bytes, or -1 for null (Java's
/// `findVarLengthFieldHashCode`).
fn var_hash(shard: &ObjectShard, field: usize, layout: &FieldLayout, base: u64) -> i32 {
    let off = base + layout.offset;
    let end = shard.fixed.get(off, layout.width);
    if end & layout.null_bit != 0 {
        return -1;
    }
    let start = if base == 0 {
        0
    } else {
        shard.fixed.get(off - shard.bits_per_record, layout.width) & !layout.null_bit
    };
    // The loader checked the offsets: this always finds the bytes.
    shard.var_data[field]
        .get(start as usize..end as usize)
        .map_or(-1, hash_bytes)
}

fn list_checksum(coll: &CollState) -> i32 {
    let mut c = Checksum::default();
    for_each_by_shard(coll.populated(), coll.shards(), |shard, ordinal, so| {
        c.apply_int(ordinal as i32);
        let (start, count) = shard.span(so);
        let bits = u64::from(shard.unit_bits);
        for i in 0..count {
            c.apply_int(shard.units.get((start + i) * bits, shard.unit_bits) as i32);
        }
    });
    c.0
}

/// The checksum of a set type, or of a map type when `map`: per record,
/// the position and contents of each non-empty bucket.
fn hashed_checksum(coll: &CollState, map: bool) -> i32 {
    let mut c = Checksum::default();
    for_each_by_shard(
        coll.populated(),
        coll.shards(),
        |shard: &Arc<CollShard>, ordinal, so| {
            c.apply_int(ordinal as i32);
            let (start, buckets) = shard.span(so);
            // Java visits hashTableSize(size) buckets; the loader checked
            // that the size is at most the bucket count.
            let size = shard.size(so).min(1 << 30) as usize;
            let visited = hash_table_size(size).map_or(buckets, |n| (n as u64).min(buckets));
            let bits = u64::from(shard.unit_bits);
            let empty = crate::packed::width_mask(shard.key_bits);
            for i in 0..visited {
                let off = (start + i) * bits;
                let key = shard.units.get(off, shard.key_bits);
                if key == empty {
                    continue;
                }
                c.apply_int(i as i32);
                c.apply_int(key as i32);
                if map {
                    let value_bits = shard.unit_bits - shard.key_bits;
                    let value = shard.units.get(off + u64::from(shard.key_bits), value_bits);
                    c.apply_int(value as i32);
                }
            }
        },
    );
    c.0
}
