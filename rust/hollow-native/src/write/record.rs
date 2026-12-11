// SPDX-License-Identifier: Apache-2.0

//! Hollow's serialized record format: the bytes a record is deduplicated on
//! in the ordinal map, exactly those Java's `HollowObjectWriteRecord`,
//! `HollowListWriteRecord`, `HollowSetWriteRecord` and
//! `HollowMapWriteRecord` write.
//!
//! - An object: every field in schema order. An `int` or `long` is a zig-zag
//!   varint, a reference a varint ordinal, a `boolean` one byte (0 or 1), a
//!   `float` or `double` its big-endian IEEE bits, a `string` a varint byte
//!   length followed by one varint per UTF-16 code unit, `bytes` a varint
//!   length and the bytes. Null is the varint null marker `0x80`, except for
//!   `float` and `double`, which use the reserved NaN patterns
//!   [`NULL_FLOAT_BITS`] and [`NULL_DOUBLE_BITS`].
//! - A list: its size, then each element ordinal, as varints.
//! - A set: its size, then the element ordinals in ascending order, each as
//!   the varint difference from the previous one.
//! - A map: its size, then the entries ordered by key and value ordinal, each
//!   as the varint key difference and the varint value ordinal.
//!
//! Java's set and map records also carry each element's hash bucket. Here
//! the buckets are derived when a blob is written (from the element
//! ordinal, or from the hash key's fields), so they are no part of the
//! record and play no part in deduplication, as in Go.
//!
//! Varints are Hollow's: big-endian groups of 7 bits, every byte but the
//! last with its high bit set.

use crate::encoding::varint::NULL;
use crate::schema::{FieldType, ObjectSchema};

/// The bit pattern Hollow stores for a null `float`
/// (`HollowObjectWriteRecord.NULL_FLOAT_BITS`): the canonical NaN plus one.
pub(super) const NULL_FLOAT_BITS: u32 = 0x7fc0_0001;
/// The bit pattern Hollow stores for a null `double`.
pub(super) const NULL_DOUBLE_BITS: u64 = 0x7ff8_0000_0000_0001;
/// Java's canonical NaN (`Float.floatToIntBits(Float.NaN)`).
pub(super) const CANONICAL_NAN_FLOAT_BITS: u32 = 0x7fc0_0000;
/// Java's canonical NaN (`Double.doubleToLongBits(Double.NaN)`).
pub(super) const CANONICAL_NAN_DOUBLE_BITS: u64 = 0x7ff8_0000_0000_0000;

/// Java's `Float.floatToIntBits`: NaN is canonicalised.
pub(super) fn float_bits(v: f32) -> u32 {
    if v.is_nan() {
        CANONICAL_NAN_FLOAT_BITS
    } else {
        v.to_bits()
    }
}

/// Java's `Double.doubleToLongBits`: NaN is canonicalised.
pub(super) fn double_bits(v: f64) -> u64 {
    if v.is_nan() {
        CANONICAL_NAN_DOUBLE_BITS
    } else {
        v.to_bits()
    }
}

/// How a field is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Int,
    Long,
    Boolean,
    Float,
    Double,
    String,
    Bytes,
    Reference,
}

impl Kind {
    pub(super) fn of(t: &FieldType) -> Kind {
        match t {
            FieldType::Int => Kind::Int,
            FieldType::Long => Kind::Long,
            FieldType::Boolean => Kind::Boolean,
            FieldType::Float => Kind::Float,
            FieldType::Double => Kind::Double,
            FieldType::String => Kind::String,
            FieldType::Bytes => Kind::Bytes,
            FieldType::Reference(_) => Kind::Reference,
        }
    }

    /// The name of the kind in the schema language, for errors.
    pub(super) fn name(self) -> &'static str {
        match self {
            Kind::Int => "int",
            Kind::Long => "long",
            Kind::Boolean => "boolean",
            Kind::Float => "float",
            Kind::Double => "double",
            Kind::String => "string",
            Kind::Bytes => "bytes",
            Kind::Reference => "reference",
        }
    }

    /// Whether the field's value is variable-length data.
    pub(super) fn is_var(self) -> bool {
        matches!(self, Kind::String | Kind::Bytes)
    }
}

/// The kinds of an object type's fields, in schema order.
pub(super) fn kinds(schema: &ObjectSchema) -> Box<[Kind]> {
    schema
        .fields()
        .iter()
        .map(|f| Kind::of(f.field_type()))
        .collect()
}

/// The number of bytes of the varint of `v`.
#[inline]
pub(super) fn var_len(v: u64) -> usize {
    (64 - (v | 1).leading_zeros() as usize).div_ceil(7)
}

/// Appends Hollow's varint of `v`.
#[inline]
pub(super) fn push_var(out: &mut Vec<u8>, v: u64) {
    if v < 0x80 {
        out.push(v as u8);
        return;
    }
    let n = var_len(v);
    for group in (1..n).rev() {
        out.push(0x80 | (v >> (7 * group)) as u8);
    }
    out.push((v & 0x7f) as u8);
}

/// Reads the varint at `pos` of a record this crate serialized and moves
/// past it.
#[inline]
pub(super) fn read_var(rec: &[u8], pos: &mut usize) -> u64 {
    let mut v = 0u64;
    loop {
        let b = rec[*pos];
        *pos += 1;
        v = (v << 7) | u64::from(b & 0x7f);
        if b & 0x80 == 0 {
            return v;
        }
    }
}

#[inline]
pub(super) fn zigzag_int(v: i32) -> u32 {
    ((v << 1) ^ (v >> 31)) as u32
}

#[inline]
pub(super) fn zigzag_long(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

#[inline]
pub(super) fn unzigzag_int(u: u32) -> i32 {
    (u >> 1) as i32 ^ -((u & 1) as i32)
}

#[inline]
pub(super) fn unzigzag_long(u: u64) -> i64 {
    (u >> 1) as i64 ^ -((u & 1) as i64)
}

/// Appends a string as Hollow stores it: one varint per UTF-16 code unit
/// (Java's `HollowObjectWriteRecord.setString`).
pub(super) fn push_string(out: &mut Vec<u8>, s: &str) {
    if s.is_ascii() {
        out.extend_from_slice(s.as_bytes());
        return;
    }
    for unit in s.encode_utf16() {
        push_var(out, u64::from(unit));
    }
}

/// Appends the null form of a field of kind `kind`.
#[inline]
pub(super) fn push_null(out: &mut Vec<u8>, kind: Kind) {
    match kind {
        Kind::Float => out.extend_from_slice(&NULL_FLOAT_BITS.to_be_bytes()),
        Kind::Double => out.extend_from_slice(&NULL_DOUBLE_BITS.to_be_bytes()),
        _ => out.push(NULL),
    }
}

/// The position after the field of kind `kind` at `pos`.
#[inline]
pub(super) fn skip_field(rec: &[u8], mut pos: usize, kind: Kind) -> usize {
    match kind {
        Kind::Boolean => pos + 1,
        Kind::Float => pos + 4,
        Kind::Double => pos + 8,
        _ if rec[pos] == NULL => pos + 1,
        Kind::String | Kind::Bytes => {
            let n = read_var(rec, &mut pos) as usize;
            pos + n
        }
        _ => {
            read_var(rec, &mut pos);
            pos
        }
    }
}

/// Appends a list record of `elements`.
pub(super) fn push_list(out: &mut Vec<u8>, elements: &[u32]) {
    push_var(out, elements.len() as u64);
    for &e in elements {
        push_var(out, u64::from(e));
    }
}

/// Sorts `elements` and appends them as a set record.
pub(super) fn push_set(out: &mut Vec<u8>, elements: &mut [u32]) {
    elements.sort_unstable();
    push_var(out, elements.len() as u64);
    let mut previous = 0;
    for &e in elements.iter() {
        push_var(out, u64::from(e - previous));
        previous = e;
    }
}

/// Sorts `entries` by key and value and appends them as a map record.
pub(super) fn push_map(out: &mut Vec<u8>, entries: &mut [(u32, u32)]) {
    entries.sort_unstable();
    push_var(out, entries.len() as u64);
    let mut previous = 0;
    for &(k, v) in entries.iter() {
        push_var(out, u64::from(k - previous));
        push_var(out, u64::from(v));
        previous = k;
    }
}

/// The size of a list, set or map record.
#[inline]
pub(super) fn collection_size(rec: &[u8]) -> u64 {
    read_var(rec, &mut 0)
}

/// The elements of a list record, in order.
pub(super) fn list_elements(rec: &[u8]) -> impl Iterator<Item = u32> + '_ {
    let mut pos = 0;
    let n = read_var(rec, &mut pos);
    (0..n).map(move |_| read_var(rec, &mut pos) as u32)
}

/// The elements of a set record, ascending.
pub(super) fn set_elements(rec: &[u8]) -> impl Iterator<Item = u32> + '_ {
    let mut pos = 0;
    let n = read_var(rec, &mut pos);
    let mut element = 0u32;
    (0..n).map(move |_| {
        element += read_var(rec, &mut pos) as u32;
        element
    })
}

/// The entries of a map record, by key and value.
pub(super) fn map_entries(rec: &[u8]) -> impl Iterator<Item = (u32, u32)> + '_ {
    let mut pos = 0;
    let n = read_var(rec, &mut pos);
    let mut key = 0u32;
    (0..n).map(move |_| {
        key += read_var(rec, &mut pos) as u32;
        (key, read_var(rec, &mut pos) as u32)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::varint;

    #[test]
    fn varints_are_hollows() {
        for v in [
            0u64,
            1,
            127,
            128,
            300,
            16_383,
            16_384,
            u64::from(u32::MAX),
            u64::MAX,
        ] {
            let mut ours = Vec::new();
            push_var(&mut ours, v);
            let mut theirs = Vec::new();
            varint::push_vlong(&mut theirs, v as i64);
            assert_eq!(ours, theirs, "{v}");
            assert_eq!(var_len(v), ours.len());
            assert_eq!(read_var(&ours, &mut 0), v);
        }
    }

    #[test]
    fn zigzag_round_trips_at_the_limits() {
        for v in [0, 1, -1, i32::MAX, i32::MIN + 1, i32::MIN] {
            assert_eq!(unzigzag_int(zigzag_int(v)), v);
        }
        for v in [0, 1, -1, i64::MAX, i64::MIN] {
            assert_eq!(unzigzag_long(zigzag_long(v)), v);
        }
        assert_eq!(zigzag_int(-1), 1);
        assert_eq!(zigzag_int(1), 2);
    }

    #[test]
    fn strings_are_utf16_units() {
        let mut out = Vec::new();
        push_string(&mut out, "aé😀");
        // 'a', U+00E9 as a two-byte varint, then the surrogate pair.
        let mut want = vec![b'a', 0x81, 0x69];
        varint::push_vint(&mut want, 0xd83d);
        varint::push_vint(&mut want, 0xde00);
        assert_eq!(out, want);
    }

    #[test]
    fn collections_round_trip() {
        let mut out = Vec::new();
        let mut set = [9, 3, 3, 700];
        push_set(&mut out, &mut set);
        assert_eq!(set_elements(&out).collect::<Vec<_>>(), [3, 3, 9, 700]);
        out.clear();
        let mut map = [(5, 1), (2, 9), (5, 0)];
        push_map(&mut out, &mut map);
        assert_eq!(
            map_entries(&out).collect::<Vec<_>>(),
            [(2, 9), (5, 0), (5, 1)]
        );
        out.clear();
        push_list(&mut out, &[4, 0, 4]);
        assert_eq!(list_elements(&out).collect::<Vec<_>>(), [4, 0, 4]);
        assert_eq!(collection_size(&out), 3);
    }

    #[test]
    fn nan_is_canonical_and_null_is_not_a_value() {
        assert_eq!(
            float_bits(f32::from_bits(0x7fc0_1234)),
            CANONICAL_NAN_FLOAT_BITS
        );
        assert_eq!(double_bits(-f64::NAN), CANONICAL_NAN_DOUBLE_BITS);
        assert_ne!(float_bits(f32::from_bits(NULL_FLOAT_BITS)), NULL_FLOAT_BITS);
        assert_ne!(
            double_bits(f64::from_bits(NULL_DOUBLE_BITS)),
            NULL_DOUBLE_BITS
        );
    }
}
