// SPDX-License-Identifier: Apache-2.0

//! What writing a type's blobs needs, computed once per cycle when its
//! first blob is written (Java's `prepareForWrite` and its field
//! statistics): the bit width of every packed value and the shard count.
//!
//! Widths are computed over the records of both the current and the
//! previous cycle, so that one set of widths fits the destination of the
//! delta and of the reverse delta alike: a delta's added records are
//! written with the widths the consumer's state will have after applying
//! it, which must hold the records it keeps too.

use super::ordinal_map::Frozen;
use super::record::{self, Kind};
use crate::encoding::hash::hash_table_size;
use crate::encoding::varint::NULL;
use crate::packed::bitset::BitSet;

/// `64 - leading_zeros(v)`: the bits needed for `v` (0 for 0), Java's
/// `64 - Long.numberOfLeadingZeros(v)`.
#[inline]
pub(super) fn bits_for(v: u64) -> u32 {
    64 - v.leading_zeros()
}

/// The records of a type a plan covers: the ordinals of `populated` that
/// hold a record of `records`, in ordinal order.
pub(super) fn for_each_record<'a>(
    records: &'a Frozen,
    populated: &'a BitSet,
) -> impl Iterator<Item = (u32, &'a [u8])> + 'a {
    populated
        .iter()
        .filter_map(|o| records.record(o as u32).map(|rec| (o as u32, rec)))
}

/// The buckets a set or map record takes.
#[inline]
pub(super) fn buckets(rec: &[u8]) -> u64 {
    // A record this large cannot have been added: Hollow's limit is far
    // above what memory holds.
    hash_table_size(record::collection_size(rec) as usize).unwrap_or(1 << 30) as u64
}

/// The bit widths of an object type's fixed-length data (Java's
/// `FieldStatistics`).
#[derive(Clone, Debug)]
pub(super) struct ObjectPlan {
    pub(super) bits: Vec<u32>,
    pub(super) offsets: Vec<u64>,
    pub(super) null_values: Vec<u64>,
    pub(super) bits_per_record: u64,
}

/// The bit widths of a list, set or map type.
#[derive(Clone, Debug)]
pub(super) struct CollectionPlan {
    /// Lists: an element. Sets: an element. Maps: a key.
    pub(super) key_bits: u32,
    /// Maps: a value; 0 otherwise.
    pub(super) value_bits: u32,
    /// Sets and maps: a record's size; 0 for lists.
    pub(super) size_bits: u32,
    /// A record's end pointer into the element array, per shard count.
    pub(super) pointer_bits: u32,
    /// Elements (lists) or buckets (sets, maps) per shard, over both cycles.
    pub(super) shard_totals: Vec<u64>,
}

impl CollectionPlan {
    /// The bits of an element (bucket) of the element array.
    pub(super) fn element_bits(&self) -> u32 {
        self.key_bits + self.value_bits
    }

    /// The fixed-length bits of a record.
    pub(super) fn record_bits(&self) -> u32 {
        self.pointer_bits + self.size_bits
    }
}

#[derive(Clone, Debug)]
pub(super) enum KindPlan {
    Object(ObjectPlan),
    List(CollectionPlan),
    Set(CollectionPlan),
    Map(CollectionPlan),
}

/// A type's write plan for one shard count.
#[derive(Clone, Debug)]
pub(super) struct Plan {
    /// The highest ordinal holding a record of either cycle, or -1.
    pub(super) max_ordinal: i64,
    pub(super) num_shards: u32,
    pub(super) kind: KindPlan,
}

impl Plan {
    /// The highest shard-local ordinal of a shard, -1 if it holds none
    /// (Java's `calcMaxShardOrdinal`).
    pub(super) fn shard_max_ordinal(&self, shard: u32) -> i64 {
        let n = self.max_ordinal + 1;
        let shards = i64::from(self.num_shards);
        let per_shard = n / shards;
        if i64::from(shard) < n & (shards - 1) {
            per_shard
        } else {
            per_shard - 1
        }
    }

    /// The plan for `num_shards` shards: the per-shard totals collection
    /// types size their pointers by.
    pub(super) fn with_shards(&self, records: &Frozen, both: &BitSet, num_shards: u32) -> Plan {
        let mut plan = self.clone();
        plan.num_shards = num_shards;
        let totals = |size: fn(&[u8]) -> u64| {
            let mut totals = vec![0u64; num_shards as usize];
            let mask = num_shards - 1;
            for (o, rec) in for_each_record(records, both) {
                totals[(o & mask) as usize] += size(rec);
            }
            totals
        };
        match &mut plan.kind {
            KindPlan::Object(_) => {}
            KindPlan::List(p) => {
                p.shard_totals = totals(record::collection_size);
                let max = p.shard_totals.iter().copied().max().unwrap_or(0);
                p.pointer_bits = if max > 0 { bits_for(max) } else { 1 };
            }
            KindPlan::Set(p) | KindPlan::Map(p) => {
                p.shard_totals = totals(buckets);
                p.pointer_bits = bits_for(p.shard_totals.iter().copied().max().unwrap_or(0));
            }
        }
        plan
    }

    /// The shard-independent part of a type's plan over `both` (the records
    /// of the two cycles), and the projected size of the type in bytes,
    /// which its shard count is chosen from.
    pub(super) fn gather(
        kinds: &[Kind],
        kind: TypeKind,
        records: &Frozen,
        both: &BitSet,
        max_ordinal: i64,
    ) -> (Plan, i64) {
        let (kind, projected) = match kind {
            TypeKind::Object => object_plan(kinds, records, both, max_ordinal),
            TypeKind::List => list_plan(records, both, max_ordinal),
            TypeKind::Set => set_plan(records, both, max_ordinal, false),
            TypeKind::Map => set_plan(records, both, max_ordinal, true),
        };
        (
            Plan {
                max_ordinal,
                num_shards: 1,
                kind,
            },
            projected,
        )
    }
}

/// The kind of a type, for planning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TypeKind {
    Object,
    List,
    Set,
    Map,
}

fn object_plan(
    kinds: &[Kind],
    records: &Frozen,
    both: &BitSet,
    max_ordinal: i64,
) -> (KindPlan, i64) {
    let n = kinds.len();
    let mut bits = vec![0u32; n];
    let mut total_var = vec![0u64; n];
    for (_, rec) in for_each_record(records, both) {
        let mut pos = 0;
        for (i, &kind) in kinds.iter().enumerate() {
            match kind {
                Kind::Boolean => {
                    bits[i] = bits[i].max(2);
                    pos += 1;
                }
                Kind::Float => {
                    bits[i] = 32;
                    pos += 4;
                }
                Kind::Double => {
                    bits[i] = 64;
                    pos += 8;
                }
                _ if rec[pos] == NULL => {
                    bits[i] = bits[i].max(1);
                    pos += 1;
                }
                Kind::String | Kind::Bytes => {
                    let len = record::read_var(rec, &mut pos);
                    total_var[i] += len;
                    pos += len as usize;
                }
                Kind::Int | Kind::Long | Kind::Reference => {
                    let v = record::read_var(rec, &mut pos);
                    // v + 1 keeps the all-ones value free for null.
                    bits[i] = bits[i].max(bits_for(v.wrapping_add(1)));
                }
            }
        }
    }
    let mut offsets = vec![0u64; n];
    let mut null_values = vec![0u64; n];
    let mut bits_per_record = 0u64;
    let mut total = 0i64;
    for i in 0..n {
        if kinds[i].is_var() {
            bits[i] = bits_for(total_var[i] + 1) + 1;
        }
        null_values[i] = if bits[i] == 64 {
            u64::MAX
        } else {
            (1u64 << bits[i]) - 1
        };
        offsets[i] = bits_per_record;
        bits_per_record += u64::from(bits[i]);
        total += total_var[i] as i64;
    }
    let projected = (bits_per_record as i64) * (max_ordinal + 1) / 8 + total;
    (
        KindPlan::Object(ObjectPlan {
            bits,
            offsets,
            null_values,
            bits_per_record,
        }),
        projected,
    )
}

fn list_plan(records: &Frozen, both: &BitSet, max_ordinal: i64) -> (KindPlan, i64) {
    let (mut max_element, mut total) = (0u32, 0u64);
    for (_, rec) in for_each_record(records, both) {
        total += record::collection_size(rec);
        for e in record::list_elements(rec) {
            max_element = max_element.max(e);
        }
    }
    let key_bits = if max_element > 0 {
        bits_for(u64::from(max_element))
    } else {
        1
    };
    let pointer_bits = if total > 0 { bits_for(total) } else { 1 };
    // Java's projection for lists multiplies by the maximum ordinal, not
    // the ordinal count (HollowListTypeWriteState.prepareForWrite).
    let projected =
        i64::from(key_bits) * total as i64 / 8 + (i64::from(pointer_bits) * max_ordinal + 1) / 8;
    (
        KindPlan::List(CollectionPlan {
            key_bits,
            value_bits: 0,
            size_bits: 0,
            pointer_bits: 1,
            shard_totals: Vec::new(),
        }),
        projected,
    )
}

fn set_plan(records: &Frozen, both: &BitSet, max_ordinal: i64, map: bool) -> (KindPlan, i64) {
    let (mut max_key, mut max_value, mut max_size, mut total_buckets) = (0u32, 0u32, 0u64, 0u64);
    for (_, rec) in for_each_record(records, both) {
        max_size = max_size.max(record::collection_size(rec));
        total_buckets += buckets(rec);
        if map {
            for (k, v) in record::map_entries(rec) {
                max_key = max_key.max(k);
                max_value = max_value.max(v);
            }
        } else {
            for e in record::set_elements(rec) {
                max_key = max_key.max(e);
            }
        }
    }
    let key_bits = bits_for(u64::from(max_key) + 1);
    let value_bits = match (map, max_value) {
        (false, _) => 0,
        (true, 0) => 1,
        (true, v) => bits_for(u64::from(v)),
    };
    let size_bits = bits_for(max_size);
    let pointer_bits = i64::from(bits_for(total_buckets));
    let projected = (i64::from(size_bits) + pointer_bits) * (max_ordinal + 1) / 8
        + i64::from(key_bits + value_bits) * total_buckets as i64 / 8;
    let plan = CollectionPlan {
        key_bits,
        value_bits,
        size_bits,
        pointer_bits: 0,
        shard_totals: Vec::new(),
    };
    (
        if map {
            KindPlan::Map(plan)
        } else {
            KindPlan::Set(plan)
        },
        projected,
    )
}

/// The smallest power of two of shards that keeps a type of `projected`
/// bytes under `target` bytes per shard (one shard without a target).
pub(super) fn shards_for(target: Option<u64>, projected: i64) -> u32 {
    let Some(target) = target else { return 1 };
    let target = i128::from(target);
    let mut shards = 1u32;
    while target * i128::from(shards) < i128::from(projected) && shards < 1 << 29 {
        shards *= 2;
    }
    shards
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(max_ordinal: i64, num_shards: u32) -> Plan {
        Plan {
            max_ordinal,
            num_shards,
            kind: KindPlan::List(CollectionPlan {
                key_bits: 1,
                value_bits: 0,
                size_bits: 0,
                pointer_bits: 1,
                shard_totals: Vec::new(),
            }),
        }
    }

    /// Java's `calcMaxShardOrdinal`: ordinal `o` is in shard `o & (n - 1)`.
    #[test]
    fn shard_max_ordinals() {
        assert_eq!(plan(-1, 1).shard_max_ordinal(0), -1);
        assert_eq!(plan(0, 1).shard_max_ordinal(0), 0);
        let p = plan(9, 4); // 10 ordinals: shards hold 3, 3, 2, 2
        let got: Vec<i64> = (0..4).map(|s| p.shard_max_ordinal(s)).collect();
        assert_eq!(got, [2, 2, 1, 1]);
        let p = plan(2, 8);
        let got: Vec<i64> = (0..8).map(|s| p.shard_max_ordinal(s)).collect();
        assert_eq!(got, [0, 0, 0, -1, -1, -1, -1, -1]);
    }

    #[test]
    fn shard_counts_follow_the_target() {
        assert_eq!(shards_for(None, i64::MAX), 1);
        assert_eq!(shards_for(Some(100), 0), 1);
        assert_eq!(shards_for(Some(100), 100), 1);
        assert_eq!(shards_for(Some(100), 101), 2);
        assert_eq!(shards_for(Some(100), 401), 8);
        assert_eq!(shards_for(Some(1), i64::MAX), 1 << 29);
    }

    #[test]
    fn widths() {
        assert_eq!(bits_for(0), 0);
        assert_eq!(bits_for(1), 1);
        assert_eq!(bits_for(255), 8);
        assert_eq!(bits_for(256), 9);
        assert_eq!(bits_for(u64::MAX), 64);
    }
}
