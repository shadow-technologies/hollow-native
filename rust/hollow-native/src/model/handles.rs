// SPDX-License-Identifier: Apache-2.0

//! Typed handles of collection and enum records.

use std::fmt;
use std::marker::PhantomData;

use super::{BoxedView, HollowEnum, HollowType};
use crate::read::{HollowStr, Key, ListRecord, MapRecord, Ordinal, SetRecord};

/// A list record read through a typed view: Java's generated `HollowList`
/// (`ListOfActor`). `Copy`, three words: the located record and the
/// element type's bound view.
///
/// Elements are read as `T`'s [`Value`](HollowType::Value): handles for
/// structs, values for scalars and strings. An element that cannot be read
/// as a value (a boxed `Integer` whose value is null, which Java's mapper
/// writes for `Integer.MIN_VALUE`, or an ordinal that holds no record) is
/// `None` from [`get`](ListRef::get) and skipped by [`iter`](ListRef::iter);
/// [`record`](ListRef::record) reads the element ordinals as stored.
pub struct ListRef<'a, T: HollowType> {
    record: ListRecord<'a>,
    element: &'a T::TypeView,
}

impl<'a, T: HollowType> ListRef<'a, T> {
    /// The list's ordinal.
    pub fn ordinal(self) -> Ordinal {
        self.record.ordinal()
    }

    /// The number of elements stored (Java's `size`).
    pub fn len(self) -> usize {
        self.record.len()
    }

    /// Whether the list has no elements.
    pub fn is_empty(self) -> bool {
        self.record.is_empty()
    }

    /// The element at `index` (Java's `get`), or `None` when `index` is not
    /// below [`len`](ListRef::len) or the element cannot be read.
    pub fn get(self, index: usize) -> Option<T::Value<'a>> {
        todo!()
    }

    /// The elements, in order. Allocates nothing.
    pub fn iter(self) -> impl Iterator<Item = T::Value<'a>> + 'a {
        std::iter::from_fn(move || -> Option<T::Value<'a>> { todo!() })
    }

    /// The record as stored: its element ordinals, in the element type's
    /// state.
    pub fn record(self) -> ListRecord<'a> {
        self.record
    }

    /// Reads the list into a `Vec` of owned elements (Java's
    /// `HollowObjectMapper.readHollowRecord`).
    ///
    /// # Errors
    ///
    /// As [`HollowType::read_owned`] for an element, and
    /// [`Error::MissingRecord`](super::Error::MissingRecord) for an element
    /// that cannot be read.
    pub fn read_owned(self) -> Result<Vec<T>, super::Error> {
        todo!()
    }
}

impl<T: HollowType> Clone for ListRef<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: HollowType> Copy for ListRef<'_, T> {}

impl<T: HollowType> fmt::Debug for ListRef<'_, T> {
    /// The ordinal and the element ordinals.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.record, f)
    }
}

/// A set record read through a typed view: Java's generated `HollowSet`.
/// `Copy`, three words; elements as for [`ListRef`], in the set's bucket
/// order, the order Java iterates them in.
pub struct SetRef<'a, T: HollowType> {
    record: SetRecord<'a>,
    element: &'a T::TypeView,
}

impl<'a, T: HollowType> SetRef<'a, T> {
    /// The set's ordinal.
    pub fn ordinal(self) -> Ordinal {
        self.record.ordinal()
    }

    /// The number of elements (Java's `size`).
    pub fn len(self) -> usize {
        self.record.len()
    }

    /// Whether the set has no elements.
    pub fn is_empty(self) -> bool {
        self.record.is_empty()
    }

    /// The elements, in bucket order. Allocates nothing.
    pub fn iter(self) -> impl Iterator<Item = T::Value<'a>> + 'a {
        std::iter::from_fn(move || -> Option<T::Value<'a>> { todo!() })
    }

    /// Whether the set holds the element record at `element` (Java's
    /// `contains`); see [`SetRecord::contains`].
    pub fn contains(self, element: Ordinal) -> bool {
        self.record.contains(element)
    }

    /// The element whose hash key fields equal `key` (Java's
    /// `findElement`), as [`SetRecord::find`] finds it, read as a value.
    pub fn find<K: Key>(self, key: K) -> Option<T::Value<'a>> {
        todo!()
    }

    /// The record as stored.
    pub fn record(self) -> SetRecord<'a> {
        self.record
    }

    /// Reads the set into a `Vec` of owned elements, in bucket order; the
    /// field's Rust collection is built from it by
    /// [`Field::read_owned`](super::Field::read_owned).
    ///
    /// # Errors
    ///
    /// As [`ListRef::read_owned`].
    pub fn read_owned(self) -> Result<Vec<T>, super::Error> {
        todo!()
    }
}

impl<T: HollowType> Clone for SetRef<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: HollowType> Copy for SetRef<'_, T> {}

impl<T: HollowType> fmt::Debug for SetRef<'_, T> {
    /// The ordinal and the element ordinals.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.record, f)
    }
}

/// A map record read through a typed view: Java's generated `HollowMap`.
/// `Copy`; entries as `(key, value)` values, in bucket order, with
/// [`ListRef`]'s rules for what cannot be read.
pub struct MapRef<'a, K: HollowType, V: HollowType> {
    record: MapRecord<'a>,
    key: &'a K::TypeView,
    value: &'a V::TypeView,
}

impl<'a, K: HollowType, V: HollowType> MapRef<'a, K, V> {
    /// The map's ordinal.
    pub fn ordinal(self) -> Ordinal {
        self.record.ordinal()
    }

    /// The number of entries (Java's `size`).
    pub fn len(self) -> usize {
        self.record.len()
    }

    /// Whether the map has no entries.
    pub fn is_empty(self) -> bool {
        self.record.is_empty()
    }

    /// The entries, in bucket order (Java's `entrySet`). Allocates nothing.
    pub fn iter(self) -> impl Iterator<Item = (K::Value<'a>, V::Value<'a>)> + 'a {
        std::iter::from_fn(move || -> Option<(K::Value<'a>, V::Value<'a>)> { todo!() })
    }

    /// The value for the key record at `key` (Java's `get`); see
    /// [`MapRecord::get`].
    pub fn get(self, key: Ordinal) -> Option<V::Value<'a>> {
        todo!()
    }

    /// The entry whose key's hash key fields equal `key` (Java's
    /// `findEntry`; `findKey` and `findValue` are its halves), as
    /// [`MapRecord::find`] finds it.
    pub fn find<Q: Key>(self, key: Q) -> Option<(K::Value<'a>, V::Value<'a>)> {
        todo!()
    }

    /// The record as stored.
    pub fn record(self) -> MapRecord<'a> {
        self.record
    }

    /// Reads the map into a `Vec` of owned entries, in bucket order.
    ///
    /// # Errors
    ///
    /// As [`ListRef::read_owned`].
    pub fn read_owned(self) -> Result<Vec<(K, V)>, super::Error> {
        todo!()
    }
}

impl<K: HollowType, V: HollowType> Clone for MapRef<'_, K, V> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<K: HollowType, V: HollowType> Copy for MapRef<'_, K, V> {}

impl<K: HollowType, V: HollowType> fmt::Debug for MapRef<'_, K, V> {
    /// The ordinal and the entries' ordinals.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.record, f)
    }
}

/// A record of an enum type read through a typed view: its `_name`, and the
/// variant it names. `Copy`, two words.
pub struct EnumRef<'a, E> {
    view: &'a BoxedView<str>,
    ordinal: Ordinal,
    variant: PhantomData<fn() -> E>,
}

impl<'a, E: HollowEnum> EnumRef<'a, E> {
    /// The record at `ordinal` of the enum type bound as `view`: what a
    /// derived enum's [`HollowType::get`] returns.
    pub fn new(view: &'a BoxedView<str>, ordinal: Ordinal) -> EnumRef<'a, E> {
        EnumRef {
            view,
            ordinal,
            variant: PhantomData,
        }
    }

    /// The record's ordinal.
    pub fn ordinal(self) -> Ordinal {
        self.ordinal
    }

    /// The `_name` as stored, `None` when it is null.
    pub fn name(self) -> Option<HollowStr<'a>> {
        self.view.get(self.ordinal)
    }

    /// The variant the record names, `None` when its name is null or names
    /// no variant (a newer producer's).
    pub fn get(self) -> Option<E> {
        self.name().and_then(E::from_name)
    }

    /// The variant, for [`HollowType::read_owned`].
    ///
    /// # Errors
    ///
    /// [`Error::Null`](super::Error::Null) and
    /// [`Error::UnknownEnumName`](super::Error::UnknownEnumName).
    pub fn read_owned(self) -> Result<E, super::Error> {
        todo!()
    }
}

impl<E> Clone for EnumRef<'_, E> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<E> Copy for EnumRef<'_, E> {}

impl<E> fmt::Debug for EnumRef<'_, E> {
    /// The ordinal and the name.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}
