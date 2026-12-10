// SPDX-License-Identifier: Apache-2.0

//! The records of list, set and map types, read one record at a time
//! through record views.

use std::fmt;
use std::iter::FusedIterator;

use super::{Key, Ordinal, OrdinalSet};
use crate::schema::{FieldType, ListSchema, MapSchema, SetSchema};

/// The records of a list type: Java's `HollowListTypeReadState`. Each
/// record is an ordered sequence of element ordinals, read through a
/// [`ListRecord`].
///
/// The state is immutable and `Send + Sync`.
pub struct ListState {
    inner: CollectionInner,
}

/// The packed records of a list, set or map state. Designed by the
/// implementation.
struct CollectionInner {}

impl ListState {
    /// The type's schema.
    pub fn schema(&self) -> &ListSchema {
        todo!()
    }

    /// The ordinals that hold a record ([`TypeState::populated_ordinals`](super::TypeState::populated_ordinals)).
    pub fn populated_ordinals(&self) -> &OrdinalSet {
        todo!()
    }

    /// The highest ordinal the type has room for ([`TypeState::max_ordinal`](super::TypeState::max_ordinal)).
    pub fn max_ordinal(&self) -> Option<Ordinal> {
        todo!()
    }

    /// The number of shards ([`TypeState::shard_count`](super::TypeState::shard_count)).
    pub fn shard_count(&self) -> u32 {
        todo!()
    }

    /// The list at `ordinal`, or `None` when `ordinal` holds no record. An
    /// empty list is a record: `Some` with no elements.
    pub fn record(&self, ordinal: Ordinal) -> Option<ListRecord<'_>> {
        todo!()
    }

    /// Every list of the state, in ascending ordinal order.
    pub fn records(&self) -> impl ExactSizeIterator<Item = ListRecord<'_>> {
        self.populated_ordinals().iter().map(|ordinal| ListRecord {
            state: self,
            ordinal,
        })
    }
}

impl fmt::Debug for ListState {
    /// A summary: the schema, the record count and the shard count.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// One list record (Java's `GenericHollowList` and generated `HollowList`):
/// a borrowed view, `Copy`, that locates the record once and then reads its
/// elements by index or in order.
#[derive(Clone, Copy)]
pub struct ListRecord<'a> {
    state: &'a ListState,
    ordinal: Ordinal,
}

impl<'a> ListRecord<'a> {
    /// The list's ordinal in its type.
    pub fn ordinal(&self) -> Ordinal {
        self.ordinal
    }

    /// The number of elements (Java's `size`).
    pub fn len(&self) -> usize {
        todo!()
    }

    /// Whether the list has no elements.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The element ordinal at `index` (Java's `getElementOrdinal`), or
    /// `None` when `index` is not below [`len`](ListRecord::len).
    pub fn get(&self, index: usize) -> Option<Ordinal> {
        todo!()
    }

    /// The element ordinals, in order.
    pub fn iter(&self) -> ListIter<'a> {
        todo!()
    }
}

impl<'a> IntoIterator for ListRecord<'a> {
    type Item = Ordinal;
    type IntoIter = ListIter<'a>;

    fn into_iter(self) -> ListIter<'a> {
        self.iter()
    }
}

impl fmt::Debug for ListRecord<'_> {
    /// The ordinal and the element ordinals.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// The element ordinals of a list, in order, from either end. It allocates
/// nothing.
#[derive(Clone, Debug)]
pub struct ListIter<'a> {
    state: &'a ListState,
    front: u64,
    back: u64,
}

impl Iterator for ListIter<'_> {
    type Item = Ordinal;

    fn next(&mut self) -> Option<Ordinal> {
        todo!()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        todo!()
    }
}

impl DoubleEndedIterator for ListIter<'_> {
    fn next_back(&mut self) -> Option<Ordinal> {
        todo!()
    }
}

impl ExactSizeIterator for ListIter<'_> {}

impl FusedIterator for ListIter<'_> {}

/// The records of a set type: Java's `HollowSetTypeReadState`. Each record
/// is a hash table of distinct element ordinals, read through a
/// [`SetRecord`].
///
/// A set type with a hash key places each element in the bucket its key
/// fields hash to; the state holds what it needs of the element type's
/// state (Java's `HollowPrimaryKeyValueDeriver`) to look elements up by key
/// ([`SetRecord::find`]) and by ordinal ([`SetRecord::contains`]).
///
/// The state is immutable and `Send + Sync`.
pub struct SetState {
    inner: CollectionInner,
}

impl SetState {
    /// The type's schema.
    pub fn schema(&self) -> &SetSchema {
        todo!()
    }

    /// The ordinals that hold a record ([`TypeState::populated_ordinals`](super::TypeState::populated_ordinals)).
    pub fn populated_ordinals(&self) -> &OrdinalSet {
        todo!()
    }

    /// The highest ordinal the type has room for ([`TypeState::max_ordinal`](super::TypeState::max_ordinal)).
    pub fn max_ordinal(&self) -> Option<Ordinal> {
        todo!()
    }

    /// The number of shards ([`TypeState::shard_count`](super::TypeState::shard_count)).
    pub fn shard_count(&self) -> u32 {
        todo!()
    }

    /// The types of the hash key's fields, in key order: the type of the
    /// field each key path ends at, or a reference for a path ending in `!`
    /// (Java's `getKeyDeriver().getFieldTypes()`).
    ///
    /// `None` when the type declares no hash key, or when the key cannot be
    /// bound to this state because a type on a key path is not in it
    /// (filtered out, or absent from the data model); Java then has no key
    /// deriver either, and [`SetRecord::find`] finds nothing.
    pub fn hash_key_types(&self) -> Option<&[FieldType]> {
        todo!()
    }

    /// The set at `ordinal`, or `None` when `ordinal` holds no record.
    pub fn record(&self, ordinal: Ordinal) -> Option<SetRecord<'_>> {
        todo!()
    }

    /// Every set of the state, in ascending ordinal order.
    pub fn records(&self) -> impl ExactSizeIterator<Item = SetRecord<'_>> {
        self.populated_ordinals().iter().map(|ordinal| SetRecord {
            state: self,
            ordinal,
        })
    }
}

impl fmt::Debug for SetState {
    /// A summary: the schema, the record count and the shard count.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// One set record (Java's `GenericHollowSet` and generated `HollowSet`): a
/// borrowed view, `Copy`.
#[derive(Clone, Copy)]
pub struct SetRecord<'a> {
    state: &'a SetState,
    ordinal: Ordinal,
}

impl<'a> SetRecord<'a> {
    /// The set's ordinal in its type.
    pub fn ordinal(&self) -> Ordinal {
        self.ordinal
    }

    /// The number of elements (Java's `size`).
    pub fn len(&self) -> usize {
        todo!()
    }

    /// Whether the set has no elements.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The element ordinals in bucket order, the order Java iterates them
    /// in.
    pub fn iter(&self) -> SetIter<'a> {
        todo!()
    }

    /// Whether the set holds the record at `element` of the element type
    /// (Java's `contains`). The set is probed by the element's hash key, or
    /// by its ordinal for a type without one; when the declared key cannot
    /// be bound to the state ([`SetState::hash_key_types`] is `None`) the
    /// set is scanned.
    pub fn contains(&self, element: Ordinal) -> bool {
        todo!()
    }

    /// The element whose hash key fields equal `key`, in key field order
    /// (Java's `findElement`), or `None`.
    ///
    /// The key is converted to the key fields' types as [`KeyValue`](super::KeyValue)
    /// describes, and the set probed from the bucket the key hashes to (with
    /// Java's `SetMapKeyHasher`, so that sets written by Java are found).
    /// It finds nothing, and never panics, when the type declares no hash
    /// key or it cannot be bound ([`SetState::hash_key_types`]), when the
    /// key has the wrong number of values or a value that does not convert,
    /// and when a value is [`Null`](super::KeyValue::Null) (Java throws).
    /// When several elements share a key, it returns the first in probe
    /// order.
    ///
    /// O(1) expected; no allocation for any key.
    pub fn find<K: Key>(&self, key: K) -> Option<Ordinal> {
        todo!()
    }
}

impl<'a> IntoIterator for SetRecord<'a> {
    type Item = Ordinal;
    type IntoIter = SetIter<'a>;

    fn into_iter(self) -> SetIter<'a> {
        self.iter()
    }
}

impl fmt::Debug for SetRecord<'_> {
    /// The ordinal and the element ordinals in bucket order.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// The element ordinals of a set, in bucket order. It allocates nothing
/// and knows how many elements remain.
#[derive(Clone, Debug)]
pub struct SetIter<'a> {
    state: &'a SetState,
    bucket: u64,
    remaining: usize,
}

impl Iterator for SetIter<'_> {
    type Item = Ordinal;

    fn next(&mut self) -> Option<Ordinal> {
        todo!()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl ExactSizeIterator for SetIter<'_> {}

impl FusedIterator for SetIter<'_> {}

/// The records of a map type: Java's `HollowMapTypeReadState`. Each record
/// is a hash table of key and value ordinals, read through a
/// [`MapRecord`]; keys are hashed by the type's hash key, as a set's
/// elements are (see [`SetState`]).
///
/// The state is immutable and `Send + Sync`.
pub struct MapState {
    inner: CollectionInner,
}

impl MapState {
    /// The type's schema.
    pub fn schema(&self) -> &MapSchema {
        todo!()
    }

    /// The ordinals that hold a record ([`TypeState::populated_ordinals`](super::TypeState::populated_ordinals)).
    pub fn populated_ordinals(&self) -> &OrdinalSet {
        todo!()
    }

    /// The highest ordinal the type has room for ([`TypeState::max_ordinal`](super::TypeState::max_ordinal)).
    pub fn max_ordinal(&self) -> Option<Ordinal> {
        todo!()
    }

    /// The number of shards ([`TypeState::shard_count`](super::TypeState::shard_count)).
    pub fn shard_count(&self) -> u32 {
        todo!()
    }

    /// The types of the hash key's fields (of the key type), as
    /// [`SetState::hash_key_types`] describes.
    pub fn hash_key_types(&self) -> Option<&[FieldType]> {
        todo!()
    }

    /// The map at `ordinal`, or `None` when `ordinal` holds no record.
    pub fn record(&self, ordinal: Ordinal) -> Option<MapRecord<'_>> {
        todo!()
    }

    /// Every map of the state, in ascending ordinal order.
    pub fn records(&self) -> impl ExactSizeIterator<Item = MapRecord<'_>> {
        self.populated_ordinals().iter().map(|ordinal| MapRecord {
            state: self,
            ordinal,
        })
    }
}

impl fmt::Debug for MapState {
    /// A summary: the schema, the record count and the shard count.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// One map record (Java's `GenericHollowMap` and generated `HollowMap`): a
/// borrowed view, `Copy`. Entries are `(key ordinal, value ordinal)` pairs.
#[derive(Clone, Copy)]
pub struct MapRecord<'a> {
    state: &'a MapState,
    ordinal: Ordinal,
}

impl<'a> MapRecord<'a> {
    /// The map's ordinal in its type.
    pub fn ordinal(&self) -> Ordinal {
        self.ordinal
    }

    /// The number of entries (Java's `size`).
    pub fn len(&self) -> usize {
        todo!()
    }

    /// Whether the map has no entries.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The entries, as `(key, value)` ordinals, in bucket order, the order
    /// Java iterates them in.
    pub fn iter(&self) -> MapIter<'a> {
        todo!()
    }

    /// The value ordinal for the key record at `key` (Java's `get`), or
    /// `None`. The map is probed by the key record's hash key, or by its
    /// ordinal for a key type without one, and scanned when the declared
    /// key cannot be bound ([`MapState::hash_key_types`] is `None`).
    pub fn get(&self, key: Ordinal) -> Option<Ordinal> {
        todo!()
    }

    /// The entry whose key's hash key fields equal `key`, as `(key, value)`
    /// ordinals (Java's `findEntry`; `findKey` and `findValue` are its two
    /// halves). Keys convert, and the lookup finds nothing, as for
    /// [`SetRecord::find`].
    ///
    /// O(1) expected; no allocation for any key.
    pub fn find<K: Key>(&self, key: K) -> Option<(Ordinal, Ordinal)> {
        todo!()
    }
}

impl<'a> IntoIterator for MapRecord<'a> {
    type Item = (Ordinal, Ordinal);
    type IntoIter = MapIter<'a>;

    fn into_iter(self) -> MapIter<'a> {
        self.iter()
    }
}

impl fmt::Debug for MapRecord<'_> {
    /// The ordinal and the entries in bucket order.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// The entries of a map, as `(key, value)` ordinals, in bucket order. It
/// allocates nothing and knows how many entries remain.
#[derive(Clone, Debug)]
pub struct MapIter<'a> {
    state: &'a MapState,
    bucket: u64,
    remaining: usize,
}

impl Iterator for MapIter<'_> {
    type Item = (Ordinal, Ordinal);

    fn next(&mut self) -> Option<(Ordinal, Ordinal)> {
        todo!()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl ExactSizeIterator for MapIter<'_> {}

impl FusedIterator for MapIter<'_> {}
