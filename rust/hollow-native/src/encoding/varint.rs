// SPDX-License-Identifier: Apache-2.0

//! Hollow's variable-length integers (Java's
//! `com.netflix.hollow.core.memory.encoding.VarInt`) and zig-zag encoding
//! (Java's `ZigZag`).
//!
//! A varint is written in groups of 7 bits, **most significant group
//! first**; every byte but the last has the continuation bit `0x80` set.
//! This is not LEB128, which writes the least significant group first.
//! `300` is `0x82 0x2c`.
//!
//! Values are written as unsigned bit patterns: a negative `int` always takes
//! 5 bytes and a negative `long` 10 (the first being `0x81`). The single byte
//! `0x80`, a continuation byte with an empty group, can never start a
//! minimal encoding and is reserved as the null marker of nullable
//! contexts.
//!
//! Decoding follows Java: it accepts non-minimal encodings, and bits shifted
//! out of the top of the value are lost; unlike Java, it refuses input longer
//! than a value can need (5 bytes for an `int`, 10 for a `long`), so that a
//! corrupt run of continuation bytes is reported where it starts.

use std::fmt;

/// The byte that stands for null where a varint is nullable (Java's
/// `VarInt.writeVNull`).
pub(crate) const NULL: u8 = 0x80;

/// The most bytes a varint `int` takes.
pub(crate) const MAX_VINT_LEN: usize = 5;
/// The most bytes a varint `long` takes.
pub(crate) const MAX_VLONG_LEN: usize = 10;

/// Why bytes are not a varint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VarIntError {
    /// The varint is the null marker [`NULL`].
    Null,
    /// The varint has more bytes than any value of its type needs.
    Overlong,
}

impl fmt::Display for VarIntError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            VarIntError::Null => "null varint where a value is required",
            VarIntError::Overlong => "varint longer than its type allows",
        })
    }
}

/// The number of bytes the varint encoding of `value` takes (Java's
/// `VarInt.sizeOfVInt`).
pub(crate) fn vint_len(value: i32) -> usize {
    if value < 0 {
        MAX_VINT_LEN
    } else {
        groups(u64::from(value.unsigned_abs()))
    }
}

/// The number of bytes the varint encoding of `value` takes (Java's
/// `VarInt.sizeOfVLong`).
pub(crate) fn vlong_len(value: i64) -> usize {
    if value < 0 {
        MAX_VLONG_LEN
    } else {
        groups(value.unsigned_abs())
    }
}

/// The number of 7-bit groups a non-negative value needs (at least one).
fn groups(value: u64) -> usize {
    let bits = 64 - value.leading_zeros() as usize;
    bits.div_ceil(7).max(1)
}

/// Appends the varint encoding of `value` (Java's `VarInt.writeVInt`).
pub(crate) fn push_vint(out: &mut Vec<u8>, value: i32) {
    push_groups(out, u64::from(value as u32), vint_len(value));
}

/// Appends the varint encoding of `value` (Java's `VarInt.writeVLong`).
pub(crate) fn push_vlong(out: &mut Vec<u8>, value: i64) {
    push_groups(out, value as u64, vlong_len(value));
}

/// Writes the low `7 * len` bits of `bits` (more for the top group of a
/// negative value, which holds what is left) as `len` groups.
fn push_groups(out: &mut Vec<u8>, bits: u64, len: usize) {
    for group in (1..len).rev() {
        // The shift is below 64: len is at most 10, so 7 * 9 = 63.
        out.push(0x80 | ((bits >> (7 * group)) & 0x7f) as u8);
    }
    out.push((bits & 0x7f) as u8);
}

/// Decodes a varint `int` from the bytes `next` yields (Java's
/// `VarInt.readVInt`). `next` reports the end of the input as an error of its
/// own type, which [`VarIntError`]s are converted into.
pub(crate) fn read_vint_with<E: From<VarIntError>>(
    next: impl FnMut() -> Result<u8, E>,
) -> Result<i32, E> {
    read_groups(next, MAX_VINT_LEN).map(|v| v as u32 as i32)
}

/// Decodes a varint `long` from the bytes `next` yields (Java's
/// `VarInt.readVLong`).
pub(crate) fn read_vlong_with<E: From<VarIntError>>(
    next: impl FnMut() -> Result<u8, E>,
) -> Result<i64, E> {
    read_groups(next, MAX_VLONG_LEN).map(|v| v as i64)
}

fn read_groups<E: From<VarIntError>>(
    mut next: impl FnMut() -> Result<u8, E>,
    max_len: usize,
) -> Result<u64, E> {
    let mut b = next()?;
    if b == NULL {
        return Err(VarIntError::Null.into());
    }
    let mut value = u64::from(b & 0x7f);
    let mut len = 1;
    while b & 0x80 != 0 {
        if len == max_len {
            return Err(VarIntError::Overlong.into());
        }
        b = next()?;
        len += 1;
        // Bits shifted out of the top are lost, as in Java: for an int the
        // caller keeps the low 32 bits, and for a long at most 70 bits pass
        // through 64.
        value = (value << 7) | u64::from(b & 0x7f);
    }
    Ok(value)
}

/// Zig-zag encodes an `int` (Java's `ZigZag.encodeInt`): 0, -1, 1, -2 ...
/// become 0, 1, 2, 3 ..., so that small negative values stay narrow.
pub(crate) fn zigzag_encode_int(value: i32) -> u32 {
    ((value << 1) ^ (value >> 31)) as u32
}

/// Inverts [`zigzag_encode_int`] (Java's `ZigZag.decodeInt`).
pub(crate) fn zigzag_decode_int(value: u32) -> i32 {
    ((value >> 1) as i32) ^ -((value & 1) as i32)
}

/// Zig-zag encodes a `long` (Java's `ZigZag.encodeLong`).
pub(crate) fn zigzag_encode_long(value: i64) -> u64 {
    ((value << 1) ^ (value >> 63)) as u64
}

/// Inverts [`zigzag_encode_long`] (Java's `ZigZag.decodeLong`).
pub(crate) fn zigzag_decode_long(value: u64) -> i64 {
    ((value >> 1) as i64) ^ -((value & 1) as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::Rng;

    /// Why a slice does not start with a varint.
    #[derive(Debug, PartialEq, Eq)]
    enum SliceError {
        VarInt(VarIntError),
        /// The slice ends inside the varint.
        Truncated,
    }

    impl From<VarIntError> for SliceError {
        fn from(err: VarIntError) -> SliceError {
            SliceError::VarInt(err)
        }
    }

    const NULL_VARINT: SliceError = SliceError::VarInt(VarIntError::Null);
    const OVERLONG: SliceError = SliceError::VarInt(VarIntError::Overlong);

    fn next_byte(bytes: &[u8], pos: &mut usize) -> Result<u8, SliceError> {
        let b = *bytes.get(*pos).ok_or(SliceError::Truncated)?;
        *pos += 1;
        Ok(b)
    }

    /// The varint `int` at the start of `bytes`, and its length.
    fn decode_vint(bytes: &[u8]) -> Result<(i32, usize), SliceError> {
        let mut pos = 0;
        let value = read_vint_with(|| next_byte(bytes, &mut pos))?;
        Ok((value, pos))
    }

    /// The varint `long` at the start of `bytes`, and its length.
    fn decode_vlong(bytes: &[u8]) -> Result<(i64, usize), SliceError> {
        let mut pos = 0;
        let value = read_vlong_with(|| next_byte(bytes, &mut pos))?;
        Ok((value, pos))
    }

    fn vint_bytes(value: i32) -> Vec<u8> {
        let mut out = Vec::new();
        push_vint(&mut out, value);
        out
    }

    fn vlong_bytes(value: i64) -> Vec<u8> {
        let mut out = Vec::new();
        push_vlong(&mut out, value);
        out
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The encodings Java's VarInt writes at every length boundary.
    #[test]
    fn vint_matches_java_at_boundaries() {
        let cases: &[(i32, &str)] = &[
            (0, "00"),
            (0x7f, "7f"),
            (0x80, "8100"),
            (300, "822c"),
            (0x3fff, "ff7f"),
            (0x4000, "818000"),
            (0x1f_ffff, "ffff7f"),
            (0x20_0000, "81808000"),
            (0x0fff_ffff, "ffffff7f"),
            (0x1000_0000, "8180808000"),
            (i32::MAX, "87ffffff7f"),
            (-1, "8fffffff7f"),
            (i32::MIN, "8880808000"),
        ];
        for &(value, want) in cases {
            let bytes = vint_bytes(value);
            assert_eq!(hex(&bytes), want, "encoding of {value}");
            assert_eq!(vint_len(value), bytes.len(), "length of {value}");
            assert_eq!(decode_vint(&bytes), Ok((value, bytes.len())));
        }
    }

    #[test]
    fn vlong_matches_java_at_boundaries() {
        let cases: &[(i64, &str)] = &[
            (0, "00"),
            (0x7f, "7f"),
            (0x80, "8100"),
            (0x00ff_ffff_ffff_ffff, "ffffffffffffff7f"),
            (0x0100_0000_0000_0000, "818080808080808000"),
            (i64::MAX, "ffffffffffffffff7f"),
            (-1, "81ffffffffffffffff7f"),
            (i64::MIN, "81808080808080808000"),
        ];
        for &(value, want) in cases {
            let bytes = vlong_bytes(value);
            assert_eq!(hex(&bytes), want, "encoding of {value}");
            assert_eq!(vlong_len(value), bytes.len(), "length of {value}");
            assert_eq!(decode_vlong(&bytes), Ok((value, bytes.len())));
        }
    }

    #[test]
    fn varints_round_trip() {
        let mut rng = Rng::new(7);
        for _ in 0..10_000 {
            // Bias towards every length by shifting a random value down.
            let raw = rng.next_u64() >> rng.below(64);
            let long = raw as i64;
            let int = raw as i32;
            assert_eq!(
                decode_vlong(&vlong_bytes(long)),
                Ok((long, vlong_len(long)))
            );
            assert_eq!(decode_vint(&vint_bytes(int)), Ok((int, vint_len(int))));
        }
    }

    /// The null marker is reported as such, and only as a first byte: inside
    /// a varint, 0x80 is an empty continuation group.
    #[test]
    fn null_marker_is_distinct() {
        assert_eq!(decode_vint(&[NULL]), Err(NULL_VARINT));
        assert_eq!(decode_vlong(&[NULL, 0x01]), Err(NULL_VARINT));
        assert_eq!(decode_vint(&[0x81, 0x80, 0x00]), Ok((0x4000, 3)));
    }

    #[test]
    fn overlong_and_truncated_input_is_refused() {
        assert_eq!(decode_vint(&[0x81; 6]), Err(OVERLONG));
        assert_eq!(
            decode_vint(&[0x81, 0x81, 0x81, 0x81, 0x81, 0x00]),
            Err(OVERLONG)
        );
        assert_eq!(decode_vlong(&[0x81; 11]), Err(OVERLONG));
        // Ten bytes is still a long, eleven is not.
        assert!(
            decode_vlong(&[0x81, 0x81, 0x81, 0x81, 0x81, 0x81, 0x81, 0x81, 0x81, 0x00]).is_ok()
        );
        assert_eq!(decode_vint(&[]), Err(SliceError::Truncated));
        assert_eq!(decode_vint(&[0x81, 0x81]), Err(SliceError::Truncated));
        assert_eq!(decode_vlong(&[0xff]), Err(SliceError::Truncated));
    }

    /// Like Java, decoding keeps the low bits of a non-minimal or too wide
    /// encoding rather than refusing it.
    #[test]
    fn wide_encodings_wrap_as_in_java() {
        // Five groups carry 35 bits; Java's int keeps the low 32.
        assert_eq!(decode_vint(&[0xff, 0xff, 0xff, 0xff, 0x7f]), Ok((-1, 5)));
        // A leading empty group is not minimal but valid.
        assert_eq!(decode_vint(&[0x81, 0x00]), Ok((0x80, 2)));
    }

    #[test]
    fn zigzag_matches_java() {
        for (value, encoded) in [
            (0, 0u32),
            (-1, 1),
            (1, 2),
            (-2, 3),
            (i32::MAX, u32::MAX - 1),
            (i32::MIN, u32::MAX),
        ] {
            assert_eq!(zigzag_encode_int(value), encoded);
            assert_eq!(zigzag_decode_int(encoded), value);
        }
        for (value, encoded) in [
            (0, 0u64),
            (-1, 1),
            (1, 2),
            (i64::MAX, u64::MAX - 1),
            (i64::MIN, u64::MAX),
        ] {
            assert_eq!(zigzag_encode_long(value), encoded);
            assert_eq!(zigzag_decode_long(encoded), value);
        }
        let mut rng = Rng::new(11);
        for _ in 0..1000 {
            let v = rng.next_u64();
            assert_eq!(zigzag_encode_long(zigzag_decode_long(v)), v);
            assert_eq!(zigzag_encode_int(zigzag_decode_int(v as u32)), v as u32);
        }
    }
}
