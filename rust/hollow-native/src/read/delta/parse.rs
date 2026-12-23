// SPDX-License-Identifier: Apache-2.0

//! Reading a delta blob into [`TypeDelta`]s: the first of the two phases of
//! applying a delta, which reads and checks everything before anything is
//! built.
//!
//! A delta is laid out as a snapshot is (header, type count, then each type
//! with its schema and shards), except that each shard starts with the
//! shard ordinals it removes and adds, its records are only the added ones
//! (one per addition, in order), and no populated ordinals follow a type
//! (Java's `HollowObjectTypeDataElements.readDelta` and its list, set and
//! map counterparts).
//!
//! The checks here are what makes building the next state infallible but
//! for memory: every added record is in the delta's data with consistent
//! offsets, and the next state's max ordinal is within the reader's limit
//! ([`ReadOptions::max_ordinal`](crate::read::ReadOptions::max_ordinal)).
//! The packed data only needs to extend through the highest previously
//! populated or newly added ordinal. The producer can report a higher
//! maximum when it discarded a new record during the cycle.
//!
//! That is not a bound by the delta's size: one added record costs a few
//! bytes whatever its ordinal, and a legitimate reverse delta re-populates
//! ordinals far above the current state's highest. The next state's memory
//! is bounded by its max ordinals, and the work here by the delta's data
//! and the touched pages of the next state's populated ordinals: memory
//! that stays zero is allocated zeroed and never written.

use std::collections::HashMap;
use std::io::Read;

use super::super::collection::CollShard;
use super::super::load::{
    self, Blob, CollWidths, EAGER_ENTRIES, MAX_FIELD_BITS, check_ordinal_limit, check_shard_bounds,
    check_var_ends, read_coll_widths, read_length, read_max_ordinal, read_width, record_count,
};
use super::super::object::{FieldKind, FieldLayout};
use super::super::ordinals::{self, OrdinalSet};
use super::super::{Ordinal, TypeState};
use crate::blob::DecodeError;
use crate::encoding::BlobInput;
use crate::packed::{self, PackedArray};
use crate::schema::{Field, ObjectSchema, Schema};

/// The delta of one type the state holds, read and checked.
pub(super) struct TypeDelta {
    /// The type's position in the state's types.
    pub(super) index: usize,
    pub(super) shards: ShardDeltas,
    /// The type's max ordinal after the delta.
    pub(super) max_ordinal: Option<Ordinal>,
    /// The type's populated ordinals after the delta.
    pub(super) populated: OrdinalSet,
    /// The ordinals the delta removed or added (or both), ascending: what
    /// [`ReadState::changes_since`](super::super::ReadState::changes_since)
    /// composes. Taken for the state's lineage before the type is rebuilt.
    pub(super) touched: Box<[Ordinal]>,
    /// The highest populated ordinal of the state the delta applies to: the
    /// records beyond it are holes, which a rebuild need not copy.
    pub(super) old_last: Option<Ordinal>,
}

/// The shard deltas of a type: one per shard, as many as the delta has.
pub(super) enum ShardDeltas {
    Object(Vec<ObjectDelta>),
    Coll(Vec<CollDelta>),
}

impl ShardDeltas {
    pub(super) fn len(&self) -> usize {
        match self {
            ShardDeltas::Object(shards) => shards.len(),
            ShardDeltas::Coll(shards) => shards.len(),
        }
    }

    fn ordinals(&self, shard: usize) -> &Changed {
        match self {
            ShardDeltas::Object(shards) => &shards[shard].changed,
            ShardDeltas::Coll(shards) => &shards[shard].changed,
        }
    }

    fn records(&self, shard: usize) -> u32 {
        match self {
            ShardDeltas::Object(shards) => shards[shard].records,
            ShardDeltas::Coll(shards) => shards[shard].records,
        }
    }
}

/// The shard ordinals a shard delta removes and adds, each list strictly
/// ascending.
pub(super) struct Changed {
    pub(super) removed: Box<[u32]>,
    pub(super) added: Box<[u32]>,
}

impl Changed {
    /// The shard ordinals whose records are not copied from the old shard
    /// (removed, added, or both), ascending and distinct.
    pub(super) fn events(&self) -> Vec<u32> {
        let (mut r, mut a) = (&self.removed[..], &self.added[..]);
        let mut out = Vec::with_capacity(r.len() + a.len());
        loop {
            match (r.first(), a.first()) {
                (Some(&x), Some(&y)) => {
                    out.push(x.min(y));
                    if x <= y {
                        r = &r[1..];
                    }
                    if y <= x {
                        a = &a[1..];
                    }
                }
                (Some(_), None) => {
                    out.extend_from_slice(r);
                    break;
                }
                (None, _) => {
                    out.extend_from_slice(a);
                    break;
                }
            }
        }
        out
    }

    fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.added.is_empty()
    }
}

/// The delta of one object shard: the ordinals it removes and adds and the
/// added records, in the delta's record layout, mapped onto the state's
/// fields.
pub(super) struct ObjectDelta {
    pub(super) changed: Changed,
    /// The shard's record count after the delta (its max ordinal + 1).
    pub(super) records: u32,
    pub(super) bits_per_record: u64,
    /// Per field of the state's schema: where it is in the delta's records,
    /// or `None` when the delta does not carry it (the data model changed).
    pub(super) fields: Box<[Option<FieldLayout>]>,
    /// One record per addition.
    pub(super) fixed: PackedArray,
    /// Per field of the state's schema: the added records' bytes.
    pub(super) var_data: Box<[Box<[u8]>]>,
}

/// The delta of one list, set or map shard: the ordinals it removes and
/// adds and the added records, in a shard of their own.
pub(super) struct CollDelta {
    pub(super) changed: Changed,
    /// The shard's record count after the delta (its max ordinal + 1).
    pub(super) records: u32,
    /// The added records, record `k` holding addition `k`; its `records`
    /// is the number of additions.
    pub(super) data: CollShard,
}

/// Reads the shard count and data of a type the state holds, whose state
/// is `old` at position `index`, and checks them against it and against
/// the reader's `limit` on max ordinals. Errors name the type, and the
/// shard when the failure is in a shard's data. The boolean reports
/// whether the loaded schema omitted any of the delta's fields.
pub(super) fn read_type<R: Read>(
    input: &mut BlobInput<R>,
    index: usize,
    old: &TypeState,
    schema: &Schema,
    shard_count: usize,
    limit: u32,
) -> Result<(TypeDelta, bool), DecodeError> {
    let in_type = |shard: Option<usize>| {
        move |err: DecodeError| err.in_type(schema.name(), shard.map(|s| s as u32))
    };
    if schema.kind() != old.kind() {
        return Err(DecodeError::Corrupt("a delta changes the kind of a type"))
            .map_err(in_type(None));
    }
    let type_max = if shard_count > 1 {
        let max = read_max_ordinal(input).map_err(in_type(None))?;
        check_ordinal_limit(max, 0, 1, limit).map_err(in_type(None))?;
        Some(max)
    } else {
        None
    };
    let mut dropped_fields = false;
    let shards = match (schema, old) {
        (Schema::Object(blob_schema), TypeState::Object(state)) => {
            let map = field_map(blob_schema, state.schema());
            dropped_fields = map.iter().flatten().count() < blob_schema.fields().len();
            let mut shards = Vec::with_capacity(shard_count.min(EAGER_ENTRIES));
            for i in 0..shard_count {
                let shard = read_object_shard(input, blob_schema, state.schema(), &map)
                    .and_then(|shard| {
                        check_ordinal_limit(shard.records.checked_sub(1), i, shard_count, limit)?;
                        Ok(shard)
                    })
                    .map_err(in_type(Some(i)))?;
                shards.push(shard);
            }
            ShardDeltas::Object(shards)
        }
        _ => {
            let mut shards = Vec::with_capacity(shard_count.min(EAGER_ENTRIES));
            for i in 0..shard_count {
                let shard = read_coll_shard(input, schema)
                    .and_then(|shard| {
                        check_ordinal_limit(shard.records.checked_sub(1), i, shard_count, limit)?;
                        Ok(shard)
                    })
                    .map_err(in_type(Some(i)))?;
                shards.push(shard);
            }
            ShardDeltas::Coll(shards)
        }
    };
    let max_ordinal = type_max.unwrap_or_else(|| shards.records(0).checked_sub(1));
    let delta = finish(index, old, shards, max_ordinal).map_err(in_type(None))?;
    Ok((delta, dropped_fields))
}

/// Checks the shards' max ordinals against the type's and against what the
/// old state and the additions need, and computes the populated ordinals
/// after the delta.
fn finish(
    index: usize,
    old: &TypeState,
    mut shards: ShardDeltas,
    max_ordinal: Option<Ordinal>,
) -> Result<TypeDelta, DecodeError> {
    let n = shards.len();
    let shift = n.trailing_zeros();
    let global = |shard: usize, o: u32| -> u64 { u64::from(o) << shift | shard as u64 };

    // Only previous records and additions can need storage. A producer
    // can reserve and then drop a record in one cycle. Keep the declared
    // maximum for callers without allocating the trailing holes.
    let old_last = old.populated_ordinals().last();
    let mut highest_added = None;
    for i in 0..n {
        if let Some(&last) = shards.ordinals(i).added.last() {
            highest_added = highest_added.max(Some(global(i, last)));
        }
    }
    let bound = highest_added.max(old_last.map(u64::from));
    let stored_max = max_ordinal.map(u64::from).min(bound).map(|v| v as u32);
    // Each shard has room for the type's ordinals that fall in it, and no
    // more (Java writes exactly those).
    let mut shard_records = Vec::with_capacity(n);
    for i in 0..n {
        let room = |max: Option<u32>| {
            max.and_then(|m| m.checked_sub(i as u32))
                .map_or(0, |last| (last >> shift) + 1)
        };
        let records = shards.records(i);
        if records > room(max_ordinal) {
            return Err(DecodeError::Corrupt(
                "a shard's max ordinal is beyond its type's",
            ));
        }
        let kept = records.min(room(stored_max));
        if kept != records {
            match &mut shards {
                ShardDeltas::Object(s) => s[i].records = kept,
                ShardDeltas::Coll(s) => s[i].records = kept,
            }
        }
        shard_records.push(kept);
    }

    // The populated ordinals: the old ones, less the removed, plus the
    // added, as Java's populated-ordinal listener computes them. The words
    // are allocated zeroed (a sparse type's stay untouched) and the old
    // ones copied over.
    let need = stored_max.map_or(0, |m| (m >> 6) as usize + 1);
    let old_words = old.populated_ordinals().words();
    let mut words: Vec<u64> =
        packed::try_zeroed(need.max(old_words.len())).ok_or_else(super::out_of_memory)?;
    words[..old_words.len()].copy_from_slice(old_words);
    // Counted as bits change, not by reading every word again.
    let mut populated_len = old.populated_ordinals().len();
    let touched_count: usize = (0..n)
        .map(|i| shards.ordinals(i).removed.len() + shards.ordinals(i).added.len())
        .sum();
    // The ordinals removed or added, ascending and distinct. In a dense
    // type, as bits over the same range read back in order: O(words +
    // ordinals), no sort. In a sparse one, where that would read every
    // word of a large, mostly untouched range, sorted: O(ordinals log
    // ordinals).
    let dense = touched_count.saturating_mul(16) >= words.len();
    let mut touched_bits = if dense {
        vec![0u64; words.len()]
    } else {
        Vec::new()
    };
    let mut touched = Vec::with_capacity(touched_count);
    for i in 0..n {
        let changed = shards.ordinals(i);
        for &o in &changed.removed {
            // A removed ordinal beyond the range held no record before or
            // after.
            let g = global(i, o);
            let w = (g >> 6) as usize;
            if w < words.len() {
                populated_len -= (words[w] >> (g & 63) & 1) as usize;
                words[w] &= !(1 << (g & 63));
                if dense {
                    touched_bits[w] |= 1 << (g & 63);
                } else {
                    touched.push(g as u32);
                }
            }
        }
        for &o in &changed.added {
            // Below the shard's record count, which is within the type's
            // max ordinal: the word exists.
            let g = global(i, o);
            populated_len += (!words[(g >> 6) as usize] >> (g & 63) & 1) as usize;
            words[(g >> 6) as usize] |= 1 << (g & 63);
            if dense {
                touched_bits[(g >> 6) as usize] |= 1 << (g & 63);
            } else {
                touched.push(g as u32);
            }
        }
    }
    if dense {
        for (w, &bits) in touched_bits.iter().enumerate() {
            let mut bits = bits;
            while bits != 0 {
                touched.push((w as u32) << 6 | bits.trailing_zeros());
                bits &= bits - 1;
            }
        }
    } else {
        touched.sort_unstable();
        touched.dedup();
    }
    // A record the delta neither removes nor keeps room for is corrupt
    // data (Java's max ordinal covers every record it keeps).
    let beyond_max = words[need..].iter().any(|&w| w != 0)
        || stored_max.is_some_and(|m| {
            let keep = (m & 63) + 1;
            keep < 64 && words[need - 1] >> keep != 0
        });
    if beyond_max {
        return Err(DecodeError::Corrupt(
            "a record the delta keeps is beyond its type's max ordinal",
        ));
    }
    // Nothing beyond the max ordinal: trimming clears no bit.
    let populated =
        OrdinalSet::from_counted_words(ordinals::trim(words, max_ordinal), populated_len);
    check_shard_bounds(&populated, &shard_records)?;
    Ok(TypeDelta {
        index,
        shards,
        max_ordinal,
        populated,
        touched: touched.into_boxed_slice(),
        old_last,
    })
}

/// For each field of the state's schema, the position of the field of the
/// same name and type in the delta's schema, if any. A field the delta
/// does not carry reads null in added records; a field only the delta has
/// is dropped. References match whatever type they refer to, as in Go;
/// Java matches by name alone.
///
/// O(fields): the schemas come from blobs, and a schema may have 32,767
/// fields, so the names are not compared pairwise.
fn field_map(delta: &ObjectSchema, state: &ObjectSchema) -> Vec<Option<usize>> {
    let (from, to) = (delta.fields(), state.fields());
    let same_kind =
        |i: usize, f: &Field| FieldKind::of(from[i].field_type()) == FieldKind::of(f.field_type());
    // Usually the delta has the state's fields, in the same order.
    if from.len() == to.len() && from.iter().zip(to).all(|(d, s)| d.name() == s.name()) {
        return to
            .iter()
            .enumerate()
            .map(|(i, f)| same_kind(i, f).then_some(i))
            .collect();
    }
    // A schema's field names are distinct.
    let by_name: HashMap<&str, usize> = from
        .iter()
        .enumerate()
        .map(|(i, d)| (d.name(), i))
        .collect();
    to.iter()
        .map(|f| {
            let i = *by_name.get(f.name())?;
            same_kind(i, f).then_some(i)
        })
        .collect()
}

/// Reads a list of strictly ascending shard ordinals in Hollow's
/// gap-encoded form (Java's `GapEncodedVariableLengthIntegerReader`): a
/// byte count, then each ordinal's distance from the previous one (from 0
/// for the first) as a variable-length integer.
fn read_ordinals<R: Read>(input: &mut BlobInput<R>) -> Result<Box<[u32]>, DecodeError> {
    let n = read_length(input)?;
    let n = usize::try_from(n).map_err(|_| DecodeError::Corrupt("ordinal list too long"))?;
    let bytes = input.read_bytes(n)?;
    // Each ordinal ends with a byte whose high bit is clear.
    let count = bytes.iter().filter(|&&b| b & 0x80 == 0).count();
    let mut out = Vec::with_capacity(count);
    let mut current: u64 = 0;
    let mut gap: u64 = 0;
    let mut len = 0;
    for &b in &bytes {
        gap = gap << 7 | u64::from(b & 0x7f);
        len += 1;
        if len > 5 {
            return Err(DecodeError::Corrupt("malformed ordinal list"));
        }
        if b & 0x80 != 0 {
            continue;
        }
        if gap == 0 && !out.is_empty() {
            return Err(DecodeError::Corrupt("an ordinal list repeats an ordinal"));
        }
        current += gap;
        if current > i32::MAX as u64 {
            return Err(DecodeError::Corrupt("ordinal out of range"));
        }
        out.push(current as u32);
        (gap, len) = (0, 0);
    }
    if len != 0 {
        return Err(DecodeError::Corrupt("malformed ordinal list"));
    }
    Ok(out.into_boxed_slice())
}

/// Reads a shard's max ordinal and the ordinals it removes and adds; the
/// added ones are within the max ordinal.
fn read_shard_head<R: Read>(input: &mut BlobInput<R>) -> Result<(u32, Changed), DecodeError> {
    let records = record_count(read_max_ordinal(input)?);
    let removed = read_ordinals(input)?;
    let added = read_ordinals(input)?;
    if added.last().is_some_and(|&a| a >= records) {
        return Err(DecodeError::Corrupt(
            "an added ordinal beyond its shard's max ordinal",
        ));
    }
    Ok((records, Changed { removed, added }))
}

/// Reads one object shard of a delta: `blob_schema` describes its records,
/// `map` where each field of the state's schema is among them.
fn read_object_shard<R: Read>(
    input: &mut BlobInput<R>,
    blob_schema: &ObjectSchema,
    state_schema: &ObjectSchema,
    map: &[Option<usize>],
) -> Result<ObjectDelta, DecodeError> {
    let (records, changed) = read_shard_head(input)?;
    let added = changed.added.len() as u64;
    let blob_fields = blob_schema.fields();
    let mut widths = Vec::with_capacity(blob_fields.len());
    let mut offsets = Vec::with_capacity(blob_fields.len());
    let mut bits_per_record = 0u64;
    for _ in blob_fields {
        let w = read_width(input, MAX_FIELD_BITS)?;
        widths.push(w);
        offsets.push(bits_per_record);
        bits_per_record += u64::from(w);
    }
    let fixed = PackedArray::read_from(input)?;
    // At most 2^31 additions (the list's ordinals are distinct and below
    // 2^31) of at most 64 * 2^15 bits: no overflow.
    if added * bits_per_record > fixed.bit_len() {
        return Err(DecodeError::Corrupt(
            "fixed-length data shorter than its records",
        ));
    }
    // Where each blob field goes in the state's schema.
    let mut target = vec![None; blob_fields.len()];
    for (state_field, blob_field) in map.iter().enumerate() {
        if let Some(b) = *blob_field {
            target[b] = Some(state_field);
        }
    }
    let state_fields = state_schema.fields();
    let mut fields = vec![None; state_fields.len()];
    let mut var_data: Vec<Box<[u8]>> = vec![Box::default(); state_fields.len()];
    for (b, &t) in target.iter().enumerate() {
        let n = read_length(input)?;
        let Some(t) = t else {
            input.skip(n)?;
            continue;
        };
        let kind = FieldKind::of(state_fields[t].field_type());
        fields[t] = Some(FieldLayout::new(kind, offsets[b], widths[b]));
        if kind.is_var() {
            let n = usize::try_from(n)
                .map_err(|_| DecodeError::Corrupt("variable-length data too large"))?;
            var_data[t] = input.read_bytes(n)?.into_boxed_slice();
        } else {
            input.skip(n)?;
        }
    }
    for (layout, data) in fields.iter().zip(&var_data) {
        if let Some(layout) = layout {
            check_var_ends(&fixed, bits_per_record, layout, data, added)?;
        }
    }
    Ok(ObjectDelta {
        changed,
        records,
        bits_per_record,
        fields: fields.into(),
        fixed,
        var_data: var_data.into(),
    })
}

/// Reads one list, set or map shard of a delta.
fn read_coll_shard<R: Read>(
    input: &mut BlobInput<R>,
    schema: &Schema,
) -> Result<CollDelta, DecodeError> {
    let (records, changed) = read_shard_head(input)?;
    let added = changed.added.len() as u64;
    let CollWidths {
        ptr_bits,
        size_bits,
        unit_bits,
        key_bits,
    } = read_coll_widths(input, schema)?;
    // The total of the state after the delta, which the result does not
    // need: it is counted from the kept and added records.
    read_length(input)?;
    let data = CollShard {
        records: changed.added.len() as u32,
        ptr_bits,
        size_bits,
        unit_bits,
        key_bits,
        headers: PackedArray::read_from(input)?,
        units: PackedArray::read_from(input)?,
    };
    let header_bits = u64::from(ptr_bits + size_bits);
    if added * header_bits > data.headers.bit_len() {
        return Err(DecodeError::Corrupt(
            "collection headers shorter than their records",
        ));
    }
    // The pointers must not decrease and must stay within the units, and a
    // set or map holds at most one element per bucket. The loop is bounded
    // by the additions, each of which took a byte of the data.
    let mut limit = data.units.bit_len();
    if unit_bits > 0 {
        limit /= u64::from(unit_bits);
    }
    let mut prev = 0;
    for o in 0..changed.added.len() as u32 {
        let end = data.end(o);
        if end < prev || end > limit {
            return Err(DecodeError::Corrupt(
                "collection pointers out of order or beyond the data",
            ));
        }
        if size_bits > 0 && data.size(o) > end - prev {
            return Err(DecodeError::Corrupt(
                "a set or map holds more elements than buckets",
            ));
        }
        prev = end;
    }
    Ok(CollDelta {
        changed,
        records,
        data,
    })
}

/// Skips the data of a type the state does not hold.
pub(super) fn skip_type<R: Read>(
    input: &mut BlobInput<R>,
    schema: &Schema,
    shard_count: usize,
) -> Result<(), DecodeError> {
    load::skip_type(input, schema, shard_count, Blob::Delta)
}

/// Whether a type delta changes nothing: no shard removes or adds, and the
/// shard layout and max ordinal are the old state's.
pub(super) fn is_noop(delta: &TypeDelta, old: &TypeState) -> bool {
    let n = delta.shards.len();
    n as u32 == old.shard_count()
        && delta.max_ordinal == old.max_ordinal()
        && (0..n).all(|i| delta.shards.ordinals(i).is_empty())
        && (0..n).all(|i| Some(delta.shards.records(i)) == old_shard_records(old, i))
}

/// The record count of shard `i` of `old`.
pub(super) fn old_shard_records(old: &TypeState, i: usize) -> Option<u32> {
    match old {
        TypeState::Object(s) => s.shards().get(i).map(|s| s.records),
        TypeState::List(s) => s.coll().shards().get(i).map(|s| s.records),
        TypeState::Set(s) => s.coll().shards().get(i).map(|s| s.records),
        TypeState::Map(s) => s.coll().shards().get(i).map(|s| s.records),
    }
}
