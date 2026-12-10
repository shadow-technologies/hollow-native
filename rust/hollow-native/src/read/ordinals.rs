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
/// iteration is in ascending order and costs O(highest ordinal / 64 +
/// members).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OrdinalSet {
    words: Vec<u64>,
    len: usize,
}

impl OrdinalSet {
    /// Whether `ordinal` is in the set.
    pub fn contains(&self, ordinal: Ordinal) -> bool {
        todo!()
    }

    /// The number of ordinals in the set (for populated ordinals, the
    /// number of records of the type).
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether the set is empty.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The highest ordinal in the set, or `None` when it is empty.
    pub fn last(&self) -> Option<Ordinal> {
        todo!()
    }

    /// The ordinals in ascending order.
    pub fn iter(&self) -> Ordinals<'_> {
        todo!()
    }
}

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
    words: &'a [u64],
    remaining: usize,
}

impl Iterator for Ordinals<'_> {
    type Item = Ordinal;

    fn next(&mut self) -> Option<Ordinal> {
        todo!()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl ExactSizeIterator for Ordinals<'_> {}

impl FusedIterator for Ordinals<'_> {}
