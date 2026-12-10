// SPDX-License-Identifier: Apache-2.0

//! The records of an object type and the reads of their fields.

use super::populated::Populated;
use super::string::HollowStr;
use crate::encoding::varint::{zigzag_decode_int, zigzag_decode_long};
use crate::packed::PackedArray;
use crate::schema::{FieldType, ObjectSchema};

/// The bits of a null `float` (Java's `HollowObjectWriteRecord`): a NaN
/// that Java's `Float.floatToIntBits` never produces.
pub const NULL_FLOAT_BITS: u32 = 0x7fc0_0001;
/// The bits of a null `double`.
pub const NULL_DOUBLE_BITS: u64 = 0x7ff8_0000_0000_0001;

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
/// The loader has checked that the records of every ordinal up to
/// `max_ordinal` lie within `fixed`, and that the end offsets of every
/// variable-length field never decrease and stay within its bytes.
#[derive(Debug)]
pub(crate) struct ObjectShard {
    pub(crate) bits_per_record: u64,
    pub(crate) fields: Box<[FieldLayout]>,
    pub(crate) fixed: PackedArray,
    /// The bytes of each field; empty for a fixed-length field.
    pub(crate) var_data: Box<[Box<[u8]>]>,
}

/// The records of an object type.
///
/// A record is read by ordinal and field position, either directly
/// ([`ObjectState::read_int`] and so on) or through a [`Record`], which
/// locates the record once for reads of several of its fields. A read
/// returns `None` for an ordinal that is not populated, a position the type
/// does not have, a field of another type, and a null value.
#[derive(Debug)]
pub struct ObjectState {
    schema: ObjectSchema,
    shards: Box<[ObjectShard]>,
    shard_mask: u32,
    shard_shift: u32,
    populated: Populated,
}

impl ObjectState {
    /// Assembles a state from loaded and checked shards; `shards.len()` is
    /// a power of two.
    pub(crate) fn new(
        schema: ObjectSchema,
        shards: Box<[ObjectShard]>,
        populated: Populated,
    ) -> Self {
        debug_assert!(shards.len().is_power_of_two());
        ObjectState {
            schema,
            shard_mask: shards.len() as u32 - 1,
            shard_shift: shards.len().trailing_zeros(),
            shards,
            populated,
        }
    }

    /// The type's schema.
    pub fn schema(&self) -> &ObjectSchema {
        &self.schema
    }

    /// The ordinals that hold a record.
    pub fn populated(&self) -> &Populated {
        &self.populated
    }

    /// The number of shards.
    pub fn shard_count(&self) -> usize {
        self.shards.len()
    }

    /// The record of `ordinal`, or `None` when it is not populated.
    #[inline]
    pub fn record(&self, ordinal: u32) -> Option<Record<'_>> {
        if !self.populated.contains(ordinal) {
            return None;
        }
        #[cfg(any(spike_get = "unchecked", spike_get = "bytes56u"))]
        #[allow(unsafe_code)]
        // SAFETY: measurement only; the mask is below the shard count.
        let shard = unsafe {
            self.shards
                .get_unchecked((ordinal & self.shard_mask) as usize)
        };
        #[cfg(not(any(spike_get = "unchecked", spike_get = "bytes56u")))]
        let shard = &self.shards[(ordinal & self.shard_mask) as usize];
        let shard_ordinal = ordinal >> self.shard_shift;
        Some(Record {
            shard,
            base: u64::from(shard_ordinal) * shard.bits_per_record,
        })
    }

    /// Reads an `int` field.
    #[inline]
    pub fn read_int(&self, ordinal: u32, field: usize) -> Option<i32> {
        self.record(ordinal)?.read_int(field)
    }

    /// Reads a `long` field.
    #[inline]
    pub fn read_long(&self, ordinal: u32, field: usize) -> Option<i64> {
        self.record(ordinal)?.read_long(field)
    }

    /// Reads a `boolean` field.
    #[inline]
    pub fn read_boolean(&self, ordinal: u32, field: usize) -> Option<bool> {
        self.record(ordinal)?.read_boolean(field)
    }

    /// Reads a `float` field.
    #[inline]
    pub fn read_float(&self, ordinal: u32, field: usize) -> Option<f32> {
        self.record(ordinal)?.read_float(field)
    }

    /// Reads a `double` field.
    #[inline]
    pub fn read_double(&self, ordinal: u32, field: usize) -> Option<f64> {
        self.record(ordinal)?.read_double(field)
    }

    /// Reads a reference field: the ordinal of the referenced record.
    #[inline]
    pub fn read_reference(&self, ordinal: u32, field: usize) -> Option<u32> {
        self.record(ordinal)?.read_reference(field)
    }

    /// Reads a `string` field.
    #[inline]
    pub fn read_string(&self, ordinal: u32, field: usize) -> Option<HollowStr<'_>> {
        self.record(ordinal)?.read_string(field)
    }

    /// Reads a `bytes` field.
    #[inline]
    pub fn read_bytes(&self, ordinal: u32, field: usize) -> Option<&[u8]> {
        self.record(ordinal)?.read_bytes(field)
    }
}

/// A populated record of an object type, located once for reads of its
/// fields (from [`ObjectState::record`]).
///
/// Each read takes the field's position in the schema and returns `None`
/// for a position the type does not have, a field of another type, and a
/// null value.
#[derive(Clone, Copy, Debug)]
pub struct Record<'a> {
    shard: &'a ObjectShard,
    /// The bit offset of the record in the shard's fixed-length data.
    base: u64,
}

impl<'a> Record<'a> {
    /// The layout of field `field` when it is of kind `kind`.
    #[inline]
    fn layout(&self, field: usize, kind: FieldKind) -> Option<&'a FieldLayout> {
        #[cfg(any(spike_get = "unchecked", spike_get = "bytes56u"))]
        #[allow(unsafe_code)]
        // SAFETY: measurement only, with in-range fields.
        let layout = unsafe { self.shard.fields.get_unchecked(field) };
        #[cfg(not(any(spike_get = "unchecked", spike_get = "bytes56u")))]
        let layout = self.shard.fields.get(field)?;
        #[cfg(spike_typecheck = "debug")]
        debug_assert_eq!(layout.kind, kind);
        #[cfg(not(spike_typecheck = "debug"))]
        if layout.kind != kind {
            return None;
        }
        Some(layout)
    }

    /// The raw value of a field in this record.
    #[inline]
    fn raw(&self, layout: &FieldLayout) -> u64 {
        #[cfg(spike_get = "masked")]
        return self
            .shard
            .fixed
            .get_masked(self.base + layout.offset, layout.mask);
        #[cfg(not(spike_get = "masked"))]
        self.shard
            .fixed
            .get(self.base + layout.offset, layout.width)
    }

    /// The raw value of a field, `None` when it is all ones (null).
    #[inline]
    fn non_null(&self, field: usize, kind: FieldKind) -> Option<u64> {
        let layout = self.layout(field, kind)?;
        let v = self.raw(layout);
        (v != layout.mask).then_some(v)
    }

    /// Reads an `int` field.
    #[inline]
    pub fn read_int(&self, field: usize) -> Option<i32> {
        // A width beyond 32 bits keeps the low 32, as in Java.
        self.non_null(field, FieldKind::Int)
            .map(|v| zigzag_decode_int(v as u32))
    }

    /// Reads a `long` field.
    #[inline]
    pub fn read_long(&self, field: usize) -> Option<i64> {
        self.non_null(field, FieldKind::Long)
            .map(zigzag_decode_long)
    }

    /// Reads a `boolean` field.
    #[inline]
    pub fn read_boolean(&self, field: usize) -> Option<bool> {
        self.non_null(field, FieldKind::Boolean).map(|v| v == 1)
    }

    /// Reads a reference field: the ordinal of the referenced record. A
    /// value beyond the range of ordinals (only in data Java does not
    /// write) reads as null, as Java's negative ordinal does.
    #[inline]
    pub fn read_reference(&self, field: usize) -> Option<u32> {
        self.non_null(field, FieldKind::Reference)
            .and_then(|v| u32::try_from(v).ok().filter(|&o| o <= i32::MAX as u32))
    }

    /// Reads a `float` field.
    #[inline]
    pub fn read_float(&self, field: usize) -> Option<f32> {
        let layout = self.layout(field, FieldKind::Float)?;
        let bits = self.raw(layout) as u32;
        (bits != NULL_FLOAT_BITS).then(|| f32::from_bits(bits))
    }

    /// Reads a `double` field.
    #[inline]
    pub fn read_double(&self, field: usize) -> Option<f64> {
        let layout = self.layout(field, FieldKind::Double)?;
        let bits = self.raw(layout);
        (bits != NULL_DOUBLE_BITS).then(|| f64::from_bits(bits))
    }

    /// Reads a `string` field, borrowing its bytes from the state.
    #[inline]
    pub fn read_string(&self, field: usize) -> Option<HollowStr<'a>> {
        self.var_bytes(field, FieldKind::String)
            .map(HollowStr::from_stored)
    }

    /// Reads a `bytes` field, borrowing them from the state.
    #[inline]
    pub fn read_bytes(&self, field: usize) -> Option<&'a [u8]> {
        self.var_bytes(field, FieldKind::Bytes)
    }

    /// The bytes of a variable-length field: they start where the previous
    /// record's end and end where this record's say.
    #[inline]
    fn var_bytes(&self, field: usize, kind: FieldKind) -> Option<&'a [u8]> {
        let layout = self.layout(field, kind)?;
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
        // within the bytes, so this never fails.
        #[cfg(any(spike_get = "unchecked", spike_get = "bytes56u"))]
        #[allow(unsafe_code)]
        // SAFETY: measurement only; the loader checked the offsets.
        return Some(unsafe {
            self.shard
                .var_data
                .get_unchecked(field)
                .get_unchecked(start as usize..end as usize)
        });
        #[cfg(not(any(spike_get = "unchecked", spike_get = "bytes56u")))]
        self.shard.var_data[field].get(start as usize..end as usize)
    }
}
