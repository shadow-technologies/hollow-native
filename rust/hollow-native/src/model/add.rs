// SPDX-License-Identifier: Apache-2.0

//! The object mapper's runtime: adding a value's records, depth first.

use std::fmt;

use super::HollowType;
use crate::read::Ordinal;
use crate::write::{Error, Writer};

/// Adding one record of a mapped type: what [`HollowType::add`] is given.
///
/// It holds the [`Writer`] and the type's place in the mapping resolved for
/// the write state (its registered type, its field layout, and the
/// resolved places of the types its fields reference), so that a derived
/// `add` writes fields by position and nested records find their types
/// without a lookup. Exactly one of [`object`](AddContext::object),
/// [`list`](AddContext::list), [`set`](AddContext::set) and
/// [`map`](AddContext::map) is called.
pub struct AddContext<'c, 'a> {
    writer: &'c mut Writer<'a>,
}

impl<'c, 'a> AddContext<'c, 'a> {
    /// Starts the record of the object type being added, every field null.
    ///
    /// # Errors
    ///
    /// [`Error::CycleWritten`] when the state is closed to records.
    pub fn object(&mut self) -> Result<ObjectWriter<'_, 'a>, Error> {
        todo!()
    }

    /// Adds each element (a record of `T`, through its own
    /// [`HollowType::add`]), then the list of their ordinals, in order, and
    /// returns the list's ordinal.
    ///
    /// # Errors
    ///
    /// The errors of adding an element, with [`Error::Value`] naming
    /// `element`, and of [`Writer::add_list`].
    pub fn list<'v, T: HollowType>(
        &mut self,
        elements: impl IntoIterator<Item = &'v T>,
    ) -> Result<Ordinal, Error> {
        todo!()
    }

    /// Adds each element, then the set of their ordinals, and returns its
    /// ordinal. Elements are added in the order given: callers that hold an
    /// unordered collection sort it first (see the [module](super)
    /// documentation, "Determinism").
    ///
    /// # Errors
    ///
    /// As [`list`](AddContext::list).
    pub fn set<'v, T: HollowType>(
        &mut self,
        elements: impl IntoIterator<Item = &'v T>,
    ) -> Result<Ordinal, Error> {
        todo!()
    }

    /// Adds each key and value (key first), then the map of their ordinals,
    /// and returns its ordinal. Entries are added in the order given.
    ///
    /// # Errors
    ///
    /// As [`list`](AddContext::list), naming `key` or `value`.
    pub fn map<'v, K: HollowType, V: HollowType>(
        &mut self,
        entries: impl IntoIterator<Item = (&'v K, &'v V)>,
    ) -> Result<Ordinal, Error> {
        todo!()
    }
}

impl fmt::Debug for AddContext<'_, '_> {
    /// The type being added.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// The record of a mapped object type being added
/// ([`AddContext::object`]): a derived `add` writes each field through
/// [`field`](ObjectWriter::field), by its position, then calls
/// [`add`](ObjectWriter::add).
pub struct ObjectWriter<'c, 'a> {
    writer: &'c mut Writer<'a>,
}

impl<'a> ObjectWriter<'_, 'a> {
    /// The field at `position` (its place among the fields the type's
    /// [`describe`](HollowType::describe) described), which
    /// [`Field::write`](super::Field::write) writes.
    ///
    /// # Panics
    ///
    /// When `position` is not a position of the type: a derive bug, since
    /// positions are generated from the same declaration as the description.
    pub fn field(&mut self, position: usize) -> FieldWriter<'_, 'a> {
        todo!()
    }

    /// Adds the record and returns its ordinal, as
    /// [`ObjectRecord::add`](crate::write::ObjectRecord::add) does.
    ///
    /// # Errors
    ///
    /// As [`ObjectRecord::add`](crate::write::ObjectRecord::add).
    pub fn add(self) -> Result<Ordinal, Error> {
        todo!()
    }
}

impl fmt::Debug for ObjectWriter<'_, '_> {
    /// The type and the fields written so far.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// One field of a mapped record being added: what
/// [`Field::write`](super::Field::write) is given.
///
/// The setters store an inline value and refuse what the mapping refuses
/// (see the [module](super) documentation): unlike
/// [`ObjectRecord`](crate::write::ObjectRecord)'s, `set_int` refuses
/// `i32::MIN` and `set_long` `i64::MIN` with [`Error::Value`], naming the
/// type and field. A field left unset is null.
pub struct FieldWriter<'r, 'a> {
    writer: &'r mut Writer<'a>,
    position: usize,
}

impl<'a> FieldWriter<'_, 'a> {
    /// Sets an `int` field.
    ///
    /// # Errors
    ///
    /// [`Error::Value`] for `i32::MIN`, Hollow's null.
    pub fn set_int(&mut self, value: i32) -> Result<(), Error> {
        todo!()
    }

    /// Sets a `long` field.
    ///
    /// # Errors
    ///
    /// [`Error::Value`] for `i64::MIN`, Hollow's null.
    pub fn set_long(&mut self, value: i64) -> Result<(), Error> {
        todo!()
    }

    /// Sets a `float` field; NaN is stored as Java's canonical NaN.
    pub fn set_float(&mut self, value: f32) {
        todo!()
    }

    /// Sets a `double` field; NaN is stored as Java's canonical NaN.
    pub fn set_double(&mut self, value: f64) {
        todo!()
    }

    /// Sets a `boolean` field.
    pub fn set_bool(&mut self, value: bool) {
        todo!()
    }

    /// Sets a `string` field.
    pub fn set_str(&mut self, value: &str) {
        todo!()
    }

    /// Sets a `bytes` field.
    pub fn set_bytes(&mut self, value: &[u8]) {
        todo!()
    }

    /// Leaves the field null: what an `Option` field writes for `None`.
    pub fn set_null(&mut self) {
        todo!()
    }

    /// Sets a reference field: `add` adds the referenced record (and what
    /// it references) through the context of the referenced type, typically
    /// `|cx| value.add(cx)`, and the field takes its ordinal.
    ///
    /// # Errors
    ///
    /// `add`'s.
    pub fn set_reference<F>(&mut self, add: F) -> Result<(), Error>
    where
        F: FnOnce(&mut AddContext<'_, 'a>) -> Result<Ordinal, Error>,
    {
        todo!()
    }

    /// The [`Error::Value`] that refuses this field's value for `reason`:
    /// for a [`Field`](super::Field) implementation with checks of its own,
    /// such as a `u64` above `i64::MAX`.
    pub fn refuse(&self, reason: &'static str) -> Error {
        todo!()
    }
}

impl fmt::Debug for FieldWriter<'_, '_> {
    /// The type and the field.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}
