// SPDX-License-Identifier: Apache-2.0

//! Key field values as the indexes compare and hash them, and the hashes,
//! which live in memory only (unlike the hash keys of sets and maps, they
//! need not match Java's).
//!
//! Hollow's readers fold nulls into values for most types, and Java's
//! indexes inherit that: a null `int` reads as `Integer.MIN_VALUE`, a null
//! `long` as `Long.MIN_VALUE`, a null reference as ordinal -1, and a null
//! `float` or `double` as NaN. Values are kept in that form, with NaN in its
//! canonical bit pattern (`Float.floatToIntBits`), so that equal bits are
//! equal values as Java's `Float.equals` and `HollowReadFieldUtils` compare
//! them. A null `boolean` is the value 2; a null `string` or `bytes` is
//! [`Value::Null`].

use crate::read::path::KeyPath;
use crate::read::{Converted, FieldKind, HollowStr, KeyValue, Ordinal};

/// The canonical NaN of a `float`, as `Float.floatToIntBits` gives it.
const CANONICAL_NAN_32: u64 = 0x7fc0_0000;
/// The canonical NaN of a `double`.
const CANONICAL_NAN_64: u64 = 0x7ff8_0000_0000_0000;
/// A null `boolean`.
const NULL_BOOL: u64 = 2;
/// The hash of a null `string` or `bytes`.
const NULL_VAR_HASH: u64 = 0x5bd1_e995_5bd1_e995;

/// The hash a key starts from; [`fold`] adds each field.
pub(super) const KEY_SEED: u64 = 0x243f_6a88_85a3_08d3;

/// Scrambles `x` so that every bit of the result depends on every bit of
/// `x` (the wyhash mixing step: a 128-bit product folded in two).
#[inline]
pub(super) fn mix(x: u64) -> u64 {
    let product = u128::from(x ^ 0x9e37_79b9_7f4a_7c15) * 0xd6e8_feb8_6659_fd93;
    (product >> 64) as u64 ^ product as u64
}

/// Adds a field's hash to a key's.
#[inline]
pub(super) fn fold(key_hash: u64, field_hash: u64) -> u64 {
    mix(key_hash ^ field_hash)
}

/// The bucket of a table of `size` buckets that hash `h` falls in: the
/// high half of `h * size` (Lemire's multiply-shift reduction), so that
/// tables need not have a power of two of buckets.
#[inline]
pub(super) fn bucket_of(h: u64, size: u64) -> u64 {
    ((u128::from(h) * u128::from(size)) >> 64) as u64
}

/// Hashes bytes eight at a time; the same as feeding them one by one to a
/// [`ByteHasher`].
#[inline]
fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut h = 0x9ae1_6a3b_2f90_404f;
    let mut chunks = bytes.chunks_exact(8);
    for chunk in &mut chunks {
        let mut word = [0; 8];
        word.copy_from_slice(chunk);
        h = mix(h ^ u64::from_le_bytes(word));
    }
    let rest = chunks.remainder();
    if !rest.is_empty() {
        let mut word = [0; 8];
        word[..rest.len()].copy_from_slice(rest);
        h = mix(h ^ u64::from_le_bytes(word));
    }
    mix(h ^ bytes.len() as u64)
}

/// Hashes bytes given one at a time as [`hash_bytes`] hashes a slice: for
/// text that is hashed in its stored encoding without being encoded into
/// a buffer.
struct ByteHasher {
    h: u64,
    word: u64,
    len: usize,
}

impl ByteHasher {
    fn new() -> ByteHasher {
        ByteHasher {
            h: 0x9ae1_6a3b_2f90_404f,
            word: 0,
            len: 0,
        }
    }

    #[inline]
    fn push(&mut self, b: u8) {
        self.word |= u64::from(b) << (8 * (self.len % 8));
        self.len += 1;
        if self.len % 8 == 0 {
            self.h = mix(self.h ^ self.word);
            self.word = 0;
        }
    }

    fn finish(mut self) -> u64 {
        if self.len % 8 != 0 {
            self.h = mix(self.h ^ self.word);
        }
        mix(self.h ^ self.len as u64)
    }
}

/// The hash of `text` as Hollow stores it: one varint per UTF-16 code unit
/// (the hash of the stored bytes), computed without storing it.
fn hash_text(text: &str) -> u64 {
    let mut hasher = ByteHasher::new();
    for unit in text.encode_utf16() {
        let unit = u32::from(unit);
        if unit >= 1 << 14 {
            hasher.push((unit >> 14) as u8 | 0x80);
        }
        if unit >= 1 << 7 {
            hasher.push((unit >> 7) as u8 | 0x80);
        }
        hasher.push(unit as u8 & 0x7f);
    }
    hasher.finish()
}

/// A key field's value read from a record, normalised.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Value<'a> {
    /// A fixed-length value: integers and references as `i64` bits, a
    /// boolean as 0, 1 or 2 (null), a `float` or `double` as its bits.
    Bits(u64),
    /// A `string` or `bytes` value, as stored (a string as its varint
    /// UTF-16 units).
    Var(&'a [u8]),
    /// A null `string` or `bytes`.
    Null,
}

impl Value<'_> {
    /// The value's hash.
    #[inline]
    pub(super) fn hash(&self) -> u64 {
        match *self {
            Value::Bits(bits) => bits,
            Value::Var(bytes) => hash_bytes(bytes),
            Value::Null => NULL_VAR_HASH,
        }
    }

    /// Whether a hash index can match the value of a field of `kind`:
    /// Java's hash index compares with `equals`, which no null `boolean`,
    /// `string` or `bytes` satisfies.
    #[inline]
    pub(super) fn is_matchable(&self, kind: FieldKind) -> bool {
        !matches!(
            (kind, self),
            (_, Value::Null) | (FieldKind::Boolean, Value::Bits(NULL_BOOL))
        )
    }
}

/// How a lookup matches values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    /// As `HollowPrimaryKeyIndex`: values compare with `==`, so NaN
    /// matches nothing; a null `boolean` or `string` is looked up with
    /// [`KeyValue::Null`].
    Unique,
    /// As `HollowHashIndex`: values compare with `equals`, so NaN matches
    /// NaN and null `float` and `double` fields; `Null` matches nothing.
    Hash,
}

/// A lookup value converted for a field, normalised as [`Value`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Query<'a> {
    /// A fixed-length value, as [`Value::Bits`].
    Bits(u64),
    /// ASCII text, which is stored as its own bytes, or bytes.
    Bytes(&'a [u8]),
    /// Text that is not ASCII, compared with stored text unit by unit.
    Text(&'a str),
    /// A null `string`.
    Null,
}

impl<'a> Query<'a> {
    /// `value` converted for a field of `kind` (see [`KeyValue`]), or
    /// `None` when no record can match it in `mode`.
    #[inline]
    pub(super) fn new(kind: FieldKind, value: KeyValue<'a>, mode: Mode) -> Option<Query<'a>> {
        let bits = |v: i64| Some(Query::Bits(v as u64));
        match value.convert(kind)? {
            Converted::Int(v) | Converted::Ref(v) => bits(i64::from(v)),
            Converted::Long(v) => bits(v),
            Converted::Bool(v) => Some(Query::Bits(u64::from(v))),
            Converted::Float(v) if v.is_nan() => {
                (mode == Mode::Hash).then_some(Query::Bits(CANONICAL_NAN_32))
            }
            Converted::Float(v) => Some(Query::Bits(u64::from(v.to_bits()))),
            Converted::Double(v) if v.is_nan() => {
                (mode == Mode::Hash).then_some(Query::Bits(CANONICAL_NAN_64))
            }
            Converted::Double(v) => Some(Query::Bits(v.to_bits())),
            Converted::Str(s) if s.is_ascii() => Some(Query::Bytes(s.as_bytes())),
            Converted::Str(s) => Some(Query::Text(s)),
            Converted::Bytes(b) => Some(Query::Bytes(b)),
            Converted::Null => match (mode, kind) {
                (Mode::Unique, FieldKind::Boolean) => Some(Query::Bits(NULL_BOOL)),
                (Mode::Unique, FieldKind::String) => Some(Query::Null),
                _ => None,
            },
        }
    }

    /// The hash of the value, equal to the hash of an equal [`Value`].
    #[inline]
    pub(super) fn hash(&self) -> u64 {
        match *self {
            Query::Bits(bits) => bits,
            Query::Bytes(bytes) => hash_bytes(bytes),
            Query::Text(text) => hash_text(text),
            Query::Null => NULL_VAR_HASH,
        }
    }

    /// Whether `value`, read from a record, equals the lookup value.
    #[inline]
    pub(super) fn matches(&self, value: &Value<'_>) -> bool {
        match (*self, *value) {
            (Query::Bits(a), Value::Bits(b)) => a == b,
            (Query::Bytes(a), Value::Var(b)) => a == b,
            (Query::Text(text), Value::Var(stored)) => HollowStr::from_stored(stored) == *text,
            (Query::Null, Value::Null) => true,
            _ => false,
        }
    }
}

/// Reads one key field of a record: follows its path's references and
/// reads the final field, normalised. A reader without a path reads the
/// ordinal it is given (a hash index path that ends at a collection's
/// element).
#[derive(Clone, Debug)]
pub(super) struct FieldReader {
    path: Option<KeyPath>,
    kind: FieldKind,
}

impl FieldReader {
    /// A reader of the field `path` ends at.
    pub(super) fn new(path: KeyPath) -> FieldReader {
        FieldReader {
            kind: FieldKind::of(path.field_type()),
            path: Some(path),
        }
    }

    /// A reader of the ordinal itself, as a reference.
    pub(super) fn ordinal() -> FieldReader {
        FieldReader {
            path: None,
            kind: FieldKind::Reference,
        }
    }

    /// The kind of value read.
    #[inline]
    pub(super) fn kind(&self) -> FieldKind {
        self.kind
    }

    /// The path read, if any.
    pub(super) fn path(&self) -> Option<&KeyPath> {
        self.path.as_ref()
    }

    /// Whether `other` reads the same field, of the same or another state.
    pub(super) fn same_shape(&self, other: &FieldReader) -> bool {
        self.kind == other.kind
            && match (&self.path, &other.path) {
                (None, None) => true,
                (Some(a), Some(b)) => a.same_shape(b),
                _ => false,
            }
    }

    /// The value for the record at `ordinal`, or `None` when a reference
    /// on the way is null (or a record is missing).
    #[inline]
    pub(super) fn read(&self, ordinal: Ordinal) -> Option<Value<'_>> {
        let Some(path) = &self.path else {
            return Some(Value::Bits(u64::from(ordinal)));
        };
        let (record, field) = path.reach(ordinal)?;
        Some(match self.kind {
            FieldKind::Int => {
                Value::Bits(i64::from(record.read_int(field).unwrap_or(i32::MIN)) as u64)
            }
            FieldKind::Long => Value::Bits(record.read_long(field).unwrap_or(i64::MIN) as u64),
            FieldKind::Reference => {
                Value::Bits(record.read_ref(field).map_or(-1, i64::from) as u64)
            }
            FieldKind::Boolean => Value::Bits(record.read_bool(field).map_or(NULL_BOOL, u64::from)),
            FieldKind::Float => Value::Bits(match record.read_float(field) {
                Some(v) if !v.is_nan() => u64::from(v.to_bits()),
                _ => CANONICAL_NAN_32,
            }),
            FieldKind::Double => Value::Bits(match record.read_double(field) {
                Some(v) if !v.is_nan() => v.to_bits(),
                _ => CANONICAL_NAN_64,
            }),
            FieldKind::String => record
                .read_str(field)
                .map_or(Value::Null, |s| Value::Var(s.stored_bytes())),
            FieldKind::Bytes => record.read_bytes(field).map_or(Value::Null, Value::Var),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::varint;

    /// Text hashes as its stored encoding does, so that a lookup by a
    /// `&str` finds stored text without encoding it into a buffer.
    #[test]
    fn text_hashes_as_its_stored_encoding() {
        for text in [
            "",
            "a",
            "exactly8",
            "héllo",
            "日本語のテキスト",
            "emoji 😀",
            "\u{3fff}\u{4000}\u{ffff}",
        ] {
            let mut stored = Vec::new();
            for unit in text.encode_utf16() {
                varint::push_vint(&mut stored, i32::from(unit));
            }
            assert_eq!(hash_text(text), hash_bytes(&stored), "{text}");
            let query =
                Query::new(FieldKind::String, KeyValue::String(text), Mode::Unique).unwrap();
            assert_eq!(query.hash(), Value::Var(&stored).hash(), "{text}");
            assert!(query.matches(&Value::Var(&stored)), "{text}");
        }
    }

    /// Lengths that are and are not multiples of eight hash differently,
    /// trailing zeros included.
    #[test]
    fn byte_hashes_count_the_length() {
        let hashes: Vec<u64> = (0..20).map(|n| hash_bytes(&vec![0; n])).collect();
        for (i, a) in hashes.iter().enumerate() {
            for b in &hashes[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    /// Lookups convert as `KeyValue` documents, with Java's nulls and NaN.
    #[test]
    fn queries_follow_java() {
        use FieldKind as K;
        use KeyValue as V;
        let q = |k, v, m| Query::new(k, v, m);
        assert_eq!(q(K::Int, V::Long(7), Mode::Unique), Some(Query::Bits(7)));
        assert_eq!(q(K::Int, V::Long(1 << 40), Mode::Unique), None);
        assert_eq!(
            q(K::Long, V::Int(-1), Mode::Unique),
            Some(Query::Bits(u64::MAX))
        );
        assert_eq!(
            q(K::Reference, V::Int(-1), Mode::Hash),
            Some(Query::Bits(u64::MAX))
        );
        assert_eq!(q(K::Float, V::Float(f32::NAN), Mode::Unique), None);
        assert_eq!(
            q(K::Float, V::Double(f64::NAN), Mode::Hash),
            Some(Query::Bits(CANONICAL_NAN_32))
        );
        assert_eq!(
            q(K::Double, V::Float(1.5), Mode::Hash),
            Some(Query::Bits(1.5f64.to_bits()))
        );
        assert_eq!(
            q(K::Boolean, V::Null, Mode::Unique),
            Some(Query::Bits(NULL_BOOL))
        );
        assert_eq!(q(K::String, V::Null, Mode::Unique), Some(Query::Null));
        assert_eq!(q(K::String, V::Null, Mode::Hash), None);
        assert_eq!(q(K::Int, V::Null, Mode::Unique), None);
        assert_eq!(q(K::Bytes, V::String("x"), Mode::Unique), None);
    }
}
