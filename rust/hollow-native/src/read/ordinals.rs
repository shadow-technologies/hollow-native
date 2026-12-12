// SPDX-License-Identifier: Apache-2.0

//! Sets of ordinals: the populated ordinals of a type, and the ordinals a
//! delta removed and added.

use std::iter::FusedIterator;

use super::Ordinal;

/// An immutable set of ordinals, stored as a bit set: the populated
/// ordinals of a type ([`TypeState::populated_ordinals`](super::TypeState::populated_ordinals),
/// Java's `getPopulatedOrdinals`), or the ordinals removed and added
/// between two states ([`TypeChanges`](super::TypeChanges)).
///
/// Membership is O(1); [`len`](OrdinalSet::len) is O(1) (the count is kept);
/// iteration is in ascending order and costs O(highest member / 64 +
/// members), whatever the type's max ordinal.
///
/// Two sets are equal when they hold the same ordinals.
#[derive(Clone, Debug, Default)]
pub struct OrdinalSet {
    /// Bit `o % 64` of word `o / 64` is set when `o` is in the set. A
    /// loaded state's populated ordinals have exactly as many words as the
    /// type's max ordinal needs; the last ones may be zero.
    words: Box<[u64]>,
    len: usize,
}

impl OrdinalSet {
    /// The set of the ordinals whose bits are set in `words`.
    pub(crate) fn from_words(words: Box<[u64]>) -> Self {
        let len = words.iter().map(|w| w.count_ones() as usize).sum();
        OrdinalSet { words, len }
    }

    /// The set whose bits are `words`, of which `len` are set: what
    /// [`from_words`](OrdinalSet::from_words) counts, known by the caller.
    pub(crate) fn from_counted_words(words: Box<[u64]>, len: usize) -> Self {
        debug_assert_eq!(
            len,
            words.iter().map(|w| w.count_ones() as usize).sum::<usize>()
        );
        OrdinalSet { words, len }
    }

    /// The set of `ordinals`, which are ascending.
    pub(crate) fn from_sorted(ordinals: &[Ordinal]) -> Self {
        debug_assert!(ordinals.is_sorted());
        let Some(&last) = ordinals.last() else {
            return OrdinalSet::default();
        };
        let mut words = vec![0u64; (last >> 6) as usize + 1];
        for &o in ordinals {
            words[(o >> 6) as usize] |= 1 << (o & 63);
        }
        OrdinalSet::from_words(words.into_boxed_slice())
    }

    /// Whether `ordinal` is in the set.
    #[inline]
    pub fn contains(&self, ordinal: Ordinal) -> bool {
        self.words
            .get((ordinal >> 6) as usize)
            .is_some_and(|&w| w >> (ordinal & 63) & 1 != 0)
    }

    /// The number of ordinals in the set (for populated ordinals, the
    /// number of records of the type).
    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether the set is empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The highest ordinal in the set, or `None` when it is empty.
    pub fn last(&self) -> Option<Ordinal> {
        let (i, w) = self
            .words
            .iter()
            .enumerate()
            .rev()
            .find(|(_, w)| **w != 0)?;
        // A set has at most 2^32 bits: the ordinal fits.
        Some((i as u32) << 6 | (63 - w.leading_zeros()))
    }

    /// The ordinals in ascending order.
    #[inline]
    pub fn iter(&self) -> Ordinals<'_> {
        Ordinals {
            words: self.words.iter(),
            base: 0,
            word: 0,
            remaining: self.len,
        }
    }

    /// The bits of the set: bit `o % 64` of word `o / 64` is ordinal `o`.
    pub(crate) fn words(&self) -> &[u64] {
        &self.words
    }

    /// The words without the zero words at the end.
    fn significant_words(&self) -> &[u64] {
        let n = self
            .words
            .iter()
            .rposition(|&w| w != 0)
            .map_or(0, |i| i + 1);
        &self.words[..n]
    }
}

impl PartialEq for OrdinalSet {
    fn eq(&self, other: &OrdinalSet) -> bool {
        self.len == other.len && self.significant_words() == other.significant_words()
    }
}

impl Eq for OrdinalSet {}

impl<'a> IntoIterator for &'a OrdinalSet {
    type Item = Ordinal;
    type IntoIter = Ordinals<'a>;

    fn into_iter(self) -> Ordinals<'a> {
        self.iter()
    }
}

/// The ordinals of an [`OrdinalSet`], in ascending order. It allocates
/// nothing and knows how many ordinals remain.
#[derive(Clone, Debug)]
pub struct Ordinals<'a> {
    words: std::slice::Iter<'a, u64>,
    /// The ordinal of bit 0 of `word`, plus 64.
    base: u32,
    /// The bits of the current word not yet returned.
    word: u64,
    remaining: usize,
}

impl Iterator for Ordinals<'_> {
    type Item = Ordinal;

    #[inline]
    fn next(&mut self) -> Option<Ordinal> {
        // The last member returned: the words after it are zero, however
        // many (up to the type's max ordinal).
        if self.remaining == 0 {
            return None;
        }
        while self.word == 0 {
            self.word = *self.words.next()?;
            self.base = self.base.wrapping_add(64);
        }
        let bit = self.word.trailing_zeros();
        self.word &= self.word - 1;
        self.remaining -= 1;
        // The set has at most 2^32 bits: base - 64 + bit fits.
        Some(self.base.wrapping_sub(64) + bit)
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl ExactSizeIterator for Ordinals<'_> {}

impl FusedIterator for Ordinals<'_> {}

/// Clears every bit above `max_ordinal` (`None` for an empty type) and
/// drops the words no longer needed, as Java's reader does.
pub(crate) fn trim(mut words: Vec<u64>, max_ordinal: Option<Ordinal>) -> Box<[u64]> {
    let Some(max) = max_ordinal else {
        return Box::new([]);
    };
    let need = (max >> 6) as usize + 1;
    words.truncate(need);
    if words.len() == need {
        let keep = (max & 63) + 1;
        if keep < 64 {
            words[need - 1] &= (1 << keep) - 1;
        }
    }
    words.into_boxed_slice()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::Rng;
    use std::collections::BTreeSet;

    #[test]
    fn iterates_contains_and_counts_like_a_set() {
        let mut rng = Rng::new(21);
        for _ in 0..100 {
            let max = rng.below(400) as u32;
            let mut model = BTreeSet::new();
            let mut words = vec![0u64; (max as usize >> 6) + 1 + rng.index(3)];
            for _ in 0..rng.below(200) {
                let o = rng.below(words.len() as u64 * 64) as u32;
                words[(o >> 6) as usize] |= 1 << (o & 63);
                if o <= max {
                    model.insert(o);
                }
            }
            let set = OrdinalSet::from_words(trim(words, Some(max)));
            assert_eq!(set.words.len(), (max as usize >> 6) + 1);
            assert_eq!(set.iter().collect::<BTreeSet<_>>(), model);
            assert_eq!(set.len(), model.len());
            assert_eq!(set.iter().len(), model.len());
            assert_eq!(set.last(), model.last().copied());
            for o in 0..max + 200 {
                assert_eq!(set.contains(o), model.contains(&o), "ordinal {o}");
            }
        }
        assert_eq!(trim(vec![u64::MAX; 3], None).len(), 0);
        assert_eq!(&*trim(vec![u64::MAX; 3], Some(63)), [u64::MAX]);
        assert_eq!(&*trim(vec![u64::MAX], Some(64)), [u64::MAX]);
        assert!(!OrdinalSet::default().contains(u32::MAX));
        assert_eq!(OrdinalSet::default().last(), None);
    }

    /// Iteration ends at the last member: the zero words after it, up to
    /// the type's max ordinal (which a delta of a few bytes can raise to
    /// 2^29), are not read. It read them all on the call that returned
    /// `None`.
    #[test]
    fn iteration_stops_at_the_last_member() {
        let mut words = vec![0u64; 1 << 12];
        words[1] = 0b11;
        let set = OrdinalSet::from_words(words.into_boxed_slice());
        let mut it = set.iter();
        assert_eq!(it.by_ref().collect::<Vec<_>>(), [64, 65]);
        assert_eq!(it.next(), None);
        // Words 0 and 1 were read; the 4094 after them were not.
        assert_eq!(it.words.len(), (1 << 12) - 2);
        let empty = OrdinalSet::from_words(vec![0u64; 1 << 12].into_boxed_slice());
        let mut it = empty.iter();
        assert_eq!(it.next(), None);
        assert_eq!(it.words.len(), 1 << 12);
    }

    #[test]
    fn equality_ignores_trailing_zero_words() {
        let a = OrdinalSet::from_words(Box::new([0b101, 0, 0]));
        let b = OrdinalSet::from_words(Box::new([0b101]));
        assert_eq!(a, b);
        assert_ne!(a, OrdinalSet::from_words(Box::new([0b100])));
        assert_eq!(OrdinalSet::default(), OrdinalSet::from_words(Box::new([0])));
    }
}
