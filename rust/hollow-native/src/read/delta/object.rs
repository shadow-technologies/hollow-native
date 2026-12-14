// SPDX-License-Identifier: Apache-2.0

//! Rebuilding an object shard from the old shard and a shard delta
//! (Java's `HollowObjectDeltaApplicator`), and redistributing an object
//! type's records over another number of shards (Java's
//! `HollowObjectTypeReshardingStrategy`).
//!
//! The shard is written in ordinal order. The ordinals the delta removes
//! or adds (its *events*) split the old shard into runs of records that are
//! copied as they are: when every field keeps its width, a run is one bit
//! copy of the fixed-length data, one byte copy per `string` or `bytes`
//! field, and a constant shift of those fields' end offsets; when a width
//! changes, each record is re-encoded field by field, null all-ones values
//! remapped to the new width. Added records come from the delta, one per
//! addition. A removed record's data is dropped at once (Java keeps it
//! until the next delta, as a ghost record readers may still be reading;
//! here the old state keeps it for them). Holes, the ordinals that hold no
//! record, are written as empty records that repeat the end offsets.

use std::sync::Arc;

use super::parse::ObjectDelta;
use super::{bits_needed, out_of_memory};
use crate::blob::DecodeError;
use crate::packed::{PackedArray, PackedArrayMut};
use crate::read::object::{FieldLayout, ObjectShard, ObjectState};
use crate::read::{Ordinal, OrdinalSet};

/// Applies `delta` to `old`, of whose records the first `cover` may be
/// populated (the others are holes, not copied). A shard the delta does
/// not change is returned as it is, shared.
pub(super) fn apply(
    old: &Arc<ObjectShard>,
    delta: &ObjectDelta,
    cover: u32,
) -> Result<Arc<ObjectShard>, DecodeError> {
    let events = delta.changed.events();
    if events.is_empty() && delta.records == old.records {
        return Ok(Arc::clone(old));
    }
    let added = &delta.changed.added;
    let copied = cover.min(old.records).min(delta.records);
    let fields = old.fields.len();

    // The layout: the delta's widths for the fields it carries, the old
    // ones for the others, and every variable-length field wide enough for
    // its bytes, which are sized exactly: those of the copied records plus
    // those of the added ones.
    let mut layout = Vec::with_capacity(fields);
    let mut totals = vec![0u64; fields];
    let mut offset = 0;
    let mut fast = true;
    for f in 0..fields {
        let src = &old.fields[f];
        let mut width = delta.fields[f].map_or(src.width, |l| l.width);
        if src.kind.is_var() {
            let mut total = if copied > 0 {
                var_end(old, copied - 1, f)
            } else {
                0
            };
            for &e in events.iter().take_while(|&&e| e < copied) {
                total -= var_end(old, e, f) - var_start(old, e, f);
            }
            if let (Some(l), Some(last)) = (&delta.fields[f], added.len().checked_sub(1)) {
                total += end_offset(&delta.fixed, delta.bits_per_record, l, last as u32);
            }
            width = width.max(bits_needed(total) + 1);
            totals[f] = total;
        }
        layout.push(FieldLayout::new(src.kind, offset, width));
        offset += u64::from(width);
        fast &= width == src.width;
    }
    let mut b = Builder::new(layout, offset, delta.records, &totals)?;
    let delta_fields = &delta.fields[..];
    let delta_map = RecordMap::new(delta_fields.iter().map(Option::as_ref), &b.fields);
    let old_map = (!fast).then(|| RecordMap::new(old.fields.iter().map(Some), &b.fields));

    let mut next = 0;
    let mut add = 0;
    for &e in &events {
        if e >= delta.records {
            break;
        }
        b.fill(old, old_map.as_ref(), next, e, copied);
        if added.get(add) == Some(&e) {
            b.copy_record(
                Source {
                    fixed: &delta.fixed,
                    bits_per_record: delta.bits_per_record,
                    fields: delta_fields,
                    var_data: &delta.var_data,
                },
                &delta_map,
                add as u32,
                e,
            );
            add += 1;
        } else {
            b.write_empty(e);
        }
        next = e + 1;
    }
    b.fill(old, old_map.as_ref(), next, delta.records, copied);
    Ok(Arc::new(b.finish()))
}

/// Where record `o` of `shard`'s variable-length field `f` starts in its
/// bytes: where the previous record's ends.
fn var_start(shard: &ObjectShard, o: u32, f: usize) -> u64 {
    if o == 0 { 0 } else { var_end(shard, o - 1, f) }
}

/// Where record `o` of `shard`'s variable-length field `f` ends.
fn var_end(shard: &ObjectShard, o: u32, f: usize) -> u64 {
    end_offset(&shard.fixed, shard.bits_per_record, &shard.fields[f], o)
}

/// The end offset, without its null bit, of the variable-length field laid
/// out as `layout` in record `o` of `fixed`.
fn end_offset(fixed: &PackedArray, bits_per_record: u64, layout: &FieldLayout, o: u32) -> u64 {
    fixed.get(u64::from(o) * bits_per_record + layout.offset, layout.width) & !layout.null_bit
}

/// Records of one field layout to copy into a shard being built: an old
/// shard's, or a delta's added records. A field it does not carry is
/// `None` and is written null.
#[derive(Clone, Copy)]
struct Source<'a> {
    fixed: &'a PackedArray,
    bits_per_record: u64,
    fields: &'a [Option<FieldLayout>],
    var_data: &'a [Box<[u8]>],
}

/// How a record of one field layout is written in another: runs of fields
/// whose bits are copied as they are, and the fields re-encoded one by one
/// (variable-length end offsets, fields whose width changes, fields the
/// source does not carry).
struct RecordMap {
    /// `(source offset, target offset, bits)`.
    runs: Vec<(u64, u64, u64)>,
    fields: Vec<usize>,
}

impl RecordMap {
    fn new<'a>(src: impl Iterator<Item = Option<&'a FieldLayout>>, dst: &[FieldLayout]) -> Self {
        let mut map = RecordMap {
            runs: Vec::new(),
            fields: Vec::new(),
        };
        for (f, (s, d)) in src.zip(dst).enumerate() {
            match s {
                Some(s) if !d.kind.is_var() && s.width == d.width => {
                    let n = u64::from(s.width);
                    match map.runs.last_mut() {
                        _ if n == 0 => {}
                        Some(r) if r.0 + r.2 == s.offset && r.1 + r.2 == d.offset => r.2 += n,
                        _ => map.runs.push((s.offset, d.offset, n)),
                    }
                }
                _ => map.fields.push(f),
            }
        }
        map
    }
}

/// A shard being written record by record, in ordinal order.
struct Builder {
    fields: Box<[FieldLayout]>,
    bits_per_record: u64,
    records: u32,
    fixed: PackedArrayMut,
    /// The bytes of each field, with room for exactly what will be written.
    var_data: Vec<Vec<u8>>,
    /// The variable-length fields.
    var_fields: Vec<usize>,
}

impl Builder {
    fn new(
        fields: Vec<FieldLayout>,
        bits_per_record: u64,
        records: u32,
        var_totals: &[u64],
    ) -> Result<Self, DecodeError> {
        let fixed = PackedArrayMut::try_new(bits_per_record * u64::from(records))
            .ok_or_else(out_of_memory)?;
        // The totals are bytes of the old shard and of the delta: memory
        // that exists.
        let var_data = var_totals
            .iter()
            .map(|&n| Vec::with_capacity(n as usize))
            .collect();
        let var_fields = (0..fields.len())
            .filter(|&f| fields[f].kind.is_var())
            .collect();
        Ok(Builder {
            fields: fields.into(),
            bits_per_record,
            records,
            fixed,
            var_data,
            var_fields,
        })
    }

    /// The bytes written so far for field `f`.
    fn written(&self, f: usize) -> u64 {
        self.var_data[f].len() as u64
    }

    /// Writes the ordinals `lo..hi`, which are not events: those below
    /// `copied` are copied from `old`, the others are holes.
    fn fill(
        &mut self,
        old: &ObjectShard,
        old_map: Option<&RecordMap>,
        lo: u32,
        hi: u32,
        copied: u32,
    ) {
        let end = hi.min(copied);
        if lo < end {
            match old_map {
                None => self.copy_run(old, lo, end),
                Some(map) => self.copy_run_slow(old, map, lo, end),
            }
        }
        self.write_holes(lo.max(end), hi);
    }

    /// Writes holes at the ordinals `lo..hi`. A hole is all zeros but for
    /// its end offsets, which are the bytes written so far: nothing to
    /// write in the zeroed array while those are 0 (a shard without
    /// variable-length fields, or a sparse one before its first bytes), and
    /// otherwise the same record repeated, written word-wise.
    fn write_holes(&mut self, lo: u32, hi: u32) {
        if lo >= hi || self.var_fields.iter().all(|&f| self.written(f) == 0) {
            return;
        }
        self.write_empty(lo);
        let bpr = self.bits_per_record;
        self.fixed
            .repeat(u64::from(lo) * bpr, bpr, u64::from(hi - lo - 1));
    }

    /// Copies `old`'s records `lo..hi` to the same ordinals when every
    /// field keeps its width. Their bytes are contiguous in `old` and stay
    /// contiguous, so they move in one copy per field, and their end
    /// offsets shift by a constant.
    fn copy_run(&mut self, old: &ObjectShard, lo: u32, hi: u32) {
        let bpr = self.bits_per_record;
        let (lo64, n) = (u64::from(lo), u64::from(hi - lo));
        // A string table holds just end offsets. Move and adjust two in
        // one read and write when the pair fits the packed 56-bit window.
        if bpr <= 28 && self.fields.len() == 1 && !self.var_fields.is_empty() {
            let (start, end) = (var_start(old, lo, 0), var_end(old, hi - 1, 0));
            let shift = self.written(0).wrapping_sub(start);
            self.var_data[0].extend_from_slice(&old.var_data[0][start as usize..end as usize]);
            let mut at = lo64 * bpr;
            if shift == 0 {
                self.fixed.copy_bits(&old.fixed, at, at, n * bpr);
                return;
            }
            // Both adjusted offsets fit below their null bit by construction.
            // Thus neither a carry nor a borrow crosses the field boundary,
            // even for a negative shift represented modulo 2^64.
            let pair = shift.wrapping_add(shift << bpr);
            let width = (2 * bpr) as u32;
            for _ in 0..n / 2 {
                self.fixed
                    .set(at, width, old.fixed.get(at, width).wrapping_add(pair));
                at += 2 * bpr;
            }
            if n % 2 != 0 {
                let width = bpr as u32;
                self.fixed
                    .set(at, width, old.fixed.get(at, width).wrapping_add(shift));
            }
            return;
        }
        self.fixed
            .copy_bits(&old.fixed, lo64 * bpr, lo64 * bpr, n * bpr);
        for &f in &self.var_fields {
            let (start, end) = (var_start(old, lo, f), var_end(old, hi - 1, f));
            let shift = self.var_data[f].len() as i64 - start as i64;
            self.var_data[f].extend_from_slice(&old.var_data[f][start as usize..end as usize]);
            let l = &self.fields[f];
            self.fixed
                .add_many(lo64 * bpr + l.offset, l.width, bpr, shift, n);
        }
    }

    /// Copies `old`'s records `lo..hi` to the same ordinals when a width
    /// changes: the bytes still move in one copy per field, and each record
    /// is re-encoded as `map` says.
    fn copy_run_slow(&mut self, old: &ObjectShard, map: &RecordMap, lo: u32, hi: u32) {
        // Per field: what to add to an old end offset to get the new one.
        let mut shift = vec![0u64; self.fields.len()];
        for &f in &self.var_fields {
            let (start, end) = (var_start(old, lo, f), var_end(old, hi - 1, f));
            shift[f] = (self.var_data[f].len() as u64).wrapping_sub(start);
            self.var_data[f].extend_from_slice(&old.var_data[f][start as usize..end as usize]);
        }
        let (sbpr, dbpr) = (old.bits_per_record, self.bits_per_record);
        for o in u64::from(lo)..u64::from(hi) {
            let (sb, db) = (o * sbpr, o * dbpr);
            for &(src, dst, n) in &map.runs {
                self.fixed.copy_bits(&old.fixed, sb + src, db + dst, n);
            }
            for &f in &map.fields {
                let (s, l) = (&old.fields[f], &self.fields[f]);
                let v = old.fixed.get(sb + s.offset, s.width);
                let v = if l.kind.is_var() {
                    let end = (v & !s.null_bit).wrapping_add(shift[f]);
                    if v & s.null_bit != 0 {
                        end | l.null_bit
                    } else {
                        end
                    }
                } else if v == s.mask {
                    l.mask
                } else {
                    v
                };
                self.fixed.set(db + l.offset, l.width, v);
            }
        }
    }

    /// Copies record `rec` of `src` to ordinal `o` as `map` says,
    /// re-encoding nulls and end offsets for the new widths.
    fn copy_record(&mut self, src: Source<'_>, map: &RecordMap, rec: u32, o: Ordinal) {
        let sb = u64::from(rec) * src.bits_per_record;
        let db = u64::from(o) * self.bits_per_record;
        for &(s, d, n) in &map.runs {
            self.fixed.copy_bits(src.fixed, sb + s, db + d, n);
        }
        for &f in &map.fields {
            let l = self.fields[f];
            let at = db + l.offset;
            let Some(s) = &src.fields[f] else {
                self.write_null(f, at);
                continue;
            };
            let v = src.fixed.get(sb + s.offset, s.width);
            if !l.kind.is_var() {
                self.fixed
                    .set(at, l.width, if v == s.mask { l.mask } else { v });
            } else if v & s.null_bit != 0 {
                self.write_null(f, at);
            } else {
                let start = if rec == 0 {
                    0
                } else {
                    src.fixed.get(sb - src.bits_per_record + s.offset, s.width) & !s.null_bit
                };
                self.var_data[f].extend_from_slice(&src.var_data[f][start as usize..v as usize]);
                let written = self.written(f);
                self.fixed.set(at, l.width, written);
            }
        }
    }

    /// Writes a null field `f` at bit `at`.
    fn write_null(&mut self, f: usize, at: u64) {
        let l = self.fields[f];
        let v = if l.kind.is_var() {
            l.null_bit | self.written(f)
        } else {
            l.mask
        };
        self.fixed.set(at, l.width, v);
    }

    /// Writes a hole at ordinal `o`: only its end offsets matter, which
    /// keep the offsets of the records after it non-decreasing.
    fn write_empty(&mut self, o: Ordinal) {
        let base = u64::from(o) * self.bits_per_record;
        for i in 0..self.var_fields.len() {
            let f = self.var_fields[i];
            let l = self.fields[f];
            let v = l.null_bit | self.written(f);
            self.fixed.set(base + l.offset, l.width, v);
        }
    }

    fn finish(self) -> ObjectShard {
        ObjectShard {
            records: self.records,
            bits_per_record: self.bits_per_record,
            fields: self.fields,
            fixed: self.fixed.freeze(),
            // Sized exactly: no reallocation (a corrupt delta's null
            // records may leave room unused, which this gives back).
            var_data: self
                .var_data
                .into_iter()
                .map(Vec::into_boxed_slice)
                .collect(),
        }
    }
}

/// Redistributes `old`'s records over `n` shards, the populated ones only
/// (`populated` are its populated ordinals): the shards a delta with `n`
/// shards applies to. Each field is as wide as its widest old shard's,
/// variable-length fields wide enough for their bytes.
pub(super) fn reshard(
    old: &ObjectState,
    populated: &OrdinalSet,
    n: usize,
) -> Result<Vec<Arc<ObjectShard>>, DecodeError> {
    let old_shards = old.shards();
    let first = &old_shards[0];
    let fields = first.fields.len();
    let mut widths = vec![0; fields];
    for shard in old_shards {
        for (w, l) in widths.iter_mut().zip(&shard.fields) {
            *w = (*w).max(l.width);
        }
    }
    let sources: Vec<Vec<Option<FieldLayout>>> = old_shards
        .iter()
        .map(|s| s.fields.iter().copied().map(Some).collect())
        .collect();
    let old_mask = old_shards.len() as u32 - 1;
    let old_shift = old_shards.len().trailing_zeros();
    // The old record at ordinal `g`, if it is populated.
    let locate = |g: Ordinal| -> Option<(usize, u32)> {
        populated
            .contains(g)
            .then_some(((g & old_mask) as usize, g >> old_shift))
    };
    let shift = n.trailing_zeros();
    let mut out = Vec::with_capacity(n);
    for s in 0..n as u32 {
        // Records up to the last populated ordinal: those after it are
        // holes, which need no room.
        let records = populated
            .last()
            .filter(|&last| last >= s)
            .map_or(0, |last| ((last - s) >> shift) + 1);
        let global = |o: u32| o << shift | s;
        let mut totals = vec![0u64; fields];
        for o in 0..records {
            if let Some((os, oo)) = locate(global(o)) {
                for (f, total) in totals.iter_mut().enumerate() {
                    if first.fields[f].kind.is_var() {
                        let shard = &old_shards[os];
                        *total += var_end(shard, oo, f) - var_start(shard, oo, f);
                    }
                }
            }
        }
        let mut layout = Vec::with_capacity(fields);
        let mut offset = 0;
        for f in 0..fields {
            let kind = first.fields[f].kind;
            let mut width = widths[f];
            if kind.is_var() {
                width = width.max(bits_needed(totals[f]) + 1);
            }
            layout.push(FieldLayout::new(kind, offset, width));
            offset += u64::from(width);
        }
        let mut b = Builder::new(layout, offset, records, &totals)?;
        let maps: Vec<RecordMap> = sources
            .iter()
            .map(|src| RecordMap::new(src.iter().map(Option::as_ref), &b.fields))
            .collect();
        for o in 0..records {
            match locate(global(o)) {
                Some((os, oo)) => {
                    let shard = &old_shards[os];
                    let src = Source {
                        fixed: &shard.fixed,
                        bits_per_record: shard.bits_per_record,
                        fields: &sources[os],
                        var_data: &shard.var_data,
                    };
                    b.copy_record(src, &maps[os], oo, o);
                }
                None => b.write_empty(o),
            }
        }
        out.push(Arc::new(b.finish()));
    }
    Ok(out)
}
