// SPDX-License-Identifier: Apache-2.0

//! The changes of an incremental cycle, keyed by primary key.

// Not built yet: the incremental producer phase implements it.
#![allow(
    unused_variables,
    dead_code,
    reason = "implemented with the incremental producer"
)]

use std::fmt;

use super::{Error, Ordinal, Writer};
use crate::model::HollowType;
use crate::read::Key;

/// The changes an incremental cycle makes to the previous state, keyed by
/// type and primary key: the event map of Java's
/// `HollowProducer.Incremental`, applied by
/// [`WriteState::apply_mutations`](super::WriteState::apply_mutations).
///
/// Created empty by [`WriteState::mutations`](super::WriteState::mutations)
/// and filled from any number of threads (every method takes `&self`): an
/// [`IncrementalProducer`](crate::producer::IncrementalProducer) hands its
/// populate closure the mutations of its cycle. Each change names a record
/// of an object type with a primary key, by the values of its key fields; a
/// later change to a key replaces an earlier one, except
/// [`add_if_absent`](Mutations::add_if_absent), which never replaces a
/// change already made.
///
/// Records to add are encoded when given, with every record they refer to,
/// independently of the write state (Java's `FlatRecord`, an internal
/// carrier here): a mutation holds its own copy and the value can be
/// dropped at once.
///
/// ```no_run
/// use hollow_native::read::KeyValue;
/// use hollow_native::write::WriteState;
///
/// # fn f(mut state: WriteState) -> Result<(), hollow_native::write::Error> {
/// let movie = state.object_type("Movie")?;
/// let (id, title) = (movie.field_index("id").unwrap(), movie.field_index("title").unwrap());
/// let changes = state.mutations();
/// changes.add_or_modify_with(|w| w.object(&movie).set_long(id, 6).set_str(title, "Inception").add())?;
/// changes.delete_key("Movie", 7i64)?;
/// changes.delete_key("Movie", &[KeyValue::Long(8)][..])?;
/// state.apply_mutations(changes, None)?;
/// # Ok(()) }
/// ```
pub struct Mutations {
    inner: MutationsInner,
}

/// The state's type registry, the per-type key encoders, and the changes in
/// the order their keys were first changed, under a lock. Designed by the
/// implementation.
struct MutationsInner {}

impl Mutations {
    /// Adds `value`, or replaces the record of the previous state with the
    /// same primary key (and what only it referenced): Java's
    /// `addOrModify`. `T` maps to an object type with a primary key.
    ///
    /// # Errors
    ///
    /// [`Error::NoPrimaryKey`], the errors of [`Writer::add`] encoding the
    /// value, and [`Error::Value`] for a record whose key field is null
    /// (it could not be found again).
    pub fn add_or_modify<T: HollowType>(&self, value: &T) -> Result<(), Error> {
        todo!()
    }

    /// Adds `value` unless the previous state holds a record with the same
    /// primary key, or a change for that key was already made: Java's
    /// `addIfAbsent`.
    ///
    /// # Errors
    ///
    /// As [`add_or_modify`](Mutations::add_or_modify).
    pub fn add_if_absent<T: HollowType>(&self, value: &T) -> Result<(), Error> {
        todo!()
    }

    /// Removes the record with `value`'s primary key, and what only it
    /// referenced: Java's `delete(Object)`. Deleting a key the previous state
    /// does not hold does nothing.
    ///
    /// # Errors
    ///
    /// As [`add_or_modify`](Mutations::add_or_modify).
    pub fn delete<T: HollowType>(&self, value: &T) -> Result<(), Error> {
        todo!()
    }

    /// Removes the record of `type_name` whose primary key fields equal
    /// `key`, in key order: Java's `delete(RecordPrimaryKey)`. Keys are any
    /// [`Key`], converted to the key fields' types as
    /// [`KeyValue`](crate::read::KeyValue) documents: `6i64`,
    /// `("The Matrix", 1999)`, or a slice of `KeyValue`s built at run time.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownType`], [`Error::NoPrimaryKey`], and
    /// [`Error::KeyMismatch`] for a key that cannot match.
    pub fn delete_key<K: Key>(&self, type_name: &str, key: K) -> Result<(), Error> {
        todo!()
    }

    /// [`add_or_modify`](Mutations::add_or_modify) for a record built at run
    /// time: `build` adds the record and the records it refers to through
    /// the writer it is given (with the type handles of
    /// [`WriteState::object_type`](super::WriteState::object_type) and the
    /// like) and returns the ordinal [`ObjectRecord::add`](super::ObjectRecord::add)
    /// gave the record that is changed. The writer encodes into the
    /// mutation, not into the state.
    ///
    /// # Errors
    ///
    /// `build`'s error, and as [`add_or_modify`](Mutations::add_or_modify).
    pub fn add_or_modify_with<F>(&self, build: F) -> Result<(), Error>
    where
        F: FnOnce(&mut Writer<'_>) -> Result<Ordinal, Error>,
    {
        todo!()
    }

    /// [`add_if_absent`](Mutations::add_if_absent) for a record built at run
    /// time, as [`add_or_modify_with`](Mutations::add_or_modify_with).
    ///
    /// # Errors
    ///
    /// As [`add_or_modify_with`](Mutations::add_or_modify_with).
    pub fn add_if_absent_with<F>(&self, build: F) -> Result<(), Error>
    where
        F: FnOnce(&mut Writer<'_>) -> Result<Ordinal, Error>,
    {
        todo!()
    }

    /// The number of keys changed so far.
    pub fn len(&self) -> usize {
        todo!()
    }

    /// Whether no key was changed.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl fmt::Debug for Mutations {
    /// The number of keys deleted and added or modified, per type.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}
