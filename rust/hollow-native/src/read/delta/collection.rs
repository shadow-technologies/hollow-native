// SPDX-License-Identifier: Apache-2.0

//! Rebuilding a list, set or map shard from the old shard and a shard delta
//! (Java's `HollowListDeltaApplicator`, `HollowSetDeltaApplicator` and
//! `HollowMapDeltaApplicator`), and redistributing a collection type's
//! records over another number of shards.
//!
//! As for objects ([`super::object`]), the shard is written in ordinal
//! order, runs of kept records copied in bulk (their units in one bit copy,
//! their end pointers shifted by a constant) when the widths do not change
//! and re-encoded when they do. Set and map buckets are copied verbatim,
//! empty ones included, so that bucket order, which iteration and the
//! checksum observe, survives; when the key width changes, the all-ones
//! key that marks an empty bucket is re-encoded at the new width.

use std::sync::Arc;

use super::parse::CollDelta;
use super::{bits_needed, out_of_memory};
use crate::blob::DecodeError;
use crate::packed::{PackedArrayMut, width_mask};
use crate::read::collection::{CollShard, CollState};
use crate::read::{Ordinal, OrdinalSet};

/// Applies `delta` to `old`, of whose records the first `cover` may be
/// populated (the others are holes, not copied). A shard the delta does
/// not change is returned as it is, shared.
pub(super) fn apply(
    old: &Arc<CollShard>,
    delta: &CollDelta,
    cover: u32,
) -> Result<Arc<CollShard>, DecodeError> {
    let events = delta.changed.events();
    if events.is_empty() && delta.records == old.records {
        return Ok(Arc::clone(old));
    }
    let d = &delta.data;
    let copied = cover.min(old.records).min(delta.records);

    // The exact unit count: the copied records' units plus the added ones'.
    let mut total = if copied > 0 { old.end(copied - 1) } else { 0 };
    for &e in events.iter().take_while(|&&e| e < copied) {
        total -= old.span(e).1;
    }
    if let Some(last) = d.records.checked_sub(1) {
        total += d.end(last);
    }
    let mut b = Builder::new(
        CollShard {
            records: delta.records,
            ptr_bits: d.ptr_bits.max(bits_needed(total)),
            size_bits: d.size_bits,
            unit_bits: d.unit_bits,
            key_bits: d.key_bits,
            headers: Default::default(),
            units: Default::default(),
        },
        total,
    )?;
    let fast = old.ptr_bits == b.out.ptr_bits
        && old.size_bits == b.out.size_bits
        && old.unit_bits == b.out.unit_bits
        && old.key_bits == b.out.key_bits;

    let added = &delta.changed.added;
    let mut next = 0;
    let mut add = 0;
    for &e in &events {
        if e >= delta.records {
            break;
        }
        b.fill(old, fast, next, e, copied);
        if added.get(add) == Some(&e) {
            b.copy_record(d, add as u32, e);
            add += 1;
        } else {
            b.write_header(e, 0);
        }
        next = e + 1;
    }
    b.fill(old, fast, next, delta.records, copied);
    Ok(Arc::new(b.finish()))
}

/// The bits of a header (end pointer and size) of `shard`.
fn header_bits(shard: &CollShard) -> u64 {
    u64::from(shard.ptr_bits + shard.size_bits)
}

/// Re-encodes a unit of `src` for `dst`: the key's all-ones empty-bucket
/// marker becomes all ones of the new key width, and the value moves with
/// the key's width. A list's unit (key width 0) is an element ordinal,
/// unchanged: only a list has a key width of 0, since the loader refuses a
/// set element or map key width of 0 (`read_coll_widths`), and every shard
/// built here takes its widths from loaded ones.
fn translate_unit(v: u64, src: &CollShard, dst: &CollShard) -> u64 {
    if src.key_bits == 0 {
        return v;
    }
    let mask = width_mask(src.key_bits);
    let (key, value) = (v & mask, v >> src.key_bits);
    let key = if key == mask {
        width_mask(dst.key_bits)
    } else {
        key
    };
    // A unit is at most 64 bits, so the key is narrower than 64.
    key | value << dst.key_bits
}

/// A collection shard being written record by record, in ordinal order.
struct Builder {
    /// The shard's widths and record count; its arrays are built in
    /// `headers` and `units`.
    out: CollShard,
    headers: PackedArrayMut,
    units: PackedArrayMut,
    /// The units written so far.
    written: u64,
    /// The units the shard has room for.
    total: u64,
}

impl Builder {
    /// A builder of `out`'s shape for `total` units. Its headers may be
    /// wider than 64 bits (see [`CollShard`]): each part is at most 64, and
    /// the pointers hold `total`.
    fn new(out: CollShard, total: u64) -> Result<Self, DecodeError> {
        debug_assert!(out.ptr_bits <= 64 && out.size_bits <= 64);
        debug_assert!(bits_needed(total) <= out.ptr_bits);
        let headers = PackedArrayMut::try_new(header_bits(&out) * u64::from(out.records))
            .ok_or_else(out_of_memory)?;
        // The units are those of the old shard and of the delta: memory
        // that exists, but its bits may be wider now.
        let units =
            PackedArrayMut::try_new(u64::from(out.unit_bits) * total).ok_or_else(out_of_memory)?;
        Ok(Builder {
            out,
            headers,
            units,
            written: 0,
            total,
        })
    }

    /// Writes ordinal `o`'s end pointer (the units written so far) and
    /// size.
    fn write_header(&mut self, o: Ordinal, size: u64) {
        let at = u64::from(o) * header_bits(&self.out);
        self.headers.set(at, self.out.ptr_bits, self.written);
        if self.out.size_bits > 0 {
            self.headers
                .set(at + u64::from(self.out.ptr_bits), self.out.size_bits, size);
        }
    }

    /// Writes the ordinals `lo..hi`, which are not events: those below
    /// `copied` are copied from `old`, the others are holes.
    fn fill(&mut self, old: &CollShard, fast: bool, lo: u32, hi: u32, copied: u32) {
        let end = hi.min(copied);
        if lo < end {
            self.copy_run(old, fast, lo, end);
        }
        // A hole's header is its end pointer (the units written so far) and
        // a size of 0: nothing to write in the zeroed array while no unit
        // is written, and otherwise the same header repeated, written
        // word-wise.
        let lo = lo.max(end);
        if lo < hi && self.written > 0 {
            self.write_header(lo, 0);
            let hb = header_bits(&self.out);
            self.headers
                .repeat(u64::from(lo) * hb, hb, u64::from(hi - lo - 1));
        }
    }

    /// Copies `old`'s records `lo..hi` to the same ordinals. Their units
    /// are contiguous in `old` and stay contiguous, so they move as one
    /// range and their end pointers shift by a constant; only what changes
    /// width is re-encoded one value at a time.
    fn copy_run(&mut self, old: &CollShard, fast: bool, lo: u32, hi: u32) {
        let start = old.span(lo).0;
        let end = old.end(hi - 1);
        let w0 = self.written;
        let n = end - start;
        self.written += n;
        debug_assert!(self.written <= self.total);
        let ub = u64::from(self.out.unit_bits);
        if old.unit_bits == self.out.unit_bits && old.key_bits == self.out.key_bits {
            self.units
                .copy_bits(&old.units, start * ub, w0 * ub, n * ub);
        } else {
            let sb = u64::from(old.unit_bits);
            for i in 0..n {
                let v = old.units.get((start + i) * sb, old.unit_bits);
                self.units.set(
                    (w0 + i) * ub,
                    self.out.unit_bits,
                    translate_unit(v, old, &self.out),
                );
            }
        }
        let (lo64, count) = (u64::from(lo), u64::from(hi - lo));
        let hb = header_bits(&self.out);
        if fast {
            self.headers
                .copy_bits(&old.headers, lo64 * hb, lo64 * hb, count * hb);
            let shift = w0 as i64 - start as i64;
            self.headers
                .add_many(lo64 * hb, self.out.ptr_bits, hb, shift, count);
            return;
        }
        for o in lo..hi {
            let e = old.end(o) - start + w0;
            let at = u64::from(o) * hb;
            self.headers.set(at, self.out.ptr_bits, e);
            if self.out.size_bits > 0 {
                self.headers.set(
                    at + u64::from(self.out.ptr_bits),
                    self.out.size_bits,
                    old.size(o),
                );
            }
        }
    }

    /// Copies record `rec` of `src` to ordinal `o`: as a bit copy when the
    /// units keep their widths (the delta's added records always do),
    /// re-encoded one unit at a time otherwise.
    fn copy_record(&mut self, src: &CollShard, rec: u32, o: Ordinal) {
        let (start, n) = src.span(rec);
        let w0 = self.written;
        self.written += n;
        debug_assert!(self.written <= self.total);
        let ub = u64::from(self.out.unit_bits);
        if src.unit_bits == self.out.unit_bits && src.key_bits == self.out.key_bits {
            self.units
                .copy_bits(&src.units, start * ub, w0 * ub, n * ub);
        } else {
            let sb = u64::from(src.unit_bits);
            for i in 0..n {
                let v = src.units.get((start + i) * sb, src.unit_bits);
                self.units.set(
                    (w0 + i) * ub,
                    self.out.unit_bits,
                    translate_unit(v, src, &self.out),
                );
            }
        }
        self.write_header(o, src.size(rec));
    }

    fn finish(self) -> CollShard {
        CollShard {
            headers: self.headers.freeze(),
            units: self.units.freeze(),
            ..self.out
        }
    }
}

/// Redistributes the records of `old`, the populated ones only, over `n`
/// shards: the shards a delta with `n` shards applies to. Widths become the
/// widest of the old shards'.
pub(super) fn reshard(
    old: &CollState,
    populated: &OrdinalSet,
    n: usize,
) -> Result<Vec<Arc<CollShard>>, DecodeError> {
    let old_shards = old.shards();
    let (mut ptr_bits, mut size_bits, mut key_bits, mut value_bits) = (0, 0, 0, 0);
    for s in old_shards {
        ptr_bits = s.ptr_bits.max(ptr_bits);
        size_bits = s.size_bits.max(size_bits);
        key_bits = s.key_bits.max(key_bits);
        value_bits = (s.unit_bits - s.key_bits).max(value_bits);
    }
    let old_mask = old_shards.len() as u32 - 1;
    let old_shift = old_shards.len().trailing_zeros();
    let locate = |g: Ordinal| -> Option<(&CollShard, u32)> {
        populated
            .contains(g)
            .then(|| (&*old_shards[(g & old_mask) as usize], g >> old_shift))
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
        let total: u64 = (0..records)
            .filter_map(|o| locate(global(o)))
            .map(|(shard, oo)| shard.span(oo).1)
            .sum();
        let mut b = Builder::new(
            CollShard {
                records,
                ptr_bits: ptr_bits.max(bits_needed(total)),
                size_bits,
                unit_bits: key_bits + value_bits,
                key_bits,
                headers: Default::default(),
                units: Default::default(),
            },
            total,
        )?;
        for o in 0..records {
            match locate(global(o)) {
                Some((shard, oo)) => b.copy_record(shard, oo, o),
                None => b.write_header(o, 0),
            }
        }
        out.push(Arc::new(b.finish()));
    }
    Ok(out)
}
