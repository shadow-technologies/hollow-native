// SPDX-License-Identifier: Apache-2.0

//! The ordinal map of a type: each distinct serialized record stored once,
//! under a dense ordinal (Java's `ByteArrayOrdinalMap`).
//!
//! # Two forms
//!
//! While a cycle adds records the map is an [`OrdinalMap`]: a concurrent
//! hash table that finds or assigns the ordinal of a record from any number
//! of threads. When the cycle's first blob is written, it is
//! [frozen](OrdinalMap::freeze) into a [`Frozen`] map: the same record
//! bytes, now indexed by ordinal and read-only, which the blob writers read
//! from as many threads as they like without a lock. Ending the cycle
//! [thaws](OrdinalMap::thaw) it again, keeping only the records the next
//! cycle needs (Java's `ByteArrayOrdinalMap.compact`), rewritten in ordinal
//! order.
//!
//! # Concurrency without `unsafe`
//!
//! The table is split into stripes by the top bits of a record's 32-bit
//! hash. A stripe is a `Mutex` around everything it indexes: its
//! open-addressed buckets (`hash << 32 | slot + 1`), the arena pages its
//! records' bytes live in, and the slot of each record (its ordinal and
//! where its bytes are). Probing, comparing bytes and storing a new record
//! therefore touch nothing outside the one locked stripe, so threads adding
//! to one type contend only when their records hash to the same stripe at
//! the same moment. Go's map shares its ordinal-to-record table and its
//! population set between stripes and grows them with every stripe locked;
//! neither is needed here: nothing reads a record by ordinal while records
//! are being added (the borrow checker keeps writes, which do, apart from
//! adds), the ordinal index is built when the map is frozen, and the
//! population set ([`Populated`]) grows without moving.
//!
//! A map starts with stripe 0 alone, which costs a small or empty type
//! little and makes one thread's adds exactly those of a single-threaded
//! map, and splits into every stripe the first time an add finds stripe 0's
//! lock taken. Splitting moves stripe 0's records into the stripe each
//! belongs to under stripe 0's lock, then publishes the other stripes
//! (`OnceLock`) and the flag that says to use them; an add that waited on
//! stripe 0 meanwhile sees the flag and retries in its own stripe.
//!
//! Ordinals come from an atomic counter or, while there are free ordinals
//! (holes left by records removed in an earlier cycle), from a free list
//! under its own lock, smallest first as Java's `FreeOrdinalTracker` hands
//! them out (largest first in the cycle after a restore, as Java's after
//! its `reservePreviouslyPopulatedOrdinals`). An ordinal is taken only under the lock of the stripe that
//! will store the record, after the stripe was searched for it, and is
//! always used: an add never takes an ordinal it may give back, which is
//! what left holes in Go's map under contention. So after any interleaving
//! the ordinals a map assigned are dense.
//!
//! Hollow's ordinals have 29 bits; a new record beyond them is refused
//! before anything is stored ([`Full`]).
//!
//! # Superseded records
//!
//! In the first cycle after a restore under a data model that added fields
//! to an object type, a record can take over the ordinal of a restored one
//! (see [`super::restore`]): the restored record's slot is then marked
//! [`DEAD`] ([`OrdinalMap::supersede`]) and the new record stored under the
//! ordinal ([`OrdinalMap::insert_at`]). A dead slot keeps its bucket, which
//! a later insert of the same bytes takes over; nothing else sees it.

use std::mem;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};

use super::populated::Populated;
use crate::packed::bitset::BitSet;

/// The largest ordinal Hollow supports (29 bits).
pub(super) const MAX_ORDINAL: u32 = (1 << 29) - 1;

/// The ordinal of a superseded slot: its record is no one's (see the
/// module documentation).
const DEAD: u32 = u32::MAX;

/// log2 of the number of stripes of a split map.
const STRIPE_BITS: u32 = 5;
const STRIPES: usize = 1 << STRIPE_BITS;
/// The size of a stripe's hash table when it gets its first record.
const MIN_BUCKETS: usize = 8;
/// The smallest and largest arena page; pages double from the smallest, so
/// small types stay small.
const PAGE_MIN: usize = 256;
const PAGE_MAX: usize = 64 << 10;
/// A record whose entry is larger than this gets a page of its own.
const LARGE: usize = PAGE_MAX / 4;
/// A split map with fewer records than this returns to one stripe when it
/// is thawed: a small type does not keep 32 stripes between cycles.
pub(super) const UNSPLIT_BELOW: usize = 4096;

/// The map has no ordinal left for a new record.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Full;

/// The 32-bit hash of a serialized record. The top [`STRIPE_BITS`] bits
/// choose the stripe and the low bits the bucket. Not visible in blobs, so
/// any good hash does: a multiply-fold over 8-byte words.
pub(super) fn hash(bytes: &[u8]) -> u32 {
    const P0: u64 = 0xa076_1d64_78bd_642f;
    const P1: u64 = 0xe703_7ed1_a0b4_28db;
    #[inline]
    fn mix(a: u64, b: u64) -> u64 {
        let r = u128::from(a) * u128::from(b);
        (r as u64) ^ ((r >> 64) as u64)
    }
    let mut h = (bytes.len() as u64).wrapping_mul(P1) ^ P0;
    let mut words = bytes.chunks_exact(8);
    for word in &mut words {
        let mut w = [0; 8];
        w.copy_from_slice(word);
        h = mix(u64::from_le_bytes(w) ^ P1, h ^ P0);
    }
    let tail = words.remainder();
    if !tail.is_empty() {
        let mut w = [0; 8];
        w[..tail.len()].copy_from_slice(tail);
        h = mix(u64::from_le_bytes(w) ^ P0, h ^ P1);
    }
    let h = mix(h, P1);
    (h ^ (h >> 32)) as u32
}

#[inline]
fn stripe_of(tag: u32) -> usize {
    (tag >> (32 - STRIPE_BITS)) as usize
}

/// Locks a mutex, ignoring poison: nothing panics while holding one.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The mutex's content, through exclusive access.
fn get_mut<T>(m: &mut Mutex<T>) -> &mut T {
    m.get_mut().unwrap_or_else(PoisonError::into_inner)
}

// ------------------------------------------------------------------------
// Arena entries: the record's hash (4 bytes, little-endian), its length as
// a LEB128 varint, then its bytes.

fn push_len(out: &mut Vec<u8>, mut n: usize) {
    while n >= 0x80 {
        out.push((n as u8) | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

fn len_size(mut n: usize) -> usize {
    let mut size = 1;
    while n >= 0x80 {
        n >>= 7;
        size += 1;
    }
    size
}

/// The hash and record of the entry at `offset` of `page`.
#[inline]
fn entry(page: &[u8], offset: usize) -> (u32, &[u8]) {
    let mut tag = [0; 4];
    tag.copy_from_slice(&page[offset..offset + 4]);
    let mut pos = offset + 4;
    let (mut n, mut shift) = (0usize, 0);
    loop {
        let b = page[pos];
        pos += 1;
        n |= usize::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            break;
        }
        shift += 7;
    }
    (u32::from_le_bytes(tag), &page[pos..pos + n])
}

fn entry_size(len: usize) -> usize {
    4 + len_size(len) + len
}

/// The pages a stripe's records are stored in. A page is allocated at its
/// full capacity and never grows, so storing a record copies no other.
#[derive(Default)]
struct Arena {
    pages: Vec<Vec<u8>>,
    /// The page small records are appended to.
    current: Option<usize>,
}

impl Arena {
    /// Stores a record and returns its page and offset.
    fn store(&mut self, tag: u32, bytes: &[u8]) -> (u32, u32) {
        let need = entry_size(bytes.len());
        let page = match self.current {
            _ if need > LARGE => {
                self.pages.push(Vec::with_capacity(need));
                self.pages.len() - 1
            }
            Some(i) if self.pages[i].capacity() - self.pages[i].len() >= need => i,
            current => {
                let mut size =
                    current.map_or(PAGE_MIN, |i| (2 * self.pages[i].capacity()).min(PAGE_MAX));
                // A record below the large threshold can still exceed the
                // next page of the doubling sequence: the page must hold it.
                while size < need {
                    size *= 2;
                }
                self.pages.push(Vec::with_capacity(size));
                self.current = Some(self.pages.len() - 1);
                self.pages.len() - 1
            }
        };
        let p = &mut self.pages[page];
        let offset = p.len();
        p.extend_from_slice(&tag.to_le_bytes());
        push_len(p, bytes.len());
        p.extend_from_slice(bytes);
        (page as u32, offset as u32)
    }

    /// Starts with one page able to hold `bytes` bytes of entries (up to
    /// the largest page).
    fn with_capacity(bytes: usize) -> Arena {
        if bytes == 0 {
            return Arena::default();
        }
        Arena {
            pages: vec![Vec::with_capacity(bytes.clamp(64, PAGE_MAX))],
            current: Some(0),
        }
    }

    #[inline]
    fn get(&self, slot: &Slot) -> (u32, &[u8]) {
        entry(&self.pages[slot.page as usize], slot.offset as usize)
    }

    #[cfg(test)]
    fn heap_size(&self) -> usize {
        self.pages.iter().map(Vec::capacity).sum::<usize>()
            + self.pages.capacity() * mem::size_of::<Vec<u8>>()
    }
}

/// Where a record of a stripe is, and its ordinal.
#[derive(Clone, Copy)]
struct Slot {
    ordinal: u32,
    page: u32,
    offset: u32,
}

/// What a search of a stripe found.
enum Probe {
    Found(u32),
    /// The empty bucket where the record belongs (`None` when the stripe
    /// has no table yet).
    Absent(Option<usize>),
}

/// One stripe: its hash table, slots and arena.
#[derive(Default)]
struct Stripe {
    /// `hash << 32 | (slot index + 1)`; 0 is an empty bucket.
    buckets: Vec<u64>,
    /// Indexed records count.
    count: usize,
    slots: Vec<Slot>,
    arena: Arena,
}

impl Stripe {
    fn find(&self, bytes: &[u8], tag: u32) -> Probe {
        if self.buckets.is_empty() {
            return Probe::Absent(None);
        }
        let mask = self.buckets.len() - 1;
        let mut i = tag as usize & mask;
        loop {
            let e = self.buckets[i];
            if e == 0 {
                return Probe::Absent(Some(i));
            }
            if (e >> 32) as u32 == tag {
                let slot = &self.slots[(e as u32 - 1) as usize];
                if self.arena.get(slot).1 == bytes {
                    if slot.ordinal == DEAD {
                        // Superseded: the bucket is free for these bytes.
                        return Probe::Absent(Some(i));
                    }
                    return Probe::Found(slot.ordinal);
                }
            }
            i = (i + 1) & mask;
        }
    }

    /// Stores a record without indexing it.
    fn store(&mut self, bytes: &[u8], tag: u32, ordinal: u32) -> u32 {
        let (page, offset) = self.arena.store(tag, bytes);
        self.slots.push(Slot {
            ordinal,
            page,
            offset,
        });
        self.slots.len() as u32
    }

    /// Stores and indexes a new record in the bucket [`find`](Self::find)
    /// returned (empty, or a dead slot's).
    fn insert(&mut self, bucket: Option<usize>, bytes: &[u8], tag: u32, ordinal: u32) {
        let slot = self.store(bytes, tag, ordinal);
        let bucket = match bucket {
            Some(b) => b,
            None => {
                self.buckets = vec![0; MIN_BUCKETS];
                tag as usize & (MIN_BUCKETS - 1)
            }
        };
        let reused = self.buckets[bucket] != 0;
        self.buckets[bucket] = u64::from(tag) << 32 | u64::from(slot);
        if reused {
            return;
        }
        self.count += 1;
        if self.count * 10 > self.buckets.len() * 7 {
            self.rehash(self.buckets.len() * 2);
        }
    }

    /// Stores a record under `ordinal`, indexing it unless an identical
    /// record is indexed already (a duplicate of a restored state, which
    /// lookups keep finding under the first ordinal).
    fn put(&mut self, bytes: &[u8], tag: u32, ordinal: u32) {
        match self.find(bytes, tag) {
            Probe::Absent(bucket) => self.insert(bucket, bytes, tag, ordinal),
            Probe::Found(_) => {
                self.store(bytes, tag, ordinal);
            }
        }
    }

    fn rehash(&mut self, size: usize) {
        let old = mem::replace(&mut self.buckets, vec![0; size]);
        let mask = size - 1;
        for e in old.into_iter().filter(|&e| e != 0) {
            let mut i = (e >> 32) as usize & mask;
            while self.buckets[i] != 0 {
                i = (i + 1) & mask;
            }
            self.buckets[i] = e;
        }
    }

    /// A stripe sized for `records` records of `bytes` bytes of entries.
    fn with_capacity(records: usize, bytes: usize) -> Stripe {
        let mut buckets = 0;
        if records > 0 {
            buckets = MIN_BUCKETS;
            while buckets * 7 < records * 10 {
                buckets *= 2;
            }
        }
        Stripe {
            buckets: vec![0; buckets],
            count: 0,
            slots: Vec::with_capacity(records),
            arena: Arena::with_capacity(bytes),
        }
    }

    #[cfg(test)]
    fn heap_size(&self) -> usize {
        self.buckets.capacity() * 8 + self.slots.capacity() * 12 + self.arena.heap_size()
    }
}

/// A stripe padded to its own cache lines, so that threads locking
/// neighbouring stripes do not share a line.
#[repr(align(128))]
#[derive(Default)]
struct Padded(Mutex<Stripe>);

/// The map of a type's records, in its adding form (see the module
/// documentation).
#[derive(Default)]
pub(super) struct OrdinalMap {
    /// Stripe 0, the only one until the map splits.
    s0: Mutex<Stripe>,
    /// Stripes 1 to 31, once the map has split.
    rest: OnceLock<Box<[Padded]>>,
    /// Set once `rest` is in use. Set only with `s0` locked.
    striped: AtomicBool,
    /// The lowest ordinal never assigned.
    next: AtomicU32,
    /// `free.len()`, read without the lock.
    nfree: AtomicUsize,
    /// Free ordinals below `next`, in descending order.
    free: Mutex<Vec<u32>>,
}

impl OrdinalMap {
    /// The stripe at index `i`, which exists.
    fn stripe(&self, i: usize, striped: bool) -> &Mutex<Stripe> {
        if i == 0 || !striped {
            return &self.s0;
        }
        match self.rest.get() {
            Some(rest) => &rest[i - 1].0,
            None => &self.s0,
        }
    }

    /// Locks the stripe that indexes records of hash `tag`; also reports
    /// whether stripe 0 was contended while the map was unsplit.
    fn lock_stripe(&self, tag: u32) -> (MutexGuard<'_, Stripe>, bool) {
        let mut contended = false;
        loop {
            let striped = self.striped.load(Ordering::Acquire);
            let m = self.stripe(stripe_of(tag), striped);
            let guard = match m.try_lock() {
                Ok(guard) => guard,
                Err(TryLockError::WouldBlock) => {
                    contended |= !striped;
                    lock(m)
                }
                Err(TryLockError::Poisoned(p)) => p.into_inner(),
            };
            // A split happens with stripe 0 locked: holding it unsplit, the
            // map cannot have split since.
            if striped || !self.striped.load(Ordering::Acquire) {
                return (guard, contended);
            }
        }
    }

    /// Spreads stripe 0's records over every stripe; see the module
    /// documentation.
    pub(super) fn split(&self) {
        let mut s0 = lock(&self.s0);
        if self.striped.load(Ordering::Relaxed) {
            return;
        }
        let old = mem::take(&mut *s0);
        let mut rest: Box<[Padded]> = (1..STRIPES).map(|_| Padded::default()).collect();
        // The stripes index exactly the slots stripe 0 indexed: after a
        // relocation, a record's old slot comes before its new one and is
        // not indexed, so re-putting the slots in order would index the
        // old ordinal. The other slots are stored, in their order.
        let mut indexed = vec![false; old.slots.len()];
        for &e in old.buckets.iter().filter(|&&e| e != 0) {
            indexed[(e as u32 - 1) as usize] = true;
        }
        for (slot, indexed) in old.slots.iter().zip(indexed) {
            if slot.ordinal == DEAD {
                continue;
            }
            let (tag, bytes) = old.arena.get(slot);
            let dest = match stripe_of(tag) {
                0 => &mut *s0,
                i => get_mut(&mut rest[i - 1].0),
            };
            if indexed {
                dest.put(bytes, tag, slot.ordinal);
            } else {
                dest.store(bytes, tag, slot.ordinal);
            }
        }
        // `rest` is unset while the map is unsplit (thaw resets both).
        let _ = self.rest.set(rest);
        self.striped.store(true, Ordering::Release);
    }

    /// Whether the map has split.
    #[cfg(test)]
    pub(super) fn is_split(&self) -> bool {
        self.striped.load(Ordering::Acquire)
    }

    /// Takes the smallest free ordinal, or the next never assigned one, or
    /// `None` when every ordinal is taken. The caller holds the lock of the
    /// stripe that stores the record and uses the ordinal.
    fn allocate(&self) -> Option<u32> {
        if self.nfree.load(Ordering::Relaxed) > 0 {
            let mut free = lock(&self.free);
            if let Some(ordinal) = free.pop() {
                self.nfree.store(free.len(), Ordering::Relaxed);
                return Some(ordinal);
            }
        }
        let ordinal = self.next.fetch_add(1, Ordering::Relaxed);
        if ordinal > MAX_ORDINAL {
            // Taken by no record: put the counter back at the limit (other
            // adds refused at the same time store the same value).
            self.next.fetch_min(MAX_ORDINAL + 1, Ordering::Relaxed);
            return None;
        }
        Some(ordinal)
    }

    /// The ordinal of `bytes`, assigning it a free one if the map does not
    /// hold it; marks the ordinal in `populated`. Returns the ordinal and
    /// whether the record is new.
    ///
    /// # Errors
    ///
    /// [`Full`], having stored and marked nothing, when the record is new
    /// and every ordinal is taken.
    pub(super) fn assign(&self, bytes: &[u8], populated: &Populated) -> Result<(u32, bool), Full> {
        let tag = hash(bytes);
        let (mut stripe, contended) = self.lock_stripe(tag);
        let result = match stripe.find(bytes, tag) {
            Probe::Found(ordinal) => {
                populated.insert(ordinal);
                Ok((ordinal, false))
            }
            Probe::Absent(bucket) => match self.allocate() {
                Some(ordinal) => {
                    stripe.insert(bucket, bytes, tag, ordinal);
                    populated.insert(ordinal);
                    Ok((ordinal, true))
                }
                None => Err(Full),
            },
        };
        drop(stripe);
        if contended && result.is_ok() {
            self.split(); // after the add: split takes stripe 0's lock
        }
        result
    }

    /// The ordinal of a record identical to `bytes`, if the map holds one.
    pub(super) fn get(&self, bytes: &[u8]) -> Option<u32> {
        let tag = hash(bytes);
        let (stripe, _) = self.lock_stripe(tag);
        match stripe.find(bytes, tag) {
            Probe::Found(ordinal) => Some(ordinal),
            Probe::Absent(_) => None,
        }
    }

    /// Marks dead the record `bytes`, which the map indexes under `ordinal`,
    /// so that another can be stored under the ordinal; returns whether it
    /// did. The caller has the map to itself (see [`super::restore`]).
    pub(super) fn supersede(&self, bytes: &[u8], ordinal: u32) -> bool {
        let tag = hash(bytes);
        let (mut stripe, _) = self.lock_stripe(tag);
        if stripe.buckets.is_empty() {
            return false;
        }
        let mask = stripe.buckets.len() - 1;
        let mut i = tag as usize & mask;
        loop {
            let e = stripe.buckets[i];
            if e == 0 {
                return false;
            }
            let index = (e as u32 - 1) as usize;
            if (e >> 32) as u32 == tag && stripe.slots[index].ordinal == ordinal {
                let slot = stripe.slots[index];
                if stripe.arena.get(&slot).1 == bytes {
                    stripe.slots[index].ordinal = DEAD;
                    return true;
                }
            }
            i = (i + 1) & mask;
        }
    }

    /// Stores and indexes `bytes`, which the map does not hold, under
    /// `ordinal`, freed by [`supersede`](Self::supersede); returns the
    /// ordinal the map holds the record under. The caller has the map to
    /// itself.
    pub(super) fn insert_at(&self, bytes: &[u8], ordinal: u32) -> u32 {
        let tag = hash(bytes);
        let (mut stripe, _) = self.lock_stripe(tag);
        match stripe.find(bytes, tag) {
            Probe::Found(existing) => existing,
            Probe::Absent(bucket) => {
                stripe.insert(bucket, bytes, tag, ordinal);
                ordinal
            }
        }
    }

    /// Stores `bytes` under `ordinal` (Java's `ByteArrayOrdinalMap.put`, for
    /// restoring a state): when an identical record is stored already, the
    /// copy is stored but not indexed. Call [`finish_puts`](Self::finish_puts)
    /// after the last one.
    pub(super) fn put(&mut self, ordinal: u32, bytes: &[u8]) {
        let tag = hash(bytes);
        let striped = *self.striped.get_mut();
        let stripe = match (striped, self.rest.get_mut()) {
            (true, Some(rest)) if stripe_of(tag) > 0 => get_mut(&mut rest[stripe_of(tag) - 1].0),
            _ => get_mut(&mut self.s0),
        };
        stripe.put(bytes, tag, ordinal);
        let next = self.next.get_mut();
        *next = (*next).max(ordinal + 1);
    }

    /// Recomputes the free ordinals after [`put`](Self::put)s: every ordinal
    /// below the highest stored one that holds no record.
    pub(super) fn finish_puts(&mut self) {
        let mut stored = BitSet::new();
        for stripe in self.stripes_mut() {
            for slot in stripe.slots.iter().filter(|s| s.ordinal != DEAD) {
                stored.set(slot.ordinal as usize);
            }
        }
        self.reset_free(&stored);
    }

    /// Hands the free ordinals out largest first, until the map is thawed:
    /// Java's `FreeOrdinalTracker` after a restore, which is refilled in
    /// ascending order and not sorted.
    pub(super) fn free_largest_first(&mut self) {
        get_mut(&mut self.free).reverse();
    }

    /// Sets `next` past the highest ordinal of `stored` and the free list to
    /// the ordinals below it that `stored` lacks.
    fn reset_free(&mut self, stored: &BitSet) {
        let next = stored.len_bits() as u32;
        let free: Vec<u32> = (0..next)
            .rev()
            .filter(|&o| !stored.get(o as usize))
            .collect();
        *self.nfree.get_mut() = free.len();
        *get_mut(&mut self.free) = free;
        *self.next.get_mut() = next;
    }

    fn stripes_mut(&mut self) -> impl Iterator<Item = &mut Stripe> {
        let rest = self.rest.get_mut().map(|r| &mut r[..]).unwrap_or_default();
        std::iter::once(get_mut(&mut self.s0)).chain(rest.iter_mut().map(|p| get_mut(&mut p.0)))
    }

    /// Turns the map into its read-only form, leaving it empty.
    pub(super) fn freeze(&mut self) -> Frozen {
        let striped = mem::take(self.striped.get_mut());
        let mut stripes = vec![mem::take(get_mut(&mut self.s0))];
        if let Some(rest) = self.rest.take() {
            stripes.extend(
                rest.into_vec()
                    .into_iter()
                    .map(|p| p.0.into_inner().unwrap_or_else(PoisonError::into_inner)),
            );
        }
        let len = stripes
            .iter()
            .flat_map(|s| &s.slots)
            .filter(|s| s.ordinal != DEAD)
            .map(|s| s.ordinal as usize + 1)
            .max()
            .unwrap_or(0);
        let mut locs = vec![0u64; len];
        let mut pages = Vec::new();
        for stripe in stripes {
            let base = pages.len() as u64;
            for slot in stripe.slots.iter().filter(|s| s.ordinal != DEAD) {
                locs[slot.ordinal as usize] =
                    ((base + u64::from(slot.page)) << 32 | u64::from(slot.offset)) + 1;
            }
            pages.extend(stripe.arena.pages);
        }
        Frozen {
            pages,
            locs,
            striped,
        }
    }

    /// Fills the map, empty after [`freeze`](Self::freeze), with the records
    /// of `frozen` whose ordinals are in `keep`, each under its ordinal, in
    /// ordinal order; every other ordinal below the highest kept one
    /// becomes free (Java's `ByteArrayOrdinalMap.compact`). A map that was
    /// split stays split unless it keeps fewer than [`UNSPLIT_BELOW`]
    /// records.
    pub(super) fn thaw(&mut self, frozen: &Frozen, keep: &BitSet) {
        self.rest.take();
        let mut records = [0usize; STRIPES];
        let mut bytes = [0usize; STRIPES];
        let mut kept = BitSet::new();
        for o in keep.iter() {
            if let Some((tag, rec)) = frozen.entry(o as u32) {
                records[stripe_of(tag)] += 1;
                bytes[stripe_of(tag)] += entry_size(rec.len());
                kept.set(o);
            }
        }
        let total: usize = records.iter().sum();
        let split = frozen.striped && total >= UNSPLIT_BELOW;
        if split {
            let rest: Box<[Padded]> = (1..STRIPES)
                .map(|i| Padded(Mutex::new(Stripe::with_capacity(records[i], bytes[i]))))
                .collect();
            *get_mut(&mut self.s0) = Stripe::with_capacity(records[0], bytes[0]);
            let _ = self.rest.set(rest);
        } else {
            *get_mut(&mut self.s0) = Stripe::with_capacity(total, bytes.iter().sum());
        }
        *self.striped.get_mut() = split;
        for o in kept.iter() {
            if let Some((tag, rec)) = frozen.entry(o as u32) {
                let stripe = match (split, self.rest.get_mut()) {
                    (true, Some(rest)) if stripe_of(tag) > 0 => {
                        get_mut(&mut rest[stripe_of(tag) - 1].0)
                    }
                    _ => get_mut(&mut self.s0),
                };
                stripe.put(rec, tag, o as u32);
            }
        }
        self.reset_free(&kept);
    }

    /// The number of free ordinals below the next never assigned one.
    #[cfg(test)]
    pub(super) fn free_count(&self) -> usize {
        self.nfree.load(Ordering::Relaxed)
    }

    /// The lowest ordinal never assigned.
    #[cfg(test)]
    pub(super) fn next_ordinal(&self) -> u32 {
        self.next.load(Ordering::Relaxed).min(MAX_ORDINAL + 1)
    }

    /// Pretends every ordinal below `next` is taken.
    #[cfg(test)]
    pub(super) fn set_next_ordinal(&self, next: u32) {
        self.next.store(next, Ordering::Relaxed);
    }

    /// The records indexed, over every stripe.
    #[cfg(test)]
    pub(super) fn indexed(&mut self) -> usize {
        self.stripes_mut().map(|s| s.count).sum()
    }

    /// The heap the map holds, in bytes.
    #[cfg(test)]
    pub(super) fn heap_size(&self) -> usize {
        let mut n = lock(&self.s0).heap_size() + lock(&self.free).capacity() * 4;
        if let Some(rest) = self.rest.get() {
            n += rest.len() * mem::size_of::<Padded>();
            n += rest.iter().map(|p| lock(&p.0).heap_size()).sum::<usize>();
        }
        n
    }
}

/// The records of a map in its adding form, indexed by ordinal, with every
/// stripe locked: what the cycle-level operations that read the previous
/// cycle's records (applying mutations, compacting) read them through,
/// without freezing the map. They hold the write state exclusively, so the
/// locks are never contended.
pub(super) struct RecordsView<'a> {
    stripes: Vec<MutexGuard<'a, Stripe>>,
    /// `(stripe << 32 | slot) + 1` by ordinal; 0 for no record.
    locs: Vec<u64>,
}

impl RecordsView<'_> {
    /// The record stored under `ordinal`, if any.
    #[inline]
    pub(super) fn record(&self, ordinal: u32) -> Option<&[u8]> {
        let loc = *self.locs.get(ordinal as usize)?;
        if loc == 0 {
            return None;
        }
        let loc = loc - 1;
        let stripe = &self.stripes[(loc >> 32) as usize];
        Some(stripe.arena.get(&stripe.slots[loc as u32 as usize]).1)
    }
}

impl OrdinalMap {
    /// The map's records by ordinal (see [`RecordsView`]). Of two slots
    /// with one ordinal, which a relocation leaves, the one stored last
    /// wins.
    pub(super) fn view(&self) -> RecordsView<'_> {
        let mut stripes = vec![lock(&self.s0)];
        if self.striped.load(Ordering::Acquire) {
            if let Some(rest) = self.rest.get() {
                stripes.extend(rest.iter().map(|p| lock(&p.0)));
            }
        }
        let len = stripes
            .iter()
            .flat_map(|s| &s.slots)
            .filter(|s| s.ordinal != DEAD)
            .map(|s| s.ordinal as usize + 1)
            .max()
            .unwrap_or(0);
        let mut locs = vec![0u64; len];
        for (i, stripe) in stripes.iter().enumerate() {
            for (j, slot) in stripe.slots.iter().enumerate() {
                if slot.ordinal == DEAD {
                    continue;
                }
                locs[slot.ordinal as usize] = ((i as u64) << 32 | j as u64) + 1;
            }
        }
        RecordsView { stripes, locs }
    }

    /// Moves each record stored under `from` to the ordinal `to`, which
    /// holds none, for every `(from, to)` of `moves` (Java's compaction):
    /// lookups find it under `to` from now on, and `from` keeps its bytes,
    /// unindexed, for the reverse delta. The free ordinals are recomputed.
    pub(super) fn relocate(&mut self, moves: &[(u32, u32)]) {
        let mut by_ordinal: std::collections::HashMap<u32, u32> = moves.iter().copied().collect();
        for stripe in self.stripes_mut() {
            let len = stripe.slots.len();
            for old in 0..len {
                let Some(to) = by_ordinal.remove(&stripe.slots[old].ordinal) else {
                    continue;
                };
                let slot = Slot {
                    ordinal: to,
                    ..stripe.slots[old]
                };
                stripe.slots.push(slot);
                let new = stripe.slots.len() as u64;
                let (tag, _) = stripe.arena.get(&slot);
                let mask = stripe.buckets.len().wrapping_sub(1);
                let mut i = tag as usize & mask;
                while let Some(&e) = stripe.buckets.get(i) {
                    if e == 0 {
                        break;
                    }
                    if (e >> 32) as u32 == tag && e as u32 == old as u32 + 1 {
                        stripe.buckets[i] = u64::from(tag) << 32 | new;
                        break;
                    }
                    i = (i + 1) & mask;
                }
            }
        }
        self.finish_puts();
    }
}

/// A frozen ordinal map: records by ordinal, read-only (see the module
/// documentation).
#[derive(Default)]
pub(super) struct Frozen {
    pages: Vec<Vec<u8>>,
    /// `(page << 32 | offset) + 1` by ordinal; 0 for no record.
    locs: Vec<u64>,
    /// Whether the map was split when it was frozen.
    striped: bool,
}

impl Frozen {
    #[inline]
    fn entry(&self, ordinal: u32) -> Option<(u32, &[u8])> {
        let loc = *self.locs.get(ordinal as usize)?;
        if loc == 0 {
            return None;
        }
        let loc = loc - 1;
        Some(entry(
            &self.pages[(loc >> 32) as usize],
            loc as u32 as usize,
        ))
    }

    /// The record stored under `ordinal`, if any.
    #[inline]
    pub(super) fn record(&self, ordinal: u32) -> Option<&[u8]> {
        self.entry(ordinal).map(|(_, rec)| rec)
    }

    /// One more than the highest ordinal that holds a record.
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        (self.max_ordinal() + 1) as usize
    }

    /// The highest ordinal that holds a record, or -1.
    pub(super) fn max_ordinal(&self) -> i64 {
        self.locs
            .iter()
            .rposition(|&l| l != 0)
            .map_or(-1, |i| i as i64)
    }

    /// The heap the map holds, in bytes.
    #[cfg(test)]
    pub(super) fn heap_size(&self) -> usize {
        self.pages.iter().map(Vec::capacity).sum::<usize>() + self.locs.capacity() * 8
    }
}

#[cfg(test)]
mod tests;
