// SPDX-License-Identifier: Apache-2.0

/// A set of ordinals as a bit set: bit `i % 64` of word `i / 64` is set when
/// ordinal `i` is in the set. A type state records which of its ordinals
/// hold a record in one; the write engine tracks the records of the current
/// and previous cycles in them.
///
/// The set grows as ordinals are added. Words past the highest ordinal may
/// be zero, so two sets with the same ordinals can have different words;
/// equality compares the ordinals.
#[derive(Clone, Debug, Default)]
pub(crate) struct BitSet {
    words: Vec<u64>,
}

impl BitSet {
    /// An empty set.
    pub(crate) fn new() -> Self {
        BitSet::default()
    }

    /// A set of the ordinals whose bits are set in `words`.
    pub(crate) fn from_words(words: Vec<u64>) -> Self {
        BitSet { words }
    }

    /// The words of the set, possibly with zero words at the end.
    pub(crate) fn words(&self) -> &[u64] {
        &self.words
    }

    /// Reports whether `ordinal` is in the set.
    pub(crate) fn get(&self, ordinal: usize) -> bool {
        self.words
            .get(ordinal >> 6)
            .is_some_and(|&w| w & (1 << (ordinal & 63)) != 0)
    }

    /// Adds `ordinal`, growing the set if needed.
    pub(crate) fn set(&mut self, ordinal: usize) {
        let word = ordinal >> 6;
        if word >= self.words.len() {
            self.words.resize(word + 1, 0);
        }
        self.words[word] |= 1 << (ordinal & 63);
    }

    /// Removes `ordinal`.
    pub(crate) fn clear(&mut self, ordinal: usize) {
        if let Some(w) = self.words.get_mut(ordinal >> 6) {
            *w &= !(1 << (ordinal & 63));
        }
    }

    /// The number of ordinals in the set.
    pub(crate) fn count(&self) -> usize {
        self.words.iter().map(|w| w.count_ones() as usize).sum()
    }

    /// The ordinals in ascending order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.words.iter().enumerate().flat_map(|(i, &word)| {
            let mut rest = word;
            std::iter::from_fn(move || {
                if rest == 0 {
                    return None;
                }
                let bit = rest.trailing_zeros() as usize;
                rest &= rest - 1;
                Some(i * 64 + bit)
            })
        })
    }

    /// One more than the highest ordinal, or 0 for an empty set.
    pub(crate) fn len_bits(&self) -> usize {
        self.words
            .iter()
            .rposition(|&w| w != 0)
            .map_or(0, |i| i * 64 + 64 - self.words[i].leading_zeros() as usize)
    }

    /// Adds the ordinals of `other`.
    pub(crate) fn union_with(&mut self, other: &BitSet) {
        if other.words.len() > self.words.len() {
            self.words.resize(other.words.len(), 0);
        }
        for (w, o) in self.words.iter_mut().zip(&other.words) {
            *w |= o;
        }
    }

    /// Removes the ordinals that are in `other`.
    pub(crate) fn and_not(&mut self, other: &BitSet) {
        for (w, o) in self.words.iter_mut().zip(&other.words) {
            *w &= !o;
        }
    }
}

impl PartialEq for BitSet {
    fn eq(&self, other: &Self) -> bool {
        let (long, short) = if self.words.len() >= other.words.len() {
            (&self.words, &other.words)
        } else {
            (&other.words, &self.words)
        };
        long[..short.len()] == short[..] && long[short.len()..].iter().all(|&w| w == 0)
    }
}

impl Eq for BitSet {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::Rng;
    use std::collections::BTreeSet;

    #[test]
    fn matches_a_set_of_ordinals() {
        let mut rng = Rng::new(14);
        for _ in 0..100 {
            let mut set = BitSet::new();
            let mut model = BTreeSet::new();
            let mut other = BitSet::new();
            let mut other_model = BTreeSet::new();
            for _ in 0..200 {
                let ordinal = rng.index(500);
                match rng.below(4) {
                    0 | 1 => {
                        set.set(ordinal);
                        model.insert(ordinal);
                    }
                    2 => {
                        set.clear(ordinal);
                        model.remove(&ordinal);
                    }
                    _ => {
                        other.set(ordinal);
                        other_model.insert(ordinal);
                    }
                }
                assert_eq!(set.get(ordinal), model.contains(&ordinal));
            }
            assert_eq!(set.count(), model.len());
            assert_eq!(
                set.iter().collect::<Vec<_>>(),
                model.iter().copied().collect::<Vec<_>>()
            );
            assert_eq!(set.len_bits(), model.last().map_or(0, |&m| m + 1));
            // Either set may have more words than the other.
            for (a, b) in [(&set, &other), (&other, &set)] {
                let mut u = a.clone();
                u.union_with(b);
                let want: BTreeSet<usize> = model.union(&other_model).copied().collect();
                assert_eq!(u.iter().collect::<BTreeSet<_>>(), want);
                assert_eq!(u.count(), want.len());
            }
            set.and_not(&other);
            let difference: Vec<usize> = model.difference(&other_model).copied().collect();
            assert_eq!(set.iter().collect::<Vec<_>>(), difference);
        }
    }

    #[test]
    fn equality_ignores_trailing_zero_words() {
        let mut a = BitSet::from_words(vec![0b101, 0, 0]);
        let b = BitSet::from_words(vec![0b101]);
        assert_eq!(b.words(), [0b101]);
        assert_eq!(a, b);
        a.set(64);
        assert_ne!(a, b);
        a.clear(64);
        assert_eq!(a, b);
        assert!(!a.get(1_000_000));
        a.clear(1_000_000);
        assert_eq!(BitSet::new().len_bits(), 0);
        assert_eq!(
            BitSet::from_words(vec![1 << 63]).iter().collect::<Vec<_>>(),
            [63]
        );
    }
}
