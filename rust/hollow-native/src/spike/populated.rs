// SPDX-License-Identifier: Apache-2.0

//! The populated ordinals of a type state.

use std::fmt;

/// The ordinals of a type state that hold a record, as a bit set: bit
/// `o % 64` of word `o / 64` is set when ordinal `o` is populated.
///
/// A loaded state's set has no bit above the type's max ordinal and every
/// ordinal in it has record data in its shard (the loader checks both), so
/// the readers can use a populated ordinal without further bounds checks.
/// Its words are exactly as many as the max ordinal needs.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Populated {
    words: Box<[u64]>,
}

impl Populated {
    /// The set of the ordinals whose bits are set in `words`. The caller
    /// has trimmed them to the type's max ordinal.
    pub(crate) fn from_words(words: Box<[u64]>) -> Self {
        Populated { words }
    }

    /// Reports whether `ordinal` holds a record.
    #[inline]
    pub fn contains(&self, ordinal: u32) -> bool {
        self.words
            .get((ordinal >> 6) as usize)
            .is_some_and(|&w| w >> (ordinal & 63) & 1 != 0)
    }

    /// The number of populated ordinals.
    pub fn count(&self) -> usize {
        self.words.iter().map(|w| w.count_ones() as usize).sum()
    }

    /// The populated ordinals in ascending order.
    pub fn iter(&self) -> Ordinals<'_> {
        Ordinals {
            words: self.words.iter(),
            base: 0,
            word: 0,
        }
    }
}

impl fmt::Debug for Populated {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

impl<'a> IntoIterator for &'a Populated {
    type Item = u32;
    type IntoIter = Ordinals<'a>;

    fn into_iter(self) -> Ordinals<'a> {
        self.iter()
    }
}

/// The populated ordinals of a type state in ascending order, from
/// [`Populated::iter`].
#[derive(Clone, Debug)]
pub struct Ordinals<'a> {
    words: std::slice::Iter<'a, u64>,
    /// The ordinal of bit 0 of `word`, plus 64.
    base: u32,
    /// The bits of the current word not yet returned.
    word: u64,
}

impl Iterator for Ordinals<'_> {
    type Item = u32;

    #[inline]
    fn next(&mut self) -> Option<u32> {
        while self.word == 0 {
            self.word = *self.words.next()?;
            self.base += 64;
        }
        let bit = self.word.trailing_zeros();
        self.word &= self.word - 1;
        // A loaded set has at most 2^31 bits, so this does not overflow.
        Some(self.base - 64 + bit)
    }
}

/// Clears every bit above `max_ordinal` (`None` for an empty type) and
/// drops the words no longer needed, as Java's reader does.
pub(crate) fn trim(mut words: Vec<u64>, max_ordinal: Option<u32>) -> Box<[u64]> {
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
            let set = Populated::from_words(trim(words, Some(max)));
            assert_eq!(set.words.len(), (max as usize >> 6) + 1);
            assert_eq!(set.iter().collect::<BTreeSet<_>>(), model);
            assert_eq!(set.count(), model.len());
            for o in 0..max + 200 {
                assert_eq!(set.contains(o), model.contains(&o), "ordinal {o}");
            }
        }
        assert_eq!(trim(vec![u64::MAX; 3], None).len(), 0);
        assert_eq!(&*trim(vec![u64::MAX; 3], Some(63)), [u64::MAX]);
        assert_eq!(&*trim(vec![u64::MAX], Some(64)), [u64::MAX]);
        assert!(!Populated::default().contains(u32::MAX));
        assert_eq!(
            format!("{:?}", Populated::from_words(Box::new([0b101]))),
            "{0, 2}"
        );
    }
}
