// SPDX-License-Identifier: Apache-2.0

//! The records of an object type, read by field position, through typed
//! columns, or as dynamically typed values.
//!
//! An object type's records are spread over a power of two of shards:
//! ordinal `o` lives in shard `o & (shards - 1)` at shard ordinal
//! `o >> log2(shards)`. A shard is one packed array of fixed-length
//! records, each field as wide as its values need ([`FieldLayout`]), and
//! one byte array per `string` or `bytes` field, whose fixed-length slot in
//! a record holds where the record's bytes end (Java's
//! `HollowObjectTypeDataElements`).

use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use super::{Error, HollowStr, Ordinal, OrdinalSet};
use crate::encoding::varint::{zigzag_decode_int, zigzag_decode_long};
use crate::packed::PackedArray;
use crate::schema::{FieldType, ObjectSchema, Schema};

/// The bits of a null `float` (Java's `HollowObjectWriteRecord`): a NaN
/// that Java's `Float.floatToIntBits` never produces.
pub(crate) const NULL_FLOAT_BITS: u32 = 0x7fc0_0001;
/// The bits of a null `double`.
pub(crate) const NULL_DOUBLE_BITS: u64 = 0x7ff8_0000_0000_0001;

/// The type of a field as the readers need it: one byte, kept next to the
/// field's position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldKind {
    Int,
    Long,
    Boolean,
    Float,
    Double,
    String,
    Bytes,
    Reference,
}

impl FieldKind {
    pub(crate) fn of(field_type: &FieldType) -> FieldKind {
        match field_type {
            FieldType::Int => FieldKind::Int,
            FieldType::Long => FieldKind::Long,
            FieldType::Boolean => FieldKind::Boolean,
            FieldType::Float => FieldKind::Float,
            FieldType::Double => FieldKind::Double,
            FieldType::String => FieldKind::String,
            FieldType::Bytes => FieldKind::Bytes,
            FieldType::Reference(_) => FieldKind::Reference,
        }
    }

    /// Reports whether the field's values are bytes kept apart from the
    /// record, the record holding where they end.
    pub(crate) fn is_var(self) -> bool {
        matches!(self, FieldKind::String | FieldKind::Bytes)
    }
}

/// Where a field is in the records of one shard, and how to read it:
/// everything a read needs, computed once at load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FieldLayout {
    /// The field's bit offset within a record.
    pub(crate) offset: u64,
    /// The field's width in bits, at most 64.
    pub(crate) width: u32,
    pub(crate) kind: FieldKind,
    /// All ones of the field's width: the null value of an `int`, `long`,
    /// `boolean` or reference field.
    pub(crate) mask: u64,
    /// The bit that marks a null `string` or `bytes` value; the other bits
    /// are the end offset of the value's bytes. A field of width 0 has its
    /// null bit at bit 63, which it never holds: its values are empty.
    pub(crate) null_bit: u64,
}

impl FieldLayout {
    pub(crate) fn new(kind: FieldKind, offset: u64, width: u32) -> Self {
        FieldLayout {
            offset,
            width,
            kind,
            mask: crate::packed::width_mask(width),
            null_bit: 1 << (width.wrapping_sub(1) & 63),
        }
    }
}

/// One shard of an object type: a fixed-length record of
/// `bits_per_record` bits per shard ordinal, and one byte array per
/// `string` or `bytes` field.
///
/// The loader has checked that the records of every ordinal up to the
/// shard's max ordinal lie within `fixed`, and that the end offsets of
/// every variable-length field never decrease and stay within its bytes.
#[derive(Debug)]
pub(crate) struct ObjectShard {
    /// The number of shard ordinals the shard has room for: its max
    /// ordinal plus one.
    pub(crate) records: u32,
    pub(crate) bits_per_record: u64,
    /// One per field of the state's schema, in schema order.
    pub(crate) fields: Box<[FieldLayout]>,
    pub(crate) fixed: PackedArray,
    /// The bytes of each field; empty for a fixed-length field.
    pub(crate) var_data: Box<[Box<[u8]>]>,
}

/// The records of an object type: Java's `HollowObjectTypeReadState`, and
/// the reads of its `GenericHollowObject`.
///
/// # Reading a field
///
/// A field is read by its position in [`schema`](ObjectState::schema)'s
/// fields, looked up once with [`field_index`](ObjectState::field_index):
///
/// ```
/// # use hollow_native::read::ReadState;
/// # let blob = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/edge-dedup-snapshot-1.blob"))?;
/// # let state = ReadState::read_snapshot(&blob[..])?;
/// let movies = state.object_type("Movie").ok_or("no Movie type")?;
/// let id = movies.field_index("id").ok_or("no id field")?;
/// let mut sum = 0;
/// for ordinal in movies.populated_ordinals() {
///     if let Some(id) = movies.read_long(ordinal, id) {
///         sum += id;
///     }
/// }
/// assert_eq!(sum, 1 + 2 + 3 + 4);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// Reading several fields of one record, [`record`](ObjectState::record)
/// locates the record once and reads its fields with the same methods.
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
    /// Always [`Schema::Object`]: [`TypeState::schema`](super::TypeState::schema)
    /// returns it as a [`Schema`].
    schema: Schema,
    shards: Box<[Arc<ObjectShard>]>,
    shard_mask: u32,
    shard_shift: u32,
    populated: OrdinalSet,
    max_ordinal: Option<Ordinal>,
}

impl ObjectState {
    /// Assembles a state from loaded and checked shards, one per field
    /// layout of `schema`; `shards.len()` is a power of two.
    pub(crate) fn new(
        schema: ObjectSchema,
        shards: Box<[Arc<ObjectShard>]>,
        populated: OrdinalSet,
        max_ordinal: Option<Ordinal>,
    ) -> Self {
        debug_assert!(shards.len().is_power_of_two());
        ObjectState {
            schema: Schema::Object(schema),
            shard_mask: shards.len() as u32 - 1,
            shard_shift: shards.len().trailing_zeros(),
            shards,
            populated,
            max_ordinal,
        }
    }

    /// The type's schema, without the fields a filter excluded.
    pub fn schema(&self) -> &ObjectSchema {
        match &self.schema {
            Schema::Object(schema) => schema,
            _ => unreachable!("an object state holds an object schema"),
        }
    }

    /// The schema, as the kind-independent accessors return it.
    pub(crate) fn any_schema(&self) -> &Schema {
        &self.schema
    }

    /// The ordinals that hold a record ([`TypeState::populated_ordinals`](super::TypeState::populated_ordinals)).
    pub fn populated_ordinals(&self) -> &OrdinalSet {
        &self.populated
    }

    /// The highest ordinal the type has room for ([`TypeState::max_ordinal`](super::TypeState::max_ordinal)).
    pub fn max_ordinal(&self) -> Option<Ordinal> {
        self.max_ordinal
    }

    /// The number of shards ([`TypeState::shard_count`](super::TypeState::shard_count)).
    pub fn shard_count(&self) -> u32 {
        self.shards.len() as u32
    }

    /// The shards, in shard order.
    pub(crate) fn shards(&self) -> &[Arc<ObjectShard>] {
        &self.shards
    }

    /// The position of the field named `name` in the schema's fields, or
    /// `None` when the type has no such field (or a filter excluded it).
    /// Positions are stable for the life of the state and of the states
    /// derived from it by deltas.
    pub fn field_index(&self, name: &str) -> Option<usize> {
        self.schema().fields().iter().position(|f| f.name() == name)
    }

    /// The record at `ordinal`, located once for reads of several of its
    /// fields, or `None` when `ordinal` holds no record.
    #[inline]
    pub fn record(&self, ordinal: Ordinal) -> Option<ObjectRecord<'_>> {
        if !self.populated.contains(ordinal) {
            return None;
        }
        Some(self.locate(ordinal))
    }

    /// Every record of the state, in ascending ordinal order.
    pub fn records(&self) -> impl ExactSizeIterator<Item = ObjectRecord<'_>> {
        self.populated.iter().map(|ordinal| self.locate(ordinal))
    }

    /// The record at a populated `ordinal`, or at any ordinal of a shard's
    /// records: the shard is always one of the state's, and the loader
    /// checked that every populated ordinal has its record.
    #[inline]
    fn locate(&self, ordinal: Ordinal) -> ObjectRecord<'_> {
        let shard = &self.shards[(ordinal & self.shard_mask) as usize];
        ObjectRecord {
            shard,
            base: u64::from(ordinal >> self.shard_shift) * shard.bits_per_record,
            ordinal,
        }
    }

    /// Whether the field at `field` of the record at `ordinal` is null
    /// (Java's `isNull`), for a field of any type; also `true` when
    /// `ordinal` holds no record or `field` is out of range. Cheaper than a
    /// read for `string` and `bytes` fields, which it does not decode.
    #[inline]
    pub fn is_null(&self, ordinal: Ordinal, field: usize) -> bool {
        self.record(ordinal).is_none_or(|r| r.is_null(field))
    }

    /// Reads an `int` field (Java's `readInt`, with `None` for its
    /// `Integer.MIN_VALUE` null sentinel).
    #[inline]
    pub fn read_int(&self, ordinal: Ordinal, field: usize) -> Option<i32> {
        self.record(ordinal)?.read_int(field)
    }

    /// Reads a `long` field (Java's `readLong`).
    #[inline]
    pub fn read_long(&self, ordinal: Ordinal, field: usize) -> Option<i64> {
        self.record(ordinal)?.read_long(field)
    }

    /// Reads a `boolean` field (Java's `readBoolean`).
    #[inline]
    pub fn read_bool(&self, ordinal: Ordinal, field: usize) -> Option<bool> {
        self.record(ordinal)?.read_bool(field)
    }

    /// Reads a `float` field (Java's `readFloat`, with `None` for null
    /// rather than NaN). Every bit pattern other than null's is returned as
    /// stored, other NaNs included.
    #[inline]
    pub fn read_float(&self, ordinal: Ordinal, field: usize) -> Option<f32> {
        self.record(ordinal)?.read_float(field)
    }

    /// Reads a `double` field (Java's `readDouble`), as
    /// [`read_float`](ObjectState::read_float) does.
    #[inline]
    pub fn read_double(&self, ordinal: Ordinal, field: usize) -> Option<f64> {
        self.record(ordinal)?.read_double(field)
    }

    /// Reads a reference field: the ordinal of the referenced record, to be
    /// read from the state of the field's referenced type (Java's
    /// `readOrdinal`, with `None` for its `-1`).
    #[inline]
    pub fn read_ref(&self, ordinal: Ordinal, field: usize) -> Option<Ordinal> {
        self.record(ordinal)?.read_ref(field)
    }

    /// Reads a `bytes` field, borrowed from the state without copying
    /// (Java's `readBytes`, which copies).
    #[inline]
    pub fn read_bytes(&self, ordinal: Ordinal, field: usize) -> Option<&[u8]> {
        self.record(ordinal)?.read_bytes(field)
    }

    /// Reads a `string` field as a borrowed view of the stored text (Java's
    /// `readString`, which builds a `String`); see [`HollowStr`].
    #[inline]
    pub fn read_str(&self, ordinal: Ordinal, field: usize) -> Option<HollowStr<'_>> {
        self.record(ordinal)?.read_str(field)
    }

    /// Reads a field of any type as a [`FieldValue`] of the field's type,
    /// for generic code that does not know the data model: a tool, a dump,
    /// a stringifier. `None` as for the typed reads (except that the type
    /// always matches). Typed reads are faster: they skip the dispatch on
    /// the field's type.
    #[inline]
    pub fn read_value(&self, ordinal: Ordinal, field: usize) -> Option<FieldValue<'_>> {
        self.record(ordinal)?.read_value(field)
    }
}

impl fmt::Debug for ObjectState {
    /// A summary: the schema's name, the record count and the shard count.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ObjectState")
            .field("name", &self.schema.name())
            .field("records", &self.populated.len())
            .field("shards", &self.shards.len())
            .finish()
    }
}

/// One record of an object type (Java's `GenericHollowObject`): a
/// borrowed view, `Copy`, that locates the record once and then reads its
/// fields by position, with the reads of [`ObjectState`] and the same
/// `None` for a null, a position the type does not have and a field of
/// another type.
///
/// ```
/// # use hollow_native::read::ReadState;
/// # let blob = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/edge-dedup-snapshot-1.blob"))?;
/// # let state = ReadState::read_snapshot(&blob[..])?;
/// let movies = state.object_type("Movie").ok_or("no Movie type")?;
/// let (id, title) = (movies.field_index("id").unwrap(), movies.field_index("title").unwrap());
/// for movie in movies.records() {
///     let id = movie.read_long(id);
///     let title = movie.read_ref(title);
///     assert!(id.is_some());
///     assert_eq!(title.is_none(), id == Some(4), "movie 4 has no title");
/// }
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy)]
pub struct ObjectRecord<'a> {
    shard: &'a ObjectShard,
    /// The bit offset of the record in the shard's fixed-length data.
    base: u64,
    ordinal: Ordinal,
}

impl<'a> ObjectRecord<'a> {
    /// The record's ordinal in its type.
    #[inline]
    pub fn ordinal(&self) -> Ordinal {
        self.ordinal
    }

    /// The layout of field `field`, of any type.
    #[inline]
    fn any_layout(&self, field: usize) -> Option<&'a FieldLayout> {
        self.shard.fields.get(field)
    }

    /// The layout of field `field` when it is of kind `kind`.
    #[inline]
    fn layout(&self, field: usize, kind: FieldKind) -> Option<&'a FieldLayout> {
        self.any_layout(field).filter(|l| l.kind == kind)
    }

    /// The raw value of a field in this record.
    #[inline]
    fn raw(&self, layout: &FieldLayout) -> u64 {
        self.shard
            .fixed
            .get(self.base + layout.offset, layout.width)
    }

    /// Whether the field at `field` is null, for a field of any type; also
    /// `true` when `field` is out of range.
    #[inline]
    pub fn is_null(&self, field: usize) -> bool {
        let Some(layout) = self.any_layout(field) else {
            return true;
        };
        let raw = self.raw(layout);
        match layout.kind {
            FieldKind::Float => raw as u32 == NULL_FLOAT_BITS,
            FieldKind::Double => raw == NULL_DOUBLE_BITS,
            FieldKind::String | FieldKind::Bytes => raw & layout.null_bit != 0,
            FieldKind::Reference => ref_value(raw, layout).is_none(),
            FieldKind::Int | FieldKind::Long | FieldKind::Boolean => raw == layout.mask,
        }
    }

    /// Reads an `int` field.
    #[inline]
    pub fn read_int(&self, field: usize) -> Option<i32> {
        self.layout(field, FieldKind::Int)
            .and_then(|l| self.int_at(l))
    }

    /// Reads a `long` field.
    #[inline]
    pub fn read_long(&self, field: usize) -> Option<i64> {
        self.layout(field, FieldKind::Long)
            .and_then(|l| self.long_at(l))
    }

    /// Reads a `boolean` field.
    #[inline]
    pub fn read_bool(&self, field: usize) -> Option<bool> {
        self.layout(field, FieldKind::Boolean)
            .and_then(|l| self.bool_at(l))
    }

    /// Reads a `float` field.
    #[inline]
    pub fn read_float(&self, field: usize) -> Option<f32> {
        self.layout(field, FieldKind::Float)
            .and_then(|l| self.float_at(l))
    }

    /// Reads a `double` field.
    #[inline]
    pub fn read_double(&self, field: usize) -> Option<f64> {
        self.layout(field, FieldKind::Double)
            .and_then(|l| self.double_at(l))
    }

    /// Reads a reference field: the ordinal of the referenced record.
    #[inline]
    pub fn read_ref(&self, field: usize) -> Option<Ordinal> {
        self.layout(field, FieldKind::Reference)
            .and_then(|l| ref_value(self.raw(l), l))
    }

    /// Reads a `string` field, borrowing its bytes from the state.
    #[inline]
    pub fn read_str(&self, field: usize) -> Option<HollowStr<'a>> {
        self.layout(field, FieldKind::String)
            .and_then(|l| self.var_at(field, l))
            .map(HollowStr::from_stored)
    }

    /// Reads a `bytes` field, borrowing them from the state.
    #[inline]
    pub fn read_bytes(&self, field: usize) -> Option<&'a [u8]> {
        self.layout(field, FieldKind::Bytes)
            .and_then(|l| self.var_at(field, l))
    }

    /// Reads a field as `T` (see [`Column`]): `None` when it is null, when
    /// `field` is not a position of the schema, and when the field is not of
    /// `T`'s type. What the typed layer's bound views read through.
    #[inline]
    pub(crate) fn read_as<T: ColumnType + ?Sized>(&self, field: usize) -> Option<T::Value<'a>> {
        let layout = self.layout(field, T::KIND)?;
        T::read(*self, field, layout)
    }

    /// Reads a field of any type as a [`FieldValue`] of the field's type.
    #[inline]
    pub fn read_value(&self, field: usize) -> Option<FieldValue<'a>> {
        let layout = self.any_layout(field)?;
        match layout.kind {
            FieldKind::Int => self.int_at(layout).map(FieldValue::Int),
            FieldKind::Long => self.long_at(layout).map(FieldValue::Long),
            FieldKind::Boolean => self.bool_at(layout).map(FieldValue::Bool),
            FieldKind::Float => self.float_at(layout).map(FieldValue::Float),
            FieldKind::Double => self.double_at(layout).map(FieldValue::Double),
            FieldKind::Reference => ref_value(self.raw(layout), layout).map(FieldValue::Ref),
            FieldKind::String => self
                .var_at(field, layout)
                .map(|b| FieldValue::String(HollowStr::from_stored(b))),
            FieldKind::Bytes => self.var_at(field, layout).map(FieldValue::Bytes),
        }
    }

    /// The raw value of a fixed-length field, `None` when it is all ones
    /// (null).
    #[inline]
    fn non_null(&self, layout: &FieldLayout) -> Option<u64> {
        let v = self.raw(layout);
        (v != layout.mask).then_some(v)
    }

    #[inline]
    fn int_at(&self, layout: &FieldLayout) -> Option<i32> {
        // A width beyond 32 bits keeps the low 32, as in Java.
        self.non_null(layout).map(|v| zigzag_decode_int(v as u32))
    }

    #[inline]
    fn long_at(&self, layout: &FieldLayout) -> Option<i64> {
        self.non_null(layout).map(zigzag_decode_long)
    }

    #[inline]
    fn bool_at(&self, layout: &FieldLayout) -> Option<bool> {
        self.non_null(layout).map(|v| v == 1)
    }

    #[inline]
    fn float_at(&self, layout: &FieldLayout) -> Option<f32> {
        let bits = self.raw(layout) as u32;
        (bits != NULL_FLOAT_BITS).then(|| f32::from_bits(bits))
    }

    #[inline]
    fn double_at(&self, layout: &FieldLayout) -> Option<f64> {
        let bits = self.raw(layout);
        (bits != NULL_DOUBLE_BITS).then(|| f64::from_bits(bits))
    }

    /// The bytes of a variable-length field: they start where the previous
    /// record's end and end where this record's say.
    #[inline]
    fn var_at(&self, field: usize, layout: &FieldLayout) -> Option<&'a [u8]> {
        let off = self.base + layout.offset;
        let end = self.shard.fixed.get(off, layout.width);
        if end & layout.null_bit != 0 {
            return None;
        }
        let start = if self.base == 0 {
            0
        } else {
            self.shard
                .fixed
                .get(off - self.shard.bits_per_record, layout.width)
                & !layout.null_bit
        };
        // The loader checked that the offsets never decrease and stay
        // within the bytes, so this never fails on a loaded state.
        self.shard
            .var_data
            .get(field)?
            .get(start as usize..end as usize)
    }
}

impl fmt::Debug for ObjectRecord<'_> {
    /// The ordinal and the values of the fields, in schema order.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ObjectRecord")
            .field("ordinal", &self.ordinal)
            .field(
                "fields",
                &(0..self.shard.fields.len())
                    .map(|i| self.read_value(i))
                    .collect::<Vec<_>>(),
            )
            .finish()
    }
}

/// A reference field's value: the ordinal, or `None` for null. A value
/// beyond the range of ordinals (only in data Java does not write) reads as
/// null, as Java's negative ordinal does.
#[inline]
fn ref_value(raw: u64, layout: &FieldLayout) -> Option<Ordinal> {
    if raw == layout.mask {
        return None;
    }
    u32::try_from(raw).ok().filter(|&o| o <= i32::MAX as u32)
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
/// ```
/// # use hollow_native::read::{Column, Ordinal, ReadState};
/// # let blob = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/edge-dedup-snapshot-1.blob"))?;
/// # let state = ReadState::read_snapshot(&blob[..])?;
/// let movies = state.object_type("Movie").ok_or("no Movie type")?;
/// let strings = state.object_type("String").ok_or("no String type")?;
/// let id: Column<i64> = Column::new(movies, "id")?;
/// let title: Column<Ordinal> = Column::new(movies, "title")?;
/// let text: Column<str> = Column::new(strings, "value")?;
/// for ordinal in movies.populated_ordinals() {
///     if title.get(ordinal).and_then(|t| text.get(t)).is_some_and(|t| t == "other") {
///         assert_eq!(id.get(ordinal), Some(3));
///     }
/// }
/// assert!(Column::<i32>::new(movies, "id").is_err(), "id is a long");
/// # Ok::<(), Box<dyn std::error::Error>>(())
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
        let schema = state.schema();
        let Some(field) = state.field_index(field_name) else {
            return Err(Error::NoSuchField {
                type_name: schema.name().to_owned(),
                field: field_name.to_owned(),
            });
        };
        let found = schema.fields()[field].field_type();
        if FieldKind::of(found) != T::KIND {
            return Err(Error::WrongFieldType {
                type_name: schema.name().to_owned(),
                field: field_name.to_owned(),
                found: found.clone(),
            });
        }
        Ok(Column {
            state: Arc::clone(state),
            field,
            value_type: PhantomData,
        })
    }

    /// Reads the field of the record at `ordinal`: `None` when it is null or
    /// `ordinal` holds no record.
    #[inline]
    pub fn get(&self, ordinal: Ordinal) -> Option<T::Value<'_>> {
        let record = self.state.record(ordinal)?;
        // The type was checked when the column was created, and every
        // shard has a layout for every field of the schema.
        let layout = record.any_layout(self.field)?;
        T::read(record, self.field, layout)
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
        let schema = self.state.schema();
        f.debug_struct("Column")
            .field("type_name", &schema.name())
            .field("field", &schema.fields()[self.field].name())
            .field("index", &self.field)
            .finish()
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

/// Whether a field of type `field_type` is read as `T`.
pub(crate) fn reads_as<T: ColumnType + ?Sized>(field_type: &FieldType) -> bool {
    FieldKind::of(field_type) == T::KIND
}

/// The sealed-trait pattern: [`ColumnType`] cannot be implemented outside
/// this crate, because it names a trait no other crate can reach. The
/// sealed trait also carries what a column needs to read its type.
mod sealed {
    use super::{ColumnType, FieldKind, FieldLayout, ObjectRecord};

    #[allow(
        unreachable_pub,
        private_interfaces,
        reason = "sealed trait: public so that a public trait can extend it, unreachable by design"
    )]
    pub trait Sealed {
        /// The kind of field the type reads.
        const KIND: FieldKind;

        /// Reads a field of kind [`KIND`](Sealed::KIND), at `field` with
        /// `layout`, of `record`.
        fn read<'a>(
            record: ObjectRecord<'a>,
            field: usize,
            layout: &FieldLayout,
        ) -> Option<<Self as ColumnType>::Value<'a>>
        where
            Self: ColumnType;
    }
}

/// Implements [`ColumnType`] for the types of the table on [`Column`].
macro_rules! column_types {
    ($($ty:ty => $value:ty, $kind:ident, |$r:ident, $f:ident, $l:ident| $read:expr;)*) => {$(
        #[allow(
            private_interfaces,
            reason = "the sealed trait cannot be named outside the crate"
        )]
        impl sealed::Sealed for $ty {
            const KIND: FieldKind = FieldKind::$kind;

            #[inline]
            fn read<'a>($r: ObjectRecord<'a>, $f: usize, $l: &FieldLayout) -> Option<$value> {
                $read
            }
        }
        impl ColumnType for $ty {
            type Value<'a> = $value;
        }
    )*};
}

column_types! {
    i32 => i32, Int, |r, _f, l| r.int_at(l);
    i64 => i64, Long, |r, _f, l| r.long_at(l);
    bool => bool, Boolean, |r, _f, l| r.bool_at(l);
    f32 => f32, Float, |r, _f, l| r.float_at(l);
    f64 => f64, Double, |r, _f, l| r.double_at(l);
    str => HollowStr<'a>, String, |r, f, l| r.var_at(f, l).map(HollowStr::from_stored);
    [u8] => &'a [u8], Bytes, |r, f, l| r.var_at(f, l);
    Ordinal => Ordinal, Reference, |r, _f, l| ref_value(r.raw(l), l);
}
