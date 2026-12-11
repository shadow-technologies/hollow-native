// SPDX-License-Identifier: Apache-2.0

//! Typed handles of collection and enum records.
//!
//! A handle is the bound view of its type and where its record is, as a
//! struct's handle is ([`RecordAt`](super::RecordAt)): the record located
//! by the iteration that handed the handle out ([`View::all`](super::View::all)),
//! or the ordinal a reference holds, located when the handle is read. A
//! getter returning a collection thus costs what reading its reference
//! costs (Java's generated `HollowList`, `HollowSet` and `HollowMap` are
//! lazy the same way), and iterating a type's collections locates each
//! once. A handle of an ordinal that holds no record reads as empty.
//!
//! An element (key, value) is read as its type's value at the ordinal the
//! collection stores. An ordinal that holds no record (a dangling element,
//! which no producer writes, but a corrupt or filtered state may hold) is
//! skipped by the iterators and `None` from [`ListRef::get`] for a
//! one-field type (`String`, the boxed scalars); for a struct or a
//! collection, whose handles keep their ordinal however the state reads,
//! it is a handle that reads as absent (getters `None`, collections empty),
//! as Java's generated API reads one.

use std::fmt;
use std::marker::PhantomData;

use super::bind::maybe;
use super::{EnumView, HollowEnum, HollowType, ListView, MapView, SetView};
use crate::read::{HollowStr, Key, ListRecord, MapRecord, Ordinal, SetRecord};

/// Where a collection handle's record is: located, or an ordinal to locate.
#[derive(Clone, Copy, Debug)]
enum At<R> {
    Located(R),
    Ordinal(Ordinal),
}

/// Reads the element record at `ordinal` into an owned value; the type is
/// named `type_name` in the state (the model's name for it, which a field
/// option may make another than `T`'s default).
fn read_element<T: HollowType>(
    view: &T::TypeView,
    ordinal: Ordinal,
    type_name: impl FnOnce() -> String,
) -> Result<T, super::Error> {
    match T::get(view, ordinal) {
        Some(value) => T::read_owned(value),
        None => Err(super::Error::MissingRecord {
            type_name: type_name(),
            ordinal,
        }),
    }
}

/// A list record read through a typed view: Java's generated `HollowList`
/// (`ListOfActor`). `Copy`, five words: the list type's bound view and
/// where its record is: located by [`View::all`](super::View::all), or
/// the ordinal a reference holds, located when the handle is read.
///
/// Elements are read as `T`'s [`Value`](HollowType::Value): handles for
/// structs, values for scalars and strings. An element that cannot be read
/// as a value (a boxed `Integer` whose value is null, which Java's mapper
/// writes for `Integer.MIN_VALUE`, or an ordinal that holds no record) is
/// `None` from [`get`](ListRef::get) and skipped by [`iter`](ListRef::iter);
/// [`record`](ListRef::record) reads the element ordinals as stored.
pub struct ListRef<'a, T: HollowType> {
    view: &'a ListView<T>,
    at: At<ListRecord<'a>>,
}

impl<'a, T: HollowType> ListRef<'a, T> {
    /// The list at `ordinal` of the type bound as `view`.
    pub(crate) fn new(view: &'a ListView<T>, ordinal: Ordinal) -> ListRef<'a, T> {
        ListRef {
            view,
            at: At::Ordinal(ordinal),
        }
    }

    /// The list `record`, located, of the type bound as `view`.
    pub(crate) fn located(view: &'a ListView<T>, record: ListRecord<'a>) -> ListRef<'a, T> {
        ListRef {
            view,
            at: At::Located(record),
        }
    }

    /// The list's ordinal.
    #[inline]
    pub fn ordinal(self) -> Ordinal {
        match self.at {
            At::Located(record) => record.ordinal(),
            At::Ordinal(ordinal) => ordinal,
        }
    }

    /// The record as stored, its element ordinals in the element type's
    /// state; `None` when the ordinal holds no record.
    #[inline]
    pub fn record(self) -> Option<ListRecord<'a>> {
        match self.at {
            At::Located(record) => Some(record),
            At::Ordinal(ordinal) => self.view.record(ordinal),
        }
    }

    /// The number of elements stored (Java's `size`).
    pub fn len(self) -> usize {
        self.record().map_or(0, |r| r.len())
    }

    /// Whether the list has no elements.
    pub fn is_empty(self) -> bool {
        self.len() == 0
    }

    /// The element at `index` (Java's `get`), or `None` when `index` is not
    /// below [`len`](ListRef::len) or the element cannot be read.
    pub fn get(self, index: usize) -> Option<T::Value<'a>> {
        T::get(self.view.element(), self.record()?.get(index)?)
    }

    /// The elements, in order. Allocates nothing.
    #[inline]
    pub fn iter(self) -> impl Iterator<Item = T::Value<'a>> + 'a {
        let element = self.view.element();
        maybe(self.record().map(|r| r.iter())).filter_map(move |ordinal| T::get(element, ordinal))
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
        let element = self.view.element();
        maybe(self.record().map(|r| r.iter()))
            .map(|ordinal| read_element::<T>(element, ordinal, || self.view.element_type()))
            .collect()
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
        f.debug_struct("ListRef")
            .field("ordinal", &self.ordinal())
            .field("record", &self.record())
            .finish()
    }
}

/// A set record read through a typed view: Java's generated `HollowSet`.
/// `Copy`; elements as for [`ListRef`], in the set's bucket
/// order, the order Java iterates them in.
pub struct SetRef<'a, T: HollowType> {
    view: &'a SetView<T>,
    at: At<SetRecord<'a>>,
}

impl<'a, T: HollowType> SetRef<'a, T> {
    /// The set at `ordinal` of the type bound as `view`.
    pub(crate) fn new(view: &'a SetView<T>, ordinal: Ordinal) -> SetRef<'a, T> {
        SetRef {
            view,
            at: At::Ordinal(ordinal),
        }
    }

    /// The set `record`, located, of the type bound as `view`.
    pub(crate) fn located(view: &'a SetView<T>, record: SetRecord<'a>) -> SetRef<'a, T> {
        SetRef {
            view,
            at: At::Located(record),
        }
    }

    /// The set's ordinal.
    #[inline]
    pub fn ordinal(self) -> Ordinal {
        match self.at {
            At::Located(record) => record.ordinal(),
            At::Ordinal(ordinal) => ordinal,
        }
    }

    /// The record as stored; `None` when the ordinal holds no record.
    #[inline]
    pub fn record(self) -> Option<SetRecord<'a>> {
        match self.at {
            At::Located(record) => Some(record),
            At::Ordinal(ordinal) => self.view.record(ordinal),
        }
    }

    /// The number of elements (Java's `size`).
    pub fn len(self) -> usize {
        self.record().map_or(0, |r| r.len())
    }

    /// Whether the set has no elements.
    pub fn is_empty(self) -> bool {
        self.len() == 0
    }

    /// The elements, in bucket order. Allocates nothing.
    #[inline]
    pub fn iter(self) -> impl Iterator<Item = T::Value<'a>> + 'a {
        let element = self.view.element();
        maybe(self.record().map(|r| r.iter())).filter_map(move |ordinal| T::get(element, ordinal))
    }

    /// Whether the set holds the element record at `element` (Java's
    /// `contains`); see [`SetRecord::contains`].
    pub fn contains(self, element: Ordinal) -> bool {
        self.record().is_some_and(|r| r.contains(element))
    }

    /// The element whose hash key fields equal `key` (Java's
    /// `findElement`), as [`SetRecord::find`] finds it, read as a value.
    pub fn find<K: Key>(self, key: K) -> Option<T::Value<'a>> {
        T::get(self.view.element(), self.record()?.find(key)?)
    }

    /// Reads the set into a `Vec` of owned elements, in bucket order; the
    /// field's Rust collection is built from it by
    /// [`Field::read_owned`](super::Field::read_owned).
    ///
    /// # Errors
    ///
    /// As [`ListRef::read_owned`].
    pub fn read_owned(self) -> Result<Vec<T>, super::Error> {
        let element = self.view.element();
        maybe(self.record().map(|r| r.iter()))
            .map(|ordinal| read_element::<T>(element, ordinal, || self.view.element_type()))
            .collect()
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
        f.debug_struct("SetRef")
            .field("ordinal", &self.ordinal())
            .field("record", &self.record())
            .finish()
    }
}

/// A map record read through a typed view: Java's generated `HollowMap`.
/// `Copy`; entries as `(key, value)` values, in bucket order,
/// with [`ListRef`]'s rules for what cannot be read.
pub struct MapRef<'a, K: HollowType, V: HollowType> {
    view: &'a MapView<K, V>,
    at: At<MapRecord<'a>>,
}

impl<'a, K: HollowType, V: HollowType> MapRef<'a, K, V> {
    /// The map at `ordinal` of the type bound as `view`.
    pub(crate) fn new(view: &'a MapView<K, V>, ordinal: Ordinal) -> MapRef<'a, K, V> {
        MapRef {
            view,
            at: At::Ordinal(ordinal),
        }
    }

    /// The map `record`, located, of the type bound as `view`.
    pub(crate) fn located(view: &'a MapView<K, V>, record: MapRecord<'a>) -> MapRef<'a, K, V> {
        MapRef {
            view,
            at: At::Located(record),
        }
    }

    /// The entry of the key and value records at `k` and `v`, read as
    /// values.
    #[inline]
    fn entry(self, (k, v): (Ordinal, Ordinal)) -> Option<(K::Value<'a>, V::Value<'a>)> {
        Some((K::get(self.view.key(), k)?, V::get(self.view.value(), v)?))
    }

    /// The map's ordinal.
    #[inline]
    pub fn ordinal(self) -> Ordinal {
        match self.at {
            At::Located(record) => record.ordinal(),
            At::Ordinal(ordinal) => ordinal,
        }
    }

    /// The record as stored; `None` when the ordinal holds no record.
    #[inline]
    pub fn record(self) -> Option<MapRecord<'a>> {
        match self.at {
            At::Located(record) => Some(record),
            At::Ordinal(ordinal) => self.view.record(ordinal),
        }
    }

    /// The number of entries (Java's `size`).
    pub fn len(self) -> usize {
        self.record().map_or(0, |r| r.len())
    }

    /// Whether the map has no entries.
    pub fn is_empty(self) -> bool {
        self.len() == 0
    }

    /// The entries, in bucket order (Java's `entrySet`). Allocates nothing.
    #[inline]
    pub fn iter(self) -> impl Iterator<Item = (K::Value<'a>, V::Value<'a>)> + 'a {
        maybe(self.record().map(|r| r.iter())).filter_map(move |entry| self.entry(entry))
    }

    /// The value for the key record at `key` (Java's `get`); see
    /// [`MapRecord::get`].
    pub fn get(self, key: Ordinal) -> Option<V::Value<'a>> {
        V::get(self.view.value(), self.record()?.get(key)?)
    }

    /// The entry whose key's hash key fields equal `key` (Java's
    /// `findEntry`; `findKey` and `findValue` are its halves), as
    /// [`MapRecord::find`] finds it.
    pub fn find<Q: Key>(self, key: Q) -> Option<(K::Value<'a>, V::Value<'a>)> {
        self.entry(self.record()?.find(key)?)
    }

    /// Reads the map into a `Vec` of owned entries, in bucket order.
    ///
    /// # Errors
    ///
    /// As [`ListRef::read_owned`].
    pub fn read_owned(self) -> Result<Vec<(K, V)>, super::Error> {
        maybe(self.record().map(|r| r.iter()))
            .map(|(k, v)| {
                Ok((
                    read_element::<K>(self.view.key(), k, || self.view.key_type())?,
                    read_element::<V>(self.view.value(), v, || self.view.value_type())?,
                ))
            })
            .collect()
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
        f.debug_struct("MapRef")
            .field("ordinal", &self.ordinal())
            .field("record", &self.record())
            .finish()
    }
}

/// A record of an enum type read through a typed view: its `_name`, and the
/// variant it names. `Copy`, two words.
pub struct EnumRef<'a, E> {
    view: &'a EnumView,
    ordinal: Ordinal,
    variant: PhantomData<fn() -> E>,
}

impl<'a, E: HollowEnum> EnumRef<'a, E> {
    /// The record at `ordinal` of the enum type bound as `view`: what a
    /// derived enum's [`HollowType::get`] returns.
    pub fn new(view: &'a EnumView, ordinal: Ordinal) -> EnumRef<'a, E> {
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
        self.view.name(self.ordinal)
    }

    /// The variant the record names, `None` when its name is null or names
    /// no variant (a newer producer's). A lookup: each record's variant is
    /// found when the view is bound.
    #[inline]
    pub fn get(self) -> Option<E> {
        E::from_index(self.view.variant(self.ordinal)?)
    }

    /// The variant, for [`HollowType::read_owned`].
    ///
    /// # Errors
    ///
    /// [`Error::Null`](super::Error::Null) and
    /// [`Error::UnknownEnumName`](super::Error::UnknownEnumName).
    pub fn read_owned(self) -> Result<E, super::Error> {
        if let Some(variant) = self.get() {
            return Ok(variant);
        }
        let name = self.name().ok_or(super::Error::Null)?;
        Err(super::Error::UnknownEnumName {
            name: name.to_string(),
        })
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
        f.debug_struct("EnumRef")
            .field("ordinal", &self.ordinal)
            .field("name", &self.view.name(self.ordinal))
            .finish()
    }
}
