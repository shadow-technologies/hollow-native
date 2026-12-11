// SPDX-License-Identifier: Apache-2.0

//! Writing a cycle's blobs (Java's `HollowBlobWriter` and the per-kind
//! `writeSnapshot`/`writeDelta` of its type write states).
//!
//! A blob is a header (its origin and destination randomized tags, the
//! schemas of the types it holds and the header tags), the number of types,
//! then each type: its schema, its shard count, and per shard its packed
//! records. A snapshot ends each type with the bit set of its populated
//! ordinals; a delta or reverse delta holds only the types that changed,
//! and per shard the ordinals it removes and adds, gap-encoded, followed by
//! the records it adds. See `docs/reference/blob-format.md`.
//!
//! # In parallel, the same bytes
//!
//! Each shard of each type is encoded on its own, from the type's frozen
//! records and write plan, which nothing changes while a blob is written,
//! into a buffer of its own; up to [`WriteState`](super::WriteState)'s
//! thread budget of scoped threads take the shards in Java's order, and the
//! calling thread writes each buffer, and frees it, as soon as its turn
//! comes. The bytes are therefore the same whatever the number of threads,
//! and the encoders run ahead of the writer by at most two shards per
//! thread and 32 MiB of encoded bytes: writing a blob holds the shards in
//! flight, never the whole blob (Java streams type by type too; Go encodes
//! serially).

use std::io::{self, Write};
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Condvar, Mutex, PoisonError};
use std::thread;

use super::Error;
use super::hash_key::KeyHasher;
use super::ordinal_map::Frozen;
use super::plan::{CollectionPlan, KindPlan, ObjectPlan, Plan};
use super::record::{self, Kind};
use super::types::TypeState;
use crate::blob::BlobHeader;
use crate::encoding::BlobOutput;
use crate::encoding::hash::hash_int;
use crate::encoding::varint::{self, NULL};
use crate::packed::bitset::BitSet;

/// Which blob is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BlobKind {
    Snapshot,
    Delta,
    ReverseDelta,
}

/// Values of any width packed into 64-bit words, little-endian, as Java's
/// `FixedLengthElementArray` holds them; filled front to back from zero.
pub(super) struct FixedBits {
    words: Vec<u64>,
}

impl FixedBits {
    fn new(bits: u64) -> FixedBits {
        FixedBits {
            words: vec![0; bits.div_ceil(64) as usize],
        }
    }

    /// Stores `value` in `width` bits at bit `off`, whose bits are zero.
    #[inline]
    fn set(&mut self, off: u64, width: u32, value: u64) {
        if width == 0 {
            return;
        }
        let value = if width < 64 {
            value & ((1 << width) - 1)
        } else {
            value
        };
        let (w, shift) = ((off >> 6) as usize, (off & 63) as u32);
        self.words[w] |= value << shift;
        if shift + width > 64 {
            self.words[w + 1] |= value >> (64 - shift);
        }
    }

    #[inline]
    fn get(&self, off: u64, width: u32) -> u64 {
        if width == 0 {
            return 0;
        }
        let (w, shift) = ((off >> 6) as usize, (off & 63) as u32);
        let mut v = self.words[w] >> shift;
        if shift + width > 64 {
            v |= self.words[w + 1] << (64 - shift);
        }
        if width < 64 {
            v & ((1 << width) - 1)
        } else {
            v
        }
    }

    #[inline]
    fn clear(&mut self, off: u64, width: u32) {
        if width == 0 {
            return;
        }
        let mask = if width < 64 {
            (1 << width) - 1
        } else {
            u64::MAX
        };
        let (w, shift) = ((off >> 6) as usize, (off & 63) as u32);
        self.words[w] &= !(mask << shift);
        if shift + width > 64 {
            self.words[w + 1] &= !(mask >> (64 - shift));
        }
    }

    /// The words Java writes for the first `bits` bits.
    fn words(&self, bits: u64) -> &[u64] {
        &self.words[..bits.div_ceil(64) as usize]
    }
}

fn push_vint(out: &mut Vec<u8>, v: i32) {
    varint::push_vint(out, v);
}

fn push_vlong(out: &mut Vec<u8>, v: i64) {
    varint::push_vlong(out, v);
}

fn push_words(out: &mut Vec<u8>, words: &[u64]) {
    out.reserve(words.len() * 8);
    for w in words {
        out.extend_from_slice(&w.to_be_bytes());
    }
}

/// A count of words or bytes, which Java writes as an `int`.
fn count(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

/// What encoding a type's shards needs, shared by its shard jobs.
pub(super) struct TypeJob<'a> {
    pub(super) ts: &'a TypeState,
    pub(super) records: &'a Frozen,
    pub(super) plan: &'a Plan,
    /// The populated ordinals of the delta's destination.
    pub(super) to: &'a BitSet,
    pub(super) kind: BlobKind,
    pub(super) hasher: Option<KeyHasher<'a>>,
    /// A delta's added and removed ordinals.
    pub(super) added: BitSet,
    pub(super) removed: BitSet,
}

impl TypeJob<'_> {
    /// The bytes before the type's shards: its shard count and, with more
    /// than one shard, its maximum ordinal (Java's `writeNumShards`).
    fn prefix(&self, out: &mut Vec<u8>) {
        let shards = self.plan.num_shards as i32;
        push_vint(out, 1 + varint::vint_len(shards) as i32);
        push_vint(out, 0);
        push_vint(out, shards);
        if shards > 1 {
            push_vint(out, self.plan.max_ordinal as i32);
        }
    }

    /// Encodes shard `shard`.
    fn shard(&self, shard: u32, out: &mut Vec<u8>) {
        let plan = self.plan;
        let shard_max = plan.shard_max_ordinal(shard);
        push_vint(out, shard_max as i32);
        let shards = plan.num_shards;
        if self.kind == BlobKind::Snapshot {
            let ordinals = (0..=shard_max).map(|k| (k as u32) * shards + shard);
            let records = ordinals.map(|o| {
                if self.to.get(o as usize) {
                    self.records.record(o)
                } else {
                    None
                }
            });
            match &plan.kind {
                KindPlan::Object(p) => object_shard(
                    out,
                    &self.ts.info.kinds,
                    p,
                    records,
                    (shard_max + 1) as usize,
                ),
                KindPlan::List(p) | KindPlan::Set(p) | KindPlan::Map(p) => {
                    let total: u64 = records.clone().flatten().map(|r| self.elements(r)).sum();
                    self.collection_shard(out, p, records, (shard_max + 1) as usize, total, total);
                }
            }
            return;
        }
        let (removed, _) = gap_encode(&self.removed, shards, shard);
        let (added, n) = gap_encode(&self.added, shards, shard);
        push_vlong(out, removed.len() as i64);
        out.extend_from_slice(&removed);
        push_vlong(out, added.len() as i64);
        out.extend_from_slice(&added);
        let records = in_shard(&self.added, shards, shard).map(|o| self.records.record(o));
        match &plan.kind {
            KindPlan::Object(p) => object_shard(out, &self.ts.info.kinds, p, records, n),
            KindPlan::List(p) | KindPlan::Set(p) | KindPlan::Map(p) => {
                let elements: u64 = records.clone().flatten().map(|r| self.elements(r)).sum();
                // The total sizes the destination state, so it covers both
                // cycles, as Java's does.
                let total = p.shard_totals[shard as usize];
                self.collection_shard(out, p, records, n, total, elements);
            }
        }
    }

    /// The elements (lists) or buckets (sets, maps) a record takes.
    fn elements(&self, rec: &[u8]) -> u64 {
        match self.plan.kind {
            KindPlan::List(_) => record::collection_size(rec),
            _ => super::plan::buckets(rec),
        }
    }

    /// The bucket an element (key) ordinal hashes to.
    #[inline]
    fn bucket(&self, ordinal: u32, buckets: u64) -> u64 {
        let h = match &self.hasher {
            Some(hasher) => hasher.hash(ordinal),
            None => hash_int(ordinal as i32),
        };
        (h as u32 as u64) & (buckets - 1)
    }

    /// Encodes the records of a collection shard: its statistics, then the
    /// fixed-length part (end pointer and size per record) and the element
    /// array. An unpopulated ordinal of a snapshot repeats the end pointer.
    fn collection_shard<'r>(
        &self,
        out: &mut Vec<u8>,
        p: &CollectionPlan,
        records: impl Iterator<Item = Option<&'r [u8]>>,
        n: usize,
        total: u64,
        elements: u64,
    ) {
        match self.plan.kind {
            KindPlan::List(_) => {
                push_vint(out, p.pointer_bits as i32);
                push_vint(out, p.key_bits as i32);
            }
            KindPlan::Set(_) => {
                push_vint(out, p.pointer_bits as i32);
                push_vint(out, p.size_bits as i32);
                push_vint(out, p.key_bits as i32);
            }
            _ => {
                push_vint(out, p.pointer_bits as i32);
                push_vint(out, p.size_bits as i32);
                push_vint(out, p.key_bits as i32);
                push_vint(out, p.value_bits as i32);
            }
        }
        push_vlong(out, total as i64);
        let record_bits = u64::from(p.record_bits());
        let element_bits = u64::from(p.element_bits());
        let mut pointers = FixedBits::new(n as u64 * record_bits);
        let mut array = FixedBits::new(elements * element_bits);
        let mut position = 0u64;
        for (i, rec) in records.enumerate() {
            let mut size = 0;
            if let Some(rec) = rec {
                size = record::collection_size(rec);
                match self.plan.kind {
                    KindPlan::List(_) => {
                        for e in record::list_elements(rec) {
                            array.set(position * element_bits, p.key_bits, u64::from(e));
                            position += 1;
                        }
                    }
                    KindPlan::Set(_) => {
                        let buckets = super::plan::buckets(rec);
                        let empty = (1u64 << p.key_bits) - 1;
                        for j in 0..buckets {
                            array.set((position + j) * element_bits, p.key_bits, empty);
                        }
                        for e in record::set_elements(rec) {
                            let mut b = self.bucket(e, buckets);
                            while array.get((position + b) * element_bits, p.key_bits) != empty {
                                b = (b + 1) & (buckets - 1);
                            }
                            let off = (position + b) * element_bits;
                            array.clear(off, p.key_bits);
                            array.set(off, p.key_bits, u64::from(e));
                        }
                        position += buckets;
                    }
                    _ => {
                        let buckets = super::plan::buckets(rec);
                        let empty = (1u64 << p.key_bits) - 1;
                        for j in 0..buckets {
                            array.set((position + j) * element_bits, p.key_bits, empty);
                        }
                        for (k, v) in record::map_entries(rec) {
                            let mut b = self.bucket(k, buckets);
                            while array.get((position + b) * element_bits, p.key_bits) != empty {
                                b = (b + 1) & (buckets - 1);
                            }
                            let off = (position + b) * element_bits;
                            array.clear(off, p.key_bits);
                            array.set(off, p.key_bits, u64::from(k));
                            array.set(off + u64::from(p.key_bits), p.value_bits, u64::from(v));
                        }
                        position += buckets;
                    }
                }
            }
            let off = i as u64 * record_bits;
            pointers.set(off, p.pointer_bits, position);
            pointers.set(off + u64::from(p.pointer_bits), p.size_bits, size);
        }
        let pointer_words = pointers.words(n as u64 * record_bits);
        push_vint(out, count(pointer_words.len()));
        push_words(out, pointer_words);
        let element_words = array.words(position * element_bits);
        push_vint(out, count(element_words.len()));
        push_words(out, element_words);
    }
}

/// Encodes the records of an object shard (`n` of them, `None` for an
/// unpopulated ordinal of a snapshot, which repeats the var-length end
/// offsets, Java's `addNullRecord`): the field widths, the fixed-length
/// data and each field's var-length data.
fn object_shard<'r>(
    out: &mut Vec<u8>,
    kinds: &[Kind],
    p: &ObjectPlan,
    records: impl Iterator<Item = Option<&'r [u8]>>,
    n: usize,
) {
    let mut fixed = FixedBits::new(n as u64 * p.bits_per_record);
    let mut vars: Vec<Vec<u8>> = vec![Vec::new(); kinds.len()];
    let mut offset = 0u64;
    for rec in records {
        match rec {
            None => {
                for (i, &kind) in kinds.iter().enumerate() {
                    if kind.is_var() {
                        fixed.set(offset + p.offsets[i], p.bits[i], vars[i].len() as u64);
                    }
                }
            }
            Some(rec) => {
                let mut pos = 0;
                for (i, &kind) in kinds.iter().enumerate() {
                    let (off, bits) = (offset + p.offsets[i], p.bits[i]);
                    match kind {
                        Kind::Boolean => {
                            let v = if rec[pos] == NULL {
                                3
                            } else {
                                u64::from(rec[pos])
                            };
                            fixed.set(off, 2, v);
                            pos += 1;
                        }
                        Kind::Float => {
                            let mut b = [0; 4];
                            b.copy_from_slice(&rec[pos..pos + 4]);
                            fixed.set(off, 32, u64::from(u32::from_be_bytes(b)));
                            pos += 4;
                        }
                        Kind::Double => {
                            let mut b = [0; 8];
                            b.copy_from_slice(&rec[pos..pos + 8]);
                            fixed.set(off, 64, u64::from_be_bytes(b));
                            pos += 8;
                        }
                        Kind::String | Kind::Bytes => {
                            if rec[pos] == NULL {
                                fixed.set(off, bits, vars[i].len() as u64 | 1 << (bits - 1));
                                pos += 1;
                            } else {
                                let len = record::read_var(rec, &mut pos) as usize;
                                vars[i].extend_from_slice(&rec[pos..pos + len]);
                                fixed.set(off, bits, vars[i].len() as u64);
                                pos += len;
                            }
                        }
                        Kind::Int | Kind::Long | Kind::Reference => {
                            if rec[pos] == NULL {
                                fixed.set(off, bits, p.null_values[i]);
                                pos += 1;
                            } else {
                                fixed.set(off, bits, record::read_var(rec, &mut pos));
                            }
                        }
                    }
                }
            }
        }
        offset += p.bits_per_record;
    }
    for &bits in &p.bits {
        push_vint(out, bits as i32);
    }
    let words = fixed.words(offset);
    push_vlong(out, words.len() as i64);
    push_words(out, words);
    for var in &vars {
        push_vlong(out, var.len() as i64);
        out.extend_from_slice(var);
    }
}

/// The ordinals of `set` in shard `shard` of `shards`, ascending.
fn in_shard(set: &BitSet, shards: u32, shard: u32) -> impl Iterator<Item = u32> + Clone + '_ {
    let mask = shards - 1;
    // Within a word, the shard's bits are every `shards`-th from `shard`.
    let mut pattern = 0u64;
    if shards <= 64 {
        let mut b = shard;
        while b < 64 {
            pattern |= 1 << b;
            b += shards;
        }
    }
    set.words().iter().enumerate().flat_map(move |(wi, &word)| {
        let mut bits = if shards <= 64 {
            word & pattern
        } else {
            // At most one ordinal of the shard per word.
            let bit = shard & 63;
            if (wi as u32 * 64 + bit) & mask == shard {
                word & (1 << bit)
            } else {
                0
            }
        };
        std::iter::from_fn(move || {
            if bits == 0 {
                return None;
            }
            let b = bits.trailing_zeros();
            bits &= bits - 1;
            Some(wi as u32 * 64 + b)
        })
    })
}

/// The ordinals of `set` in a shard as varint differences between
/// consecutive shard-local ordinals, and their number.
fn gap_encode(set: &BitSet, shards: u32, shard: u32) -> (Vec<u8>, usize) {
    let shift = shards.trailing_zeros();
    let mut out = Vec::new();
    let (mut previous, mut n) = (0u32, 0);
    for o in in_shard(set, shards, shard) {
        let local = o >> shift;
        push_vint(&mut out, (local - previous) as i32);
        previous = local;
        n += 1;
    }
    (out, n)
}

/// How far the encoders may run ahead of the writer: at most this many
/// shards per thread are being encoded or wait to be written, and at most
/// [`LOOK_AHEAD_BYTES`] of encoded bytes wait (exceeded by one shard when a
/// single shard is larger).
const LOOK_AHEAD_PER_THREAD: usize = 2;

/// The encoded bytes that may wait to be written; see
/// [`LOOK_AHEAD_PER_THREAD`].
const LOOK_AHEAD_BYTES: usize = 32 << 20;

/// What the encoders and the writer of [`stream`] share.
struct Queue {
    /// The next job to encode.
    next: usize,
    /// The jobs encoded and not written yet.
    ready: Vec<Option<Vec<u8>>>,
    /// Their bytes.
    buffered: usize,
    /// The next job to write.
    written: usize,
    /// The writer failed: the encoders stop.
    stop: bool,
    /// An encoder panicked: the writer stops waiting, and the panic is
    /// resumed.
    panicked: bool,
    /// Buffers written and emptied, for the encoders to reuse (at most one
    /// per thread): allocating each shard's buffer afresh made the kernel
    /// map and zero its pages again for every shard.
    spare: Vec<Vec<u8>>,
}

/// Encodes `jobs` with `encode` (into an empty buffer) on up to `threads`
/// threads and hands each output to `emit` in job order, on the calling
/// thread, as soon as its turn comes, so that an output's buffer is reused
/// once written and the encoders run ahead by a bounded amount
/// ([`LOOK_AHEAD_PER_THREAD`], [`LOOK_AHEAD_BYTES`]): what is held at once
/// is the shards in flight, not the blob. The job the writer waits for can
/// always be taken, so the bound never stalls it. Returns the first error
/// of `emit`; an encoder's panic is resumed.
fn stream<J: Sync, E>(
    jobs: &[J],
    threads: usize,
    encode: impl Fn(&J, &mut Vec<u8>) + Sync,
    mut emit: impl FnMut(usize, &[u8]) -> Result<(), E>,
) -> Result<(), E> {
    let threads = threads.min(jobs.len());
    if threads <= 1 {
        let mut bytes = Vec::new();
        return jobs.iter().enumerate().try_for_each(|(i, job)| {
            bytes.clear();
            encode(job, &mut bytes);
            emit(i, &bytes)
        });
    }
    let max_ahead = threads * LOOK_AHEAD_PER_THREAD;
    let queue = Mutex::new(Queue {
        next: 0,
        ready: (0..jobs.len()).map(|_| None).collect(),
        buffered: 0,
        written: 0,
        stop: false,
        panicked: false,
        spare: Vec::new(),
    });
    let changed = Condvar::new();
    let lock = || queue.lock().unwrap_or_else(PoisonError::into_inner);
    let wait = |q| changed.wait(q).unwrap_or_else(PoisonError::into_inner);
    let encoder = || loop {
        let (i, mut bytes) = {
            let mut q = lock();
            loop {
                if q.stop || q.next >= jobs.len() {
                    return;
                }
                let ahead = q.next - q.written;
                if ahead == 0 || (ahead < max_ahead && q.buffered <= LOOK_AHEAD_BYTES) {
                    break;
                }
                q = wait(q);
            }
            q.next += 1;
            (q.next - 1, q.spare.pop().unwrap_or_default())
        };
        let encoded = panic::catch_unwind(AssertUnwindSafe(|| encode(&jobs[i], &mut bytes)));
        match encoded {
            Ok(()) => {}
            Err(payload) => {
                let mut q = lock();
                q.stop = true;
                q.panicked = true;
                changed.notify_all();
                drop(q);
                panic::resume_unwind(payload);
            }
        };
        let mut q = lock();
        q.buffered += bytes.len();
        q.ready[i] = Some(bytes);
        changed.notify_all();
    };
    thread::scope(|s| {
        let workers: Vec<_> = (0..threads).map(|_| s.spawn(encoder)).collect();
        let mut result = Ok(());
        for i in 0..jobs.len() {
            let bytes = {
                let mut q = lock();
                loop {
                    if let Some(bytes) = q.ready[i].take() {
                        q.buffered -= bytes.len();
                        q.written = i + 1;
                        changed.notify_all();
                        break Some(bytes);
                    }
                    if q.panicked {
                        break None;
                    }
                    q = wait(q);
                }
            };
            let Some(mut bytes) = bytes else { break };
            if let Err(err) = emit(i, &bytes) {
                lock().stop = true;
                changed.notify_all();
                result = Err(err);
                break;
            }
            bytes.clear();
            let mut q = lock();
            if q.spare.len() < threads {
                q.spare.push(bytes);
            }
        }
        for worker in workers {
            worker.join().unwrap_or_else(|e| panic::resume_unwind(e));
        }
        result
    })
}

/// Writes a blob of the given types (already chosen: every type for a
/// snapshot, the changed ones for a delta), each type's shards encoded
/// while the previous ones are written ([`stream`]).
pub(super) fn write_blob<W: Write>(
    out: W,
    header: &BlobHeader,
    jobs: &[TypeJob<'_>],
    threads: usize,
) -> Result<(), Error> {
    struct Shard<'j, 'a> {
        job: &'j TypeJob<'a>,
        shard: u32,
    }
    let shards: Vec<Shard<'_, '_>> = jobs
        .iter()
        .flat_map(|job| (0..job.plan.num_shards).map(move |shard| Shard { job, shard }))
        .collect();
    let mut out = BlobOutput::new(out);
    header.encode(&mut out)?;
    out.write_vint(count(jobs.len()))?;
    let mut prefix = Vec::new();
    let encode = |s: &Shard<'_, '_>, bytes: &mut Vec<u8>| s.job.shard(s.shard, bytes);
    stream(&shards, threads, encode, |i, bytes| -> io::Result<()> {
        let Shard { job, shard } = shards[i];
        if shard == 0 {
            job.ts.info.schema.encode(&mut out)?;
            prefix.clear();
            job.prefix(&mut prefix);
            out.write_bytes(&prefix)?;
        }
        out.write_bytes(bytes)?;
        if shard + 1 == job.plan.num_shards && job.kind == BlobKind::Snapshot {
            let words = job.to.words();
            let n = words.iter().rposition(|&w| w != 0).map_or(0, |i| i + 1);
            out.write_i32(count(n))?;
            out.write_words(&words[..n])?;
        }
        Ok(())
    })?;
    out.finish().map(drop).map_err(Error::Io)
}

/// Writes a header blob: the header and the number of types, no records
/// (Java's `writeHeader`).
pub(super) fn write_header<W: Write>(out: W, header: &BlobHeader) -> io::Result<()> {
    let mut out = BlobOutput::new(out);
    header.encode(&mut out)?;
    out.write_vint(count(header.schemas.len()))?;
    out.finish().map(drop)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn fixed_bits_pack_across_words() {
        let mut f = FixedBits::new(200);
        f.set(0, 3, 5);
        f.set(60, 10, 0x3ff);
        f.set(70, 64, u64::MAX - 1);
        assert_eq!(f.get(0, 3), 5);
        assert_eq!(f.get(60, 10), 0x3ff);
        assert_eq!(f.get(70, 64), u64::MAX - 1);
        f.clear(60, 10);
        assert_eq!(f.get(60, 10), 0);
        assert_eq!(f.get(70, 64), u64::MAX - 1);
        assert_eq!(f.words(0).len(), 0);
        assert_eq!(f.words(65).len(), 2);
    }

    #[test]
    fn shards_split_ordinals_by_their_low_bits() {
        let mut set = BitSet::new();
        for o in [0, 1, 5, 64, 67, 130, 200, 1000] {
            set.set(o);
        }
        for shards in [1u32, 2, 4, 64, 128, 256] {
            let mut all: Vec<u32> = Vec::new();
            for shard in 0..shards {
                let got: Vec<u32> = in_shard(&set, shards, shard).collect();
                assert!(got.iter().all(|o| o & (shards - 1) == shard), "{shards}");
                all.extend(got);
            }
            all.sort_unstable();
            assert_eq!(all, [0, 1, 5, 64, 67, 130, 200, 1000], "{shards} shards");
        }
        let (gaps, n) = gap_encode(&set, 2, 1);
        assert_eq!(n, 3); // 1, 5, 67 are 0, 2, 33 in shard 1
        assert_eq!(gaps, [0, 2, 31]);
    }

    /// The outputs come in job order on any number of threads, the
    /// encoders never run further ahead than the look-ahead allows, and an
    /// error of the writer stops them.
    #[test]
    fn jobs_are_written_in_order_with_a_bounded_look_ahead() {
        let jobs: Vec<usize> = (0..50).collect();
        let collect = |threads: usize| {
            let mut out = Vec::new();
            let encode = |&j: &usize, out: &mut Vec<u8>| out.extend(vec![j as u8; j]);
            stream(&jobs, threads, encode, |i, bytes| {
                assert_eq!(bytes, vec![i as u8; i]);
                out.push(i);
                Ok::<(), ()>(())
            })
            .unwrap();
            out
        };
        for threads in [1, 2, 3, 8] {
            assert_eq!(collect(threads), jobs, "{threads} threads");
        }
        // How many jobs were encoded and not written at any time.
        let threads = 3;
        let in_flight = AtomicUsize::new(0);
        let most = AtomicUsize::new(0);
        stream(
            &jobs,
            threads,
            |&j, out| {
                let now = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
                out.push(j as u8);
            },
            |_, _| {
                in_flight.fetch_sub(1, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_micros(200));
                Ok::<(), ()>(())
            },
        )
        .unwrap();
        // The look-ahead, and the job being written.
        assert!(most.load(Ordering::SeqCst) <= threads * LOOK_AHEAD_PER_THREAD + 1);
        // A failing writer stops the encoders.
        let encoded = AtomicUsize::new(0);
        let result = stream(
            &jobs,
            4,
            |&j, out| {
                encoded.fetch_add(1, Ordering::SeqCst);
                out.push(j as u8);
            },
            |i, _| if i == 5 { Err(i) } else { Ok(()) },
        );
        assert_eq!(result, Err(5));
        assert!(encoded.load(Ordering::SeqCst) <= 6 + 4 * LOOK_AHEAD_PER_THREAD);
    }

    /// An encoder's panic reaches the caller, and the writer does not wait
    /// for the job forever.
    #[test]
    fn an_encoders_panic_is_resumed() {
        let jobs: Vec<usize> = (0..20).collect();
        let result = std::panic::catch_unwind(|| {
            stream(
                &jobs,
                4,
                |&j, out| {
                    assert!(j != 7, "job 7 fails");
                    out.push(j as u8);
                },
                |_, _| Ok::<(), ()>(()),
            )
        });
        let payload = result.unwrap_err();
        let message = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied());
        assert_eq!(message, Some("job 7 fails"));
    }
}
