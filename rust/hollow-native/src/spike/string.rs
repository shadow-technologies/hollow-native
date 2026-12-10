// SPDX-License-Identifier: Apache-2.0

//! Borrowed views of stored strings.
//!
//! Hollow stores a string as one varint per UTF-16 code unit (Java's
//! `HollowObjectWriteRecord`), so ASCII text is stored byte for byte and
//! anything else is not UTF-8: a string cannot in general be borrowed as a
//! `&str`. [`HollowStr`] borrows the stored bytes instead and decodes them
//! on demand, with a fast path for ASCII.

use std::fmt::{self, Write};

/// A string field's value, borrowed from the state that holds it.
///
/// The bytes are Hollow's encoding of the text, one varint per UTF-16 code
/// unit. A surrogate that is not part of a pair decodes as U+FFFD, as does
/// a unit whose encoding is malformed (data Java never writes); the code
/// point count counts each as one, as Java's `String.codePointCount` counts
/// an unpaired surrogate.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct HollowStr<'a> {
    bytes: &'a [u8],
}

impl<'a> HollowStr<'a> {
    /// A view of stored string bytes.
    #[inline]
    pub fn from_stored(bytes: &'a [u8]) -> Self {
        HollowStr { bytes }
    }

    /// The stored bytes: the text itself when it is ASCII. Indexes hash and
    /// compare these.
    #[inline]
    pub fn stored_bytes(&self) -> &'a [u8] {
        self.bytes
    }

    /// Reports whether the text is ASCII, which is when the stored bytes
    /// are the text. It tests eight bytes at a time.
    #[inline]
    pub fn is_ascii(&self) -> bool {
        is_ascii(self.bytes)
    }

    /// The text as a `&str` when it is ASCII, without copying.
    #[inline]
    pub fn as_ascii_str(&self) -> Option<&'a str> {
        if self.is_ascii() {
            std::str::from_utf8(self.bytes).ok()
        } else {
            None
        }
    }

    /// Reports whether the text is empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// The number of Unicode code points (Java's `codePointCount`).
    #[inline]
    pub fn code_point_count(&self) -> usize {
        if self.is_ascii() {
            self.bytes.len()
        } else {
            self.chars().count()
        }
    }

    /// The characters of the text.
    #[inline]
    pub fn chars(&self) -> Chars<'a> {
        Chars {
            units: Units(self.bytes),
        }
    }

    /// Appends the text to `out`.
    pub fn push_to(&self, out: &mut String) {
        match self.as_ascii_str() {
            Some(text) => out.push_str(text),
            None => out.extend(self.chars()),
        }
    }

    /// The text in a new `String`. A [`HollowStr`] compares with `&str`
    /// without this allocation.
    pub fn to_owned_string(&self) -> String {
        let mut out = String::with_capacity(self.bytes.len());
        self.push_to(&mut out);
        out
    }
}

impl fmt::Display for HollowStr<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.as_ascii_str() {
            Some(text) => f.write_str(text),
            None => self.chars().try_for_each(|c| f.write_char(c)),
        }
    }
}

impl fmt::Debug for HollowStr<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_char('"')?;
        for c in self.chars() {
            fmt::Display::fmt(&c.escape_debug(), f)?;
        }
        f.write_char('"')
    }
}

impl PartialEq<str> for HollowStr<'_> {
    /// Compares the text with `other` without decoding it into a `String`.
    fn eq(&self, other: &str) -> bool {
        if other.is_ascii() {
            // ASCII text is stored as itself, and any other text is stored
            // with at least one byte of 0x80 or more.
            self.bytes == other.as_bytes()
        } else {
            self.chars().eq(other.chars())
        }
    }
}

impl PartialEq<&str> for HollowStr<'_> {
    fn eq(&self, other: &&str) -> bool {
        *self == **other
    }
}

/// The characters of a [`HollowStr`].
#[derive(Clone, Debug)]
pub struct Chars<'a> {
    units: Units<'a>,
}

impl Iterator for Chars<'_> {
    type Item = char;

    #[inline]
    fn next(&mut self) -> Option<char> {
        let unit = self.units.next()?;
        let Some(unit) = unit else {
            return Some(char::REPLACEMENT_CHARACTER);
        };
        if let Some(c) = char::from_u32(unit) {
            return Some(c);
        }
        // A surrogate: a high one followed by a low one is a pair.
        if (0xd800..0xdc00).contains(&unit) {
            let mut ahead = self.units.clone();
            if let Some(Some(low @ 0xdc00..=0xdfff)) = ahead.next() {
                self.units = ahead;
                let c = 0x10000 + ((unit - 0xd800) << 10) + (low - 0xdc00);
                return Some(char::from_u32(c).unwrap_or(char::REPLACEMENT_CHARACTER));
            }
        }
        Some(char::REPLACEMENT_CHARACTER)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        // At most three bytes per unit, at most one character per unit.
        let n = self.units.0.len();
        (n.div_ceil(6), Some(n))
    }
}

/// The UTF-16 code units of stored string bytes; `None` for a malformed
/// unit: one of more than 16 bits, or one whose third byte or the end of
/// the data comes before its last byte, which ends the data.
#[derive(Clone, Debug)]
struct Units<'a>(&'a [u8]);

impl Iterator for Units<'_> {
    type Item = Option<u32>;

    #[inline]
    fn next(&mut self) -> Option<Option<u32>> {
        let (&first, rest) = self.0.split_first()?;
        if first < 0x80 {
            self.0 = rest;
            return Some(Some(u32::from(first)));
        }
        let mut value = u32::from(first & 0x7f);
        for (i, &b) in rest.iter().enumerate().take(2) {
            value = value << 7 | u32::from(b & 0x7f);
            if b < 0x80 {
                self.0 = &rest[i + 1..];
                return Some((value <= 0xffff).then_some(value));
            }
        }
        self.0 = &[];
        Some(None)
    }
}

/// Reports whether every byte is below 0x80, eight bytes at a time.
#[inline]
pub(crate) fn is_ascii(bytes: &[u8]) -> bool {
    let mut chunks = bytes.chunks_exact(8);
    let mut high = 0;
    for chunk in &mut chunks {
        let mut word = [0; 8];
        word.copy_from_slice(chunk);
        high |= u64::from_le_bytes(word);
    }
    for &b in chunks.remainder() {
        high |= u64::from(b);
    }
    high & 0x8080_8080_8080_8080 == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::varint;

    /// Hollow's encoding of UTF-16 code units.
    fn encode_units(units: &[u16]) -> Vec<u8> {
        let mut out = Vec::new();
        for &u in units {
            // A unit is a non-negative int, which push_vint writes in the
            // same base-128 form as Java's writeVInt.
            varint::push_vint(&mut out, i32::from(u));
        }
        out
    }

    fn encode(text: &str) -> Vec<u8> {
        encode_units(&text.encode_utf16().collect::<Vec<_>>())
    }

    #[test]
    fn decodes_and_compares_text() {
        for text in [
            "",
            "a",
            "hello, world",
            "exactly8",
            "sixteen bytes!!!",
            "héllo",
            "日本語のテキスト",
            "emoji 😀 and 𝄞",
            "\u{7f}\u{80}\u{3fff}\u{4000}\u{ffff}",
        ] {
            let stored = encode(text);
            let s = HollowStr::from_stored(&stored);
            assert_eq!(s.is_ascii(), text.is_ascii(), "{text}");
            assert_eq!(s.code_point_count(), text.chars().count(), "{text}");
            assert_eq!(s.to_owned_string(), text);
            assert_eq!(s.to_string(), text);
            assert_eq!(format!("{s:?}"), format!("{text:?}"));
            assert_eq!(s.as_ascii_str(), text.is_ascii().then_some(text));
            assert!(s == *text, "{text}");
            assert!(s == text);
            assert!(s != *format!("{text}x"));
            assert_eq!(s.is_empty(), text.is_empty());
        }
    }

    #[test]
    fn ascii_detection_at_every_position() {
        for len in 0..40 {
            let mut bytes = vec![b'a'; len];
            assert!(is_ascii(&bytes));
            for i in 0..len {
                bytes[i] = 0x80;
                assert!(!is_ascii(&bytes), "len {len}, high byte at {i}");
                bytes[i] = b'a';
            }
        }
    }

    #[test]
    fn unpaired_surrogates_and_malformed_units_are_replaced() {
        let r = char::REPLACEMENT_CHARACTER;
        // A lone high surrogate, a lone low one, and a high one at the end.
        let stored = encode_units(&[0xd83d, 0x41, 0xde00, 0x42, 0xd83d]);
        let s = HollowStr::from_stored(&stored);
        assert_eq!(s.chars().collect::<String>(), format!("{r}A{r}B{r}"));
        assert_eq!(s.code_point_count(), 5);
        // A pair counts once.
        let stored = encode_units(&[0xd83d, 0xde00]);
        assert_eq!(HollowStr::from_stored(&stored).code_point_count(), 1);
        // A unit beyond 16 bits, and one cut off by the end of the data.
        let s = HollowStr::from_stored(&[0x84, 0x80, 0x00, b'a']);
        assert_eq!(s.chars().collect::<String>(), format!("{r}a"));
        let s = HollowStr::from_stored(&[b'a', 0x81]);
        assert_eq!(s.chars().collect::<String>(), format!("a{r}"));
        let s = HollowStr::from_stored(&[0x81, 0x81, 0x81, b'a']);
        assert_eq!(s.chars().collect::<String>(), format!("{r}"));
        assert!(s != "a");
    }
}
