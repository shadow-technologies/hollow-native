// SPDX-License-Identifier: Apache-2.0

//! Java's modified UTF-8, the string encoding of `DataOutput.writeUTF` and
//! `DataInput.readUTF`, in which Hollow writes schema names, field names and
//! header tags.
//!
//! It differs from UTF-8 in two ways: the character U+0000 is written as the
//! two bytes `C0 80`, and a character outside the Basic Multilingual Plane is
//! written as its two UTF-16 surrogates, three bytes each, instead of four
//! bytes. The encoded string is preceded by its length in bytes as a
//! big-endian `u16`, so it can be at most [`MAX_LEN`] bytes long.

use std::fmt;

/// The most bytes the modified UTF-8 encoding of a string may take.
pub(crate) const MAX_LEN: usize = u16::MAX as usize;

/// A string whose encoding is longer than [`MAX_LEN`] bytes; Java's
/// `writeUTF` throws `UTFDataFormatException` for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TooLong {
    /// The encoded length.
    pub(crate) len: usize,
}

impl fmt::Display for TooLong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "string takes {} bytes in modified UTF-8, more than the {MAX_LEN} Java can write",
            self.len
        )
    }
}

impl std::error::Error for TooLong {}

/// The number of bytes `s` takes in modified UTF-8, without the length
/// prefix.
pub(crate) fn encoded_len(s: &str) -> usize {
    s.encode_utf16().map(unit_len).sum()
}

fn unit_len(unit: u16) -> usize {
    match unit {
        0x0001..=0x007f => 1,
        0x0000 | 0x0080..=0x07ff => 2,
        _ => 3,
    }
}

/// Appends `s` with its length prefix, as Java's `writeUTF` writes it.
pub(crate) fn push_utf(out: &mut Vec<u8>, s: &str) -> Result<(), TooLong> {
    let len = encoded_len(s);
    let prefix = u16::try_from(len).map_err(|_| TooLong { len })?;
    out.reserve(2 + len);
    out.extend_from_slice(&prefix.to_be_bytes());
    for unit in s.encode_utf16() {
        match unit_len(unit) {
            1 => out.push(unit as u8),
            2 => out.extend_from_slice(&[0xc0 | (unit >> 6) as u8, 0x80 | (unit & 0x3f) as u8]),
            _ => out.extend_from_slice(&[
                0xe0 | (unit >> 12) as u8,
                0x80 | ((unit >> 6) & 0x3f) as u8,
                0x80 | (unit & 0x3f) as u8,
            ]),
        }
    }
    Ok(())
}

/// Decodes the bytes of a modified UTF-8 string (without its length prefix)
/// as Java's `readUTF` does, or returns what is malformed.
///
/// Like Java, it accepts a raw zero byte and non-shortest forms such as
/// `E0 81 81`, and refuses lead bytes outside the one-, two- and three-byte
/// patterns (four-byte UTF-8 included), continuation bytes without the `10`
/// prefix, and sequences cut short. Surrogates that do not pair up are valid
/// in a Java string but not in a Rust one; each becomes U+FFFD, as in Go.
pub(crate) fn decode(bytes: &[u8]) -> Result<String, &'static str> {
    let mut units = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some((&first, tail)) = rest.split_first() {
        let continuation = |i: usize| match tail.get(i) {
            Some(&b) if b & 0xc0 == 0x80 => Ok(u16::from(b & 0x3f)),
            Some(_) => Err("malformed modified UTF-8 sequence"),
            None => Err("modified UTF-8 sequence cut short"),
        };
        let (unit, len) = match first >> 4 {
            0x0..=0x7 => (u16::from(first), 1),
            0xc | 0xd => ((u16::from(first & 0x1f) << 6) | continuation(0)?, 2),
            0xe => (
                (u16::from(first & 0x0f) << 12) | (continuation(0)? << 6) | continuation(1)?,
                3,
            ),
            _ => return Err("invalid modified UTF-8 lead byte"),
        };
        units.push(unit);
        rest = &rest[len..];
    }
    Ok(String::from_utf16_lossy(&units))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(s: &str) -> Vec<u8> {
        let mut out = Vec::new();
        push_utf(&mut out, s).expect("short string");
        out
    }

    /// What Java's DataOutputStream.writeUTF writes.
    #[test]
    fn encoding_matches_java() {
        let cases: &[(&str, &[u8])] = &[
            ("", &[0, 0]),
            ("Movie", b"\x00\x05Movie"),
            ("\0", &[0x00, 0x02, 0xc0, 0x80]),
            ("é", &[0x00, 0x02, 0xc3, 0xa9]),
            ("€", &[0x00, 0x03, 0xe2, 0x82, 0xac]),
            ("😀", &[0x00, 0x06, 0xed, 0xa0, 0xbd, 0xed, 0xb8, 0x80]),
        ];
        for &(text, want) in cases {
            assert_eq!(encode(text), want, "{text:?}");
            assert_eq!(encoded_len(text) + 2, want.len());
            assert_eq!(decode(&want[2..]).as_deref(), Ok(text));
        }
    }

    #[test]
    fn length_limit_is_java_limit() {
        let longest = "a".repeat(MAX_LEN);
        assert_eq!(encode(&longest).len(), MAX_LEN + 2);
        let mut out = Vec::new();
        assert_eq!(
            push_utf(&mut out, &"a".repeat(MAX_LEN + 1)),
            Err(TooLong { len: MAX_LEN + 1 })
        );
        // Each U+0800 takes 3 bytes, so 21846 of them do not fit.
        let wide = "\u{800}".repeat(21_846);
        assert_eq!(push_utf(&mut out, &wide), Err(TooLong { len: 65_538 }));
        assert!(out.is_empty(), "nothing is written for a refused string");
    }

    /// Java's readUTF accepts these; so does the decoder.
    #[test]
    fn decoding_is_as_lenient_as_java() {
        assert_eq!(decode(&[0x00]).as_deref(), Ok("\0"));
        assert_eq!(decode(&[0xe0, 0x81, 0x81]).as_deref(), Ok("A"));
        // A lone surrogate is a valid Java string; Rust cannot hold it.
        assert_eq!(decode(&[0xed, 0xa0, 0xbd]).as_deref(), Ok("\u{fffd}"));
    }

    #[test]
    fn malformed_input_is_refused() {
        for bytes in [
            &[0x80][..],
            &[0xf0, 0x80, 0x80, 0x80],
            &[0xc3],
            &[0xc3, 0x29],
            &[0xe2, 0x82],
            &[0xe2, 0x28, 0xac],
        ] {
            assert!(decode(bytes).is_err(), "{bytes:x?}");
        }
    }
}
