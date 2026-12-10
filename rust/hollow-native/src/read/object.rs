// SPDX-License-Identifier: Apache-2.0

//! The records of an object type, read by field position, through typed
//! columns, or as dynamically typed values.

use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use super::{Error, HollowStr, Ordinal, OrdinalSet};
use crate::schema::ObjectSchema;

/// The records of an object type: Java's `HollowObjectTypeReadState`, and
/// the reads of its `GenericHollowObject`.
///
/// # Reading a field
///
/// A field is read by its position in [`schema`](ObjectState::schema)'s
/// fields, looked up once with [`field_index`](ObjectState::field_index):
///
/// ```no_run
/// # use hollow_native::read::ObjectState;
/// # fn f(movies: &ObjectState) -> Option<()> {
/// let year = movies.field_index("releaseYear")?;
/// let mut sum = 0i64;
/// for ordinal in movies.populated_ordinals() {
///     if let Some(y) = movies.read_int(ordinal, year) {
///         sum += i64::from(y);
///     }
/// }
/// # Some(())
/// # }
/// ```
///
/// Every read returns `None` when the field is null, when `ordinal` holds
/// no record in this state (there are no ghost records), when `field` is
/// not a position of the schema, and when the field at `field` is not of
/// the type the method reads. A read never reinterprets the bits of a field
/// of another type, never panics, and is never undefined behaviour,
/// whatever the arguments. These checks are a comparison each against data
/// the read loads anyway; a [`Column`] skips the type check, done once when
/// it is created.
///
/// Nulls follow Hollow's encoding: an `int`, `long`, `boolean` or reference
/// field whose bits are all ones, a `float` or `double` holding the reserved
/// NaN bit pattern of null (any other NaN is a value), a `string` or
/// `bytes` field flagged null.
///
/// The state is immutable and `Send + Sync`: reads may run on any number of
/// threads without locks.
pub struct ObjectState {
    inner: ObjectInner,
}

/// The packed records of an object state: shards, per-field bit layout,
/// variable-length data, populated ordinals. Designed by the
/// implementation.
struct ObjectInner {}

impl ObjectState {
    /// The type's schema, without the fields a filter excluded.
    pub fn schema(&self) -> &ObjectSchema {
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

    /// The position of the field named `name` in the schema's fields, or
    /// `None` when the type has no such field (or a filter excluded it).
    /// Positions are stable for the life of the state and of the states
    /// derived from it by deltas.
    pub fn field_index(&self, name: &str) -> Option<usize> {
        todo!()
    }

    /// Whether the field at `field` of the record at `ordinal` is null
    /// (Java's `isNull`), for a field of any type; also `true` when
    /// `ordinal` holds no record or `field` is out of range. Cheaper than a
    /// read for `string` and `bytes` fields, which it does not decode.
    pub fn is_null(&self, ordinal: Ordinal, field: usize) -> bool {
        todo!()
    }

    /// Reads an `int` field (Java's `readInt`, with `None` for its
    /// `Integer.MIN_VALUE` null sentinel).
    pub fn read_int(&self, ordinal: Ordinal, field: usize) -> Option<i32> {
        todo!()
    }

    /// Reads a `long` field (Java's `readLong`).
    pub fn read_long(&self, ordinal: Ordinal, field: usize) -> Option<i64> {
        todo!()
    }

    /// Reads a `boolean` field (Java's `readBoolean`).
    pub fn read_bool(&self, ordinal: Ordinal, field: usize) -> Option<bool> {
        todo!()
    }

    /// Reads a `float` field (Java's `readFloat`, with `None` for null
    /// rather than NaN). Every bit pattern other than null's is returned as
    /// stored, other NaNs included.
    pub fn read_float(&self, ordinal: Ordinal, field: usize) -> Option<f32> {
        todo!()
    }

    /// Reads a `double` field (Java's `readDouble`), as
    /// [`read_float`](ObjectState::read_float) does.
    pub fn read_double(&self, ordinal: Ordinal, field: usize) -> Option<f64> {
        todo!()
    }

    /// Reads a reference field: the ordinal of the referenced record, to be
    /// read from the state of the field's referenced type (Java's
    /// `readOrdinal`, with `None` for its `-1`).
    pub fn read_ref(&self, ordinal: Ordinal, field: usize) -> Option<Ordinal> {
        todo!()
    }

    /// Reads a `bytes` field, borrowed from the state without copying
    /// (Java's `readBytes`, which copies).
    pub fn read_bytes(&self, ordinal: Ordinal, field: usize) -> Option<&[u8]> {
        todo!()
    }

    /// Reads a `string` field as a borrowed view of the stored text (Java's
    /// `readString`, which builds a `String`); see [`HollowStr`].
    pub fn read_str(&self, ordinal: Ordinal, field: usize) -> Option<HollowStr<'_>> {
        todo!()
    }

    /// Reads a field of any type as a [`FieldValue`] of the field's type,
    /// for generic code that does not know the data model: a tool, a dump,
    /// a stringifier. `None` as for the typed reads (except that the type
    /// always matches). Typed reads are faster: they skip the dispatch on
    /// the field's type.
    pub fn read_value(&self, ordinal: Ordinal, field: usize) -> Option<FieldValue<'_>> {
        todo!()
    }
}

impl fmt::Debug for ObjectState {
    /// A summary: the schema's name, the record count and the shard count.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// The value of a field, dynamically typed: one variant per field type.
/// Returned by [`ObjectState::read_value`]; null is `None` around it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FieldValue<'a> {
    /// An `int` field.
    Int(i32),
    /// A `long` field.
    Long(i64),
    /// A `boolean` field.
    Bool(bool),
    /// A `float` field.
    Float(f32),
    /// A `double` field.
    Double(f64),
    /// A `string` field, borrowed from the state.
    String(HollowStr<'a>),
    /// A `bytes` field, borrowed from the state.
    Bytes(&'a [u8]),
    /// A reference field: the referenced record's ordinal, in the state of
    /// the field's [referenced type](crate::schema::FieldType::referenced_type).
    Ref(Ordinal),
}

/// One field of an object type with a static Rust type, checked once: the
/// typed, check-once way to read a field, and what generated code reads
/// through.
///
/// [`Column::new`] finds the field by name in a state and checks that its
/// type is `T`'s; from then on, [`Column::get`] reads it by ordinal with no
/// further check than the ones that keep reads safe (the ordinal is
/// populated), and returns `T`'s value type:
///
/// | `Column<T>` | Field type | [`get`](Column::get) returns |
/// | --- | --- | --- |
/// | `Column<i32>` | `int` | `Option<i32>` |
/// | `Column<i64>` | `long` | `Option<i64>` |
/// | `Column<bool>` | `boolean` | `Option<bool>` |
/// | `Column<f32>` | `float` | `Option<f32>` |
/// | `Column<f64>` | `double` | `Option<f64>` |
/// | `Column<str>` | `string` | `Option<HollowStr<'_>>` |
/// | `Column<[u8]>` | `bytes` | `Option<&[u8]>` |
/// | `Column<Ordinal>` | a reference | `Option<Ordinal>` |
///
/// A column holds the type state it was created from (an [`Arc`] clone), so
/// it cannot be used with another: a value built from columns of one state
/// reads that state for as long as it lives. For the next version, create
/// the columns again, or reuse them when the type state did not change
/// ([`TypeState::ptr_eq`](super::TypeState::ptr_eq)).
///
/// ```no_run
/// # use std::sync::Arc;
/// # use hollow_native::read::{Column, ObjectState, Ordinal};
/// # fn f(movies: &Arc<ObjectState>) -> Result<(), hollow_native::read::Error> {
/// let id: Column<i64> = Column::new(movies, "id")?;
/// let title: Column<str> = Column::new(movies, "title")?;
/// let director: Column<Ordinal> = Column::new(movies, "director")?;
/// for ordinal in movies.populated_ordinals() {
///     if title.get(ordinal).is_some_and(|t| t == "Inception") {
///         println!("{:?} directed by {:?}", id.get(ordinal), director.get(ordinal));
///     }
/// }
/// # Ok(())
/// # }
/// ```
pub struct Column<T: ColumnType + ?Sized> {
    state: Arc<ObjectState>,
    field: usize,
    value_type: PhantomData<fn() -> *const T>,
}

impl<T: ColumnType + ?Sized> Column<T> {
    /// The column of the field named `field_name` in `state`.
    ///
    /// # Errors
    ///
    /// [`Error::NoSuchField`] when the type has no such field (or a filter
    /// excluded it), [`Error::WrongFieldType`] when the field is not of
    /// `T`'s type. Generated code that must read a field the data lacks
    /// (Java's missing-field behaviour: always null) keeps an
    /// `Option<Column<T>>`.
    pub fn new(state: &Arc<ObjectState>, field_name: &str) -> Result<Column<T>, Error> {
        todo!()
    }

    /// Reads the field of the record at `ordinal`: `None` when it is null or
    /// `ordinal` holds no record.
    pub fn get(&self, ordinal: Ordinal) -> Option<T::Value<'_>> {
        todo!()
    }

    /// The type state the column reads.
    pub fn state(&self) -> &Arc<ObjectState> {
        &self.state
    }

    /// The field's position in the state's schema.
    pub fn field_index(&self) -> usize {
        self.field
    }
}

impl<T: ColumnType + ?Sized> Clone for Column<T> {
    fn clone(&self) -> Column<T> {
        Column {
            state: Arc::clone(&self.state),
            field: self.field,
            value_type: PhantomData,
        }
    }
}

impl<T: ColumnType + ?Sized> fmt::Debug for Column<T> {
    /// The type's name, the field's name and its position.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// The Rust types a [`Column`] can read a field as, each standing for one
/// field type (see the table on [`Column`]). Sealed: implemented by this
/// crate only.
pub trait ColumnType: sealed::Sealed {
    /// What [`Column::get`] returns for a non-null field, borrowing the
    /// state for `'a` when the value is stored out of line.
    type Value<'a>;
}

/// The sealed-trait pattern: [`ColumnType`] cannot be implemented outside
/// this crate, because it names a trait no other crate can reach.
mod sealed {
    #[allow(
        unreachable_pub,
        reason = "sealed trait: public so that a public trait can extend it, unreachable by design"
    )]
    pub trait Sealed {}
}

/// Implements [`ColumnType`] for the types of the table on [`Column`].
macro_rules! column_types {
    ($($ty:ty => $value:ty;)*) => {$(
        impl sealed::Sealed for $ty {}
        impl ColumnType for $ty {
            type Value<'a> = $value;
        }
    )*};
}

column_types! {
    i32 => i32;
    i64 => i64;
    bool => bool;
    f32 => f32;
    f64 => f64;
    str => HollowStr<'a>;
    [u8] => &'a [u8];
    Ordinal => Ordinal;
}
