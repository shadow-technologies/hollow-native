// SPDX-License-Identifier: Apache-2.0

//! The hash index: every record matching a key.

use std::fmt;
use std::iter::FusedIterator;

use super::{Error, Updatable};
use crate::read::{Key, Ordinal, ReadState};
use crate::schema::FieldType;

/// Finds the records of an object type whose match fields equal a key, and
/// selects from each a record along a select path: Java's
/// `HollowHashIndex`.
///
/// The match paths may step into lists and sets (`element`) and maps
/// (`key`, `value`): `actors.element.actorId` matches a movie by any of its
/// actors' ids. Match paths under the same collection element are matched
/// together (both on one actor), paths under different collections
/// independently. Paths are never expanded: one that ends at a reference
/// matches the referenced ordinal.
///
/// The select path picks what a match returns: `""` the matching record
/// itself, a path through references and collections the records it
/// reaches, of the type it leads to (`actors.element` selects actors from
/// movies). Each key returns each selected ordinal once, in ascending
/// order.
///
/// The index groups selected ordinals by key in packed tables and reads
/// key values from the state it holds ([`state`](HashIndex::state)), whose
/// ordinals it returns. It is immutable and `Send + Sync`; see the
/// [module](super) documentation for key conversions and nulls.
#[must_use = "an index is immutable: updated returns the new index rather than changing this one"]
pub struct HashIndex {
    inner: HashInner,
}

/// The match and select tables, the paths bound to the state, and the
/// state. Designed by the implementation.
struct HashInner {}

impl HashIndex {
    /// Indexes the object type `type_name` of `state` by `match_paths`,
    /// selecting along `select_path` (`""` for the matching records
    /// themselves): Java's `HollowHashIndex(engine, type, selectField,
    /// matchFields...)`.
    ///
    /// O(records of the type, and of the collections the paths cross).
    ///
    /// # Errors
    ///
    /// [`Error::NoSuchType`], [`Error::NotAnObjectType`],
    /// [`Error::NoFieldPaths`] (no match path) or
    /// [`Error::InvalidFieldPath`] (a match or select path does not
    /// resolve).
    pub fn new<I>(
        state: &ReadState,
        type_name: &str,
        select_path: &str,
        match_paths: I,
    ) -> Result<HashIndex, Error>
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        todo!()
    }

    /// The ordinals selected by the records whose match fields equal `key`,
    /// in match path order (Java's `findMatches`): empty when none matches,
    /// and when `key` cannot match (the wrong number of values, a value that
    /// does not convert).
    ///
    /// Values convert as [`KeyValue`](crate::read::KeyValue) documents. As
    /// in Java's hash index, NaN matches NaN and null `float` and `double`
    /// fields, and [`Null`](crate::read::KeyValue::Null) matches nothing.
    ///
    /// O(1) expected, plus nothing per match: the result reads the index's
    /// table in place. No allocation for any key.
    pub fn find_matches<K: Key>(&self, key: K) -> Matches<'_> {
        todo!()
    }

    /// The state the index was built over (or updated to): the ordinals a
    /// lookup returns are ordinals of this state.
    pub fn state(&self) -> &ReadState {
        todo!()
    }

    /// The queried object type's name (Java's `getType`).
    pub fn type_name(&self) -> &str {
        todo!()
    }

    /// The select path, `""` when the matching records are selected (Java's
    /// `getSelectField`).
    pub fn select_path(&self) -> &str {
        todo!()
    }

    /// The match paths, in key order (Java's `getMatchFields`).
    pub fn match_paths(&self) -> &[String] {
        todo!()
    }

    /// The types of the match fields, in key order: the type of the field
    /// each path ends at, a reference for a path that ends at a reference
    /// or a collection element.
    pub fn match_field_types(&self) -> &[FieldType] {
        todo!()
    }

    /// The approximate memory the index holds, in bytes, excluding the
    /// state it reads (Java's `approxHeapFootprintInBytes`).
    pub fn approx_heap_size(&self) -> usize {
        todo!()
    }

    /// The index over `next`. When none of the types the paths cross
    /// changed ([`TypeState::ptr_eq`](crate::read::TypeState::ptr_eq)), the
    /// result shares this index's tables; otherwise it is rebuilt over
    /// `next`, as Java's listening hash index rebuilds after every delta.
    ///
    /// # Errors
    ///
    /// The errors of [`HashIndex::new`] over `next`.
    pub fn updated(&self, next: &ReadState) -> Result<HashIndex, Error> {
        todo!()
    }
}

impl Updatable for HashIndex {
    fn state(&self) -> &ReadState {
        HashIndex::state(self)
    }

    fn updated(&self, next: &ReadState) -> Result<HashIndex, Error> {
        HashIndex::updated(self, next)
    }
}

impl fmt::Debug for HashIndex {
    /// The type, the select and match paths, and the number of keys.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// The result of a [`HashIndex`] lookup (Java's `HollowHashIndexResult`):
/// the selected ordinals, ascending, read in place from the index. They are
/// ordinals of the index's [`state`](HashIndex::state). The default value is
/// an empty result.
#[derive(Clone, Copy, Default)]
pub struct Matches<'a> {
    index: Option<&'a HashIndex>,
    start: u64,
    len: usize,
}

impl<'a> Matches<'a> {
    /// The number of ordinals (Java's `numResults`).
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether nothing matched.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The ordinal at position `i`, or `None` when `i` is not below
    /// [`len`](Matches::len).
    pub fn get(&self, i: usize) -> Option<Ordinal> {
        todo!()
    }

    /// Whether `ordinal` was selected (Java's `contains`). O(log len): the
    /// ordinals are sorted.
    pub fn contains(&self, ordinal: Ordinal) -> bool {
        todo!()
    }

    /// The ordinals, ascending.
    pub fn iter(&self) -> MatchIter<'a> {
        todo!()
    }
}

impl<'a> IntoIterator for Matches<'a> {
    type Item = Ordinal;
    type IntoIter = MatchIter<'a>;

    fn into_iter(self) -> MatchIter<'a> {
        self.iter()
    }
}

impl fmt::Debug for Matches<'_> {
    /// The ordinals.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(*self).finish()
    }
}

/// The ordinals of a [`Matches`], ascending, from either end. It allocates
/// nothing.
#[derive(Clone, Debug)]
pub struct MatchIter<'a> {
    matches: Matches<'a>,
    front: usize,
    back: usize,
}

impl Iterator for MatchIter<'_> {
    type Item = Ordinal;

    fn next(&mut self) -> Option<Ordinal> {
        todo!()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.back - self.front;
        (n, Some(n))
    }
}

impl DoubleEndedIterator for MatchIter<'_> {
    fn next_back(&mut self) -> Option<Ordinal> {
        todo!()
    }
}

impl ExactSizeIterator for MatchIter<'_> {}

impl FusedIterator for MatchIter<'_> {}
