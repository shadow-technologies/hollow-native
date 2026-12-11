// SPDX-License-Identifier: Apache-2.0

//! The set of ordinals a type populates in the cycle being produced, marked
//! by any number of adding threads at once.
//!
//! Go keeps this set in a slice that grows only while every lock of the
//! type's ordinal map is held, so that adds can mark it under the one lock
//! they hold; safe Rust has no lock that means "any of these". This set
//! never moves a word instead: its words live in segments that double in
//! size (segment `k` holds words `2^k .. 2^(k+1)`, word 0 is inline), each
//! allocated once, by the first thread that needs it, through a
//! [`OnceLock`]. Marking an ordinal is therefore two acquire loads to find
//! its word and, when the bit is not set yet, one atomic `or`; no thread
//! ever waits for another to grow the set, and nothing an add touches is
//! written by an unrelated add except the word itself.
//!
//! A type with at most 64 records costs one inline word and an empty
//! `OnceLock`; the segment directory (23 slots, enough for Hollow's 2^29
//! ordinals) is allocated by the first ordinal beyond them.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::packed::bitset::BitSet;

/// Segments of the directory: words 1 to 2^23 - 1, so ordinals up to 2^29.
const SEGMENTS: usize = 23;

/// The segment of word `w` (at least 1) and the index of the word in it.
#[inline]
fn locate(w: usize) -> (usize, usize) {
    let k = (usize::BITS - 1 - w.leading_zeros()) as usize;
    (k, w - (1 << k))
}

type Directory = [OnceLock<Box<[AtomicU64]>>; SEGMENTS];

/// A set of ordinals below 2^29 that threads add to and remove from
/// concurrently (see the module documentation).
#[derive(Default)]
pub(super) struct Populated {
    first: AtomicU64,
    more: OnceLock<Box<Directory>>,
}

impl Populated {
    /// The word holding `ordinal`, allocating it if `grow`; `None` when it
    /// is not allocated (and `grow` is false) or beyond 2^29.
    #[inline]
    fn word(&self, ordinal: u32, grow: bool) -> Option<&AtomicU64> {
        let w = (ordinal >> 6) as usize;
        if w == 0 {
            return Some(&self.first);
        }
        let (k, i) = locate(w);
        if k >= SEGMENTS {
            return None;
        }
        let dir = if grow {
            self.more
                .get_or_init(|| Box::new(std::array::from_fn(|_| OnceLock::new())))
        } else {
            self.more.get()?
        };
        let segment = if grow {
            dir[k].get_or_init(|| (0..1usize << k).map(|_| AtomicU64::new(0)).collect())
        } else {
            dir[k].get()?
        };
        segment.get(i)
    }

    /// Adds `ordinal`, which must be below 2^29.
    #[inline]
    pub(super) fn insert(&self, ordinal: u32) {
        if let Some(word) = self.word(ordinal, true) {
            let bit = 1u64 << (ordinal & 63);
            // Records added again are common: reading first keeps the
            // word's cache line shared instead of writing it each time.
            if word.load(Ordering::Relaxed) & bit == 0 {
                word.fetch_or(bit, Ordering::Relaxed);
            }
        }
    }

    /// Removes `ordinal`.
    pub(super) fn remove(&self, ordinal: u32) {
        if let Some(word) = self.word(ordinal, false) {
            word.fetch_and(!(1u64 << (ordinal & 63)), Ordering::Relaxed);
        }
    }

    /// Whether `ordinal` is in the set.
    #[cfg(test)]
    pub(super) fn contains(&self, ordinal: u32) -> bool {
        self.word(ordinal, false)
            .is_some_and(|w| w.load(Ordering::Relaxed) & (1 << (ordinal & 63)) != 0)
    }

    /// Every allocated word, in order, with its index.
    fn for_each_word(&self, mut f: impl FnMut(usize, &AtomicU64)) {
        f(0, &self.first);
        if let Some(dir) = self.more.get() {
            for (k, segment) in dir.iter().enumerate() {
                if let Some(segment) = segment.get() {
                    for (i, word) in segment.iter().enumerate() {
                        f((1 << k) + i, word);
                    }
                }
            }
        }
    }

    /// The number of ordinals in the set.
    pub(super) fn count(&self) -> usize {
        let mut n = 0;
        self.for_each_word(|_, w| n += w.load(Ordering::Relaxed).count_ones() as usize);
        n
    }

    /// Adds every ordinal of `other`.
    pub(super) fn insert_all(&self, other: &BitSet) {
        for (w, &bits) in other.words().iter().enumerate() {
            if bits != 0 {
                if let Some(word) = self.word((w as u32) << 6, true) {
                    word.fetch_or(bits, Ordering::Relaxed);
                }
            }
        }
    }

    /// The set as a plain bit set, for the exclusive phases of a cycle.
    pub(super) fn to_bitset(&self) -> BitSet {
        let mut words = Vec::new();
        self.for_each_word(|i, w| {
            let bits = w.load(Ordering::Relaxed);
            if bits != 0 {
                if words.len() <= i {
                    words.resize(i + 1, 0);
                }
                words[i] = bits;
            }
        });
        BitSet::from_words(words)
    }

    /// The set holding exactly the ordinals of `set`.
    #[cfg(test)]
    pub(super) fn from_bitset(set: &BitSet) -> Populated {
        let populated = Populated::default();
        populated.insert_all(set);
        populated
    }

    /// The heap the set holds, in bytes.
    #[cfg(test)]
    pub(super) fn heap_size(&self) -> usize {
        let mut n = 0;
        if let Some(dir) = self.more.get() {
            n += std::mem::size_of::<Directory>();
            for segment in dir.iter().filter_map(OnceLock::get) {
                n += segment.len() * 8;
            }
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::Rng;

    #[test]
    fn matches_a_plain_bit_set() {
        let mut rng = Rng::new(3);
        let set = Populated::default();
        let mut model = BitSet::new();
        for _ in 0..20_000 {
            let ordinal = match rng.below(3) {
                0 => rng.below(64),
                1 => rng.below(5_000),
                _ => rng.below(1 << 29),
            } as u32;
            if rng.one_in(4) {
                set.remove(ordinal);
                model.clear(ordinal as usize);
            } else {
                set.insert(ordinal);
                model.set(ordinal as usize);
            }
            assert_eq!(set.contains(ordinal), model.get(ordinal as usize));
        }
        assert_eq!(set.to_bitset(), model);
        assert_eq!(set.count(), model.count());
        assert_eq!(Populated::from_bitset(&model).to_bitset(), model);
    }

    #[test]
    fn the_largest_ordinal_fits_and_beyond_is_ignored() {
        let set = Populated::default();
        let max = (1u32 << 29) - 1;
        set.insert(max);
        assert!(set.contains(max));
        set.insert(max + 1);
        assert!(!set.contains(max + 1));
        assert_eq!(set.count(), 1);
    }

    #[test]
    fn a_small_set_allocates_nothing() {
        let set = Populated::default();
        for o in 0..64 {
            set.insert(o);
        }
        assert_eq!(set.heap_size(), 0);
        set.insert(64);
        assert!(set.heap_size() > 0);
    }

    #[test]
    fn threads_mark_concurrently() {
        let set = Populated::default();
        std::thread::scope(|s| {
            for t in 0..4u32 {
                let set = &set;
                s.spawn(move || {
                    for o in (t..200_000).step_by(4) {
                        set.insert(o);
                    }
                });
            }
        });
        assert_eq!(set.count(), 200_000);
    }
}
