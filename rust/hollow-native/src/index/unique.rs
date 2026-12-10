// SPDX-License-Identifier: Apache-2.0

//! The unique key index: one record per key.

use std::fmt;

use super::{Error, Updatable};
use crate::read::{FieldValue, Key, Ordinal, ReadState};
use crate::schema::FieldType;

/// Finds the record of an object type with a given key, made of one or more
/// field paths: Java's `HollowPrimaryKeyIndex` (and `HollowUniqueKeyIndex`),
/// for the type's primary key or any other.
///
/// A key should identify one record. The producer does not enforce it: when
/// several records share a key, [`find`](UniqueKeyIndex::find) returns one
/// of them (the lowest ordinal, in an index built from scratch), and
/// [`duplicate_keys`](UniqueKeyIndex::duplicate_keys) reports them.
///
/// The index is an open-addressed table of ordinals, bit-packed; it stores
/// no key values and reads them from the state it holds
/// ([`state`](UniqueKeyIndex::state)), whose ordinals it returns. It is
/// immutable and `Send + Sync`; see the [module](super) documentation for
/// field paths, key conversions and nulls.
#[must_use = "an index is immutable: updated returns the new index rather than changing this one"]
pub struct UniqueKeyIndex {
    inner: UniqueInner,
}

/// The table, the key paths bound to the state, and the state. Designed by
/// the implementation.
struct UniqueInner {}

impl UniqueKeyIndex {
    /// Indexes the object type `type_name` of `state` by the primary key
    /// its schema declares (Java's `HollowPrimaryKeyIndex(engine,
    /// primaryKey)`).
    ///
    /// O(records of the type).
    ///
    /// # Errors
    ///
    /// [`Error::NoPrimaryKey`] when the schema declares none, and otherwise
    /// as [`UniqueKeyIndex::new`].
    pub fn primary_key(state: &ReadState, type_name: &str) -> Result<UniqueKeyIndex, Error> {
        todo!()
    }

    /// Indexes the object type `type_name` of `state` by the given field
    /// paths, in key order (Java's `HollowPrimaryKeyIndex(engine, type,
    /// fieldPaths...)`).
    ///
    /// O(records of the type).
    ///
    /// # Errors
    ///
    /// - [`Error::NoSuchType`], [`Error::NotAnObjectType`]: the type is not
    ///   an object type of `state`;
    /// - [`Error::NoFieldPaths`]: `field_paths` is empty;
    /// - [`Error::InvalidFieldPath`]: a path does not resolve;
    /// - [`Error::NullKeyField`]: a record's key path crosses a null
    ///   reference, which Java cannot index either (it throws a
    ///   `NullPointerException`).
    pub fn new<I>(
        state: &ReadState,
        type_name: &str,
        field_paths: I,
    ) -> Result<UniqueKeyIndex, Error>
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        todo!()
    }

    /// The ordinal of the record whose key fields equal `key`, in key order
    /// (Java's `getMatchingOrdinal`), or `None`.
    ///
    /// Values convert as [`KeyValue`](crate::read::KeyValue) documents. As
    /// in Java, a null `int` or `long` field matches `i32::MIN` or
    /// `i64::MIN`, a null `boolean` or `string` field matches
    /// [`KeyValue::Null`](crate::read::KeyValue::Null), and NaN matches
    /// nothing. A key that cannot match (see
    /// [`check_key`](UniqueKeyIndex::check_key)) finds nothing; Java throws.
    ///
    /// O(1) expected; no allocation for any key, `string` keys included.
    pub fn find<K: Key>(&self, key: K) -> Option<Ordinal> {
        todo!()
    }

    /// Whether `key` can be looked up: `Ok` when it has a value for each
    /// field and each converts to its field's type (whether or not a
    /// record has the key), and otherwise why [`find`](UniqueKeyIndex::find)
    /// will find nothing.
    ///
    /// # Errors
    ///
    /// [`Error::KeyLength`], [`Error::KeyValueType`] or
    /// [`Error::NullKeyValue`].
    pub fn check_key<K: Key>(&self, key: K) -> Result<(), Error> {
        todo!()
    }

    /// Whether two or more records share a key (Java's
    /// `containsDuplicates`). O(1): counted when the index is built or
    /// updated.
    pub fn contains_duplicates(&self) -> bool {
        todo!()
    }

    /// The keys that two or more records share, each once, with how many
    /// records share it, in the order of their first record (Java's
    /// `getDuplicateKeys`, which can report a key twice). Take as many as
    /// you need: `duplicate_keys().take(10)`.
    ///
    /// Keys compare as Java's `HollowReadFieldUtils.fieldsAreEqual` does:
    /// NaN equals NaN and null equals null. Scans the table: O(records).
    pub fn duplicate_keys(&self) -> impl Iterator<Item = DuplicateKey<'_>> {
        std::iter::from_fn(|| -> Option<DuplicateKey<'_>> { todo!() })
    }

    /// The state the index was built over (or updated to): every ordinal
    /// the index returns is an ordinal of this state, which is where to
    /// read the record.
    pub fn state(&self) -> &ReadState {
        todo!()
    }

    /// The indexed object type's name.
    pub fn type_name(&self) -> &str {
        todo!()
    }

    /// The key's field paths, as given (Java's `getPrimaryKey().getFieldPaths()`).
    pub fn field_paths(&self) -> &[String] {
        todo!()
    }

    /// The types of the key's fields, in key order: the type of the field
    /// each path ends at, or a reference for a path ending in `!` (Java's
    /// `getFieldTypes`).
    pub fn field_types(&self) -> &[FieldType] {
        todo!()
    }

    /// The approximate memory the index holds, in bytes, excluding the
    /// state it reads (Java's `approxHeapFootprintInBytes`).
    pub fn approx_heap_size(&self) -> usize {
        todo!()
    }

    /// The index over `next` (Java's delta updates of a listening index,
    /// without changing `self`).
    ///
    /// - When the indexed type, and the types its key paths cross, are the
    ///   same in `next` ([`TypeState::ptr_eq`](crate::read::TypeState::ptr_eq)),
    ///   the result shares this index's table: O(key paths).
    /// - When `next` descends from this index's state by deltas
    ///   ([`ReadState::changes_since`]) and few records changed, the result
    ///   is a copy of the table with the removed records taken out and the
    ///   added ones put in, as Java's delta update does: O(table / 64 +
    ///   changes).
    /// - Otherwise (a snapshot in between, more than a tenth of the records
    ///   removed, a table that would be too full or too empty, ordinals that
    ///   need more bits) it is built from scratch over `next`.
    ///
    /// # Errors
    ///
    /// The errors of [`UniqueKeyIndex::new`] over `next`, such as a type
    /// that `next` no longer holds.
    pub fn updated(&self, next: &ReadState) -> Result<UniqueKeyIndex, Error> {
        todo!()
    }
}

impl Updatable for UniqueKeyIndex {
    fn state(&self) -> &ReadState {
        UniqueKeyIndex::state(self)
    }

    fn updated(&self, next: &ReadState) -> Result<UniqueKeyIndex, Error> {
        UniqueKeyIndex::updated(self, next)
    }
}

impl fmt::Debug for UniqueKeyIndex {
    /// The type, the field paths and the number of records indexed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// A key that two or more records share ([`UniqueKeyIndex::duplicate_keys`]):
/// Java's `HollowPrimaryKeyIndex.DuplicateKeyInfo`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct DuplicateKey<'a> {
    /// The key's values, one per field in key order, `None` for a null
    /// field (and, as in Java, for the values Hollow reads nulls as:
    /// `i32::MIN`, `i64::MIN`, NaN). Strings and bytes borrow the state.
    pub key: Vec<Option<FieldValue<'a>>>,
    /// The number of records with the key.
    pub count: usize,
    /// The lowest ordinal of a record with the key.
    pub first_ordinal: Ordinal,
}
