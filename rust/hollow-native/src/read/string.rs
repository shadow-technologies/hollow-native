// SPDX-License-Identifier: Apache-2.0

//! A borrowed view of a string stored in a state.
//!
//! Hollow stores a string as one varint per UTF-16 code unit (Java's
//! `HollowObjectWriteRecord`), so ASCII text is stored byte for byte and
//! anything else is not UTF-8: a string cannot in general be borrowed as a
//! `&str`. [`HollowStr`] borrows the stored bytes instead and decodes them
//! on demand, with a fast path for ASCII.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt::{self, Write as _};
use std::hash::{Hash, Hasher};
use std::iter::FusedIterator;

/// A string field of a record, as stored: a borrowed view that reads the
/// state's memory in place.
///
/// Hollow stores a string as one variable-length integer per UTF-16 code
/// unit (Java's `char`), so ASCII text is stored as its own bytes and any
/// other text needs decoding. A `HollowStr` does what readers need without
/// building a `String`:
///
/// - compare: `==` with `str` and `String` ([`PartialEq`]) and ordering
///   ([`Ord`], [`PartialOrd<str>`]), as Java's `isStringFieldEqual` does;
/// - print: [`Display`](fmt::Display) writes the text, [`Debug`] writes it
///   quoted;
/// - read ASCII without copying: [`as_ascii_str`](HollowStr::as_ascii_str);
/// - convert: [`to_string_lossy`](HollowStr::to_string_lossy) borrows when
///   the text is ASCII and allocates otherwise; `String::from` always
///   allocates; [`push_to`](HollowStr::push_to) appends to a buffer the
///   caller reuses;
/// - iterate: [`chars`](HollowStr::chars) and the raw UTF-16
///   [`code_units`](HollowStr::code_units);
/// - measure: [`code_point_count`](HollowStr::code_point_count) and
///   [`len_utf16`](HollowStr::len_utf16), Java's `codePointCount` and
///   `length`, without decoding when the text is ASCII.
///
/// # Text that is not valid UTF-16
///
/// Java strings may hold unpaired surrogates, which no Rust `str` can. A
/// conversion to Rust text (`chars`, `Display`, `to_string_lossy`, ...)
/// replaces each with U+FFFD, as [`String::from_utf16_lossy`] does, and
/// such a string is equal to no `str`. [`code_units`](HollowStr::code_units)
/// returns what is stored, unpaired surrogates included. The same
/// replacement applies to bytes that are not a valid encoding, which only a
/// corrupt blob holds: a unit of more than 16 bits, or one cut off by the
/// end of the data, reads as one U+FFFD.
///
/// A `HollowStr` borrows the state it was read from (`'a`), is `Copy`, and
/// is two words.
///
/// ```
/// # use hollow_native::read::{ReadState, HollowStr};
/// # let blob = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/spike-mixed-snapshot-1.blob"))?;
/// # let state = ReadState::read_snapshot(&blob[..])?;
/// let strings = state.object_type("String").ok_or("no String type")?;
/// let value = strings.field_index("value").ok_or("no value field")?;
/// for ordinal in strings.populated_ordinals() {
///     let Some(text) = strings.read_str(ordinal, value) else { continue };
///     if text == "日本語" {
///         assert_eq!(text.as_ascii_str(), None);
///         assert_eq!(text.code_point_count(), 3);
///         assert_eq!(text.to_string(), "日本語");
///     }
/// }
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy)]
pub struct HollowStr<'a> {
    encoded: &'a [u8],
}

impl<'a> HollowStr<'a> {
    /// A view of stored string bytes.
    #[inline]
    pub(crate) fn from_stored(encoded: &'a [u8]) -> Self {
        HollowStr { encoded }
    }

    /// The stored bytes: the text itself when it is ASCII. Hash keys and
    /// indexes hash and compare these.
    #[allow(dead_code, reason = "used by the hash-key lookups and indexes")]
    #[inline]
    pub(crate) fn stored_bytes(&self) -> &'a [u8] {
        self.encoded
    }

    /// The text as a `&str` without copying, when it is ASCII (stored as
    /// its own bytes); `None` otherwise. A cheap check: one pass over the
    /// bytes, eight at a time.
    #[inline]
    pub fn as_ascii_str(&self) -> Option<&'a str> {
        if is_ascii(self.encoded) {
            std::str::from_utf8(self.encoded).ok()
        } else {
            None
        }
    }

    /// Whether the text is empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.encoded.is_empty()
    }

    /// The number of Unicode code points (Java's `codePointCount`): an
    /// unpaired surrogate counts as one. For ASCII text it is the length of
    /// the stored bytes, with no decoding.
    #[inline]
    pub fn code_point_count(&self) -> usize {
        if is_ascii(self.encoded) {
            self.encoded.len()
        } else {
            self.chars().count()
        }
    }

    /// The number of UTF-16 code units (Java's `String.length`). For ASCII
    /// text it is the length of the stored bytes, with no decoding.
    #[inline]
    pub fn len_utf16(&self) -> usize {
        if is_ascii(self.encoded) {
            self.encoded.len()
        } else {
            self.code_units().count()
        }
    }

    /// The text: borrowed when it is ASCII, decoded into a new `String`
    /// otherwise (unpaired surrogates become U+FFFD).
    pub fn to_string_lossy(self) -> Cow<'a, str> {
        match self.as_ascii_str() {
            Some(text) => Cow::Borrowed(text),
            None => Cow::Owned(self.chars().collect()),
        }
    }

    /// Appends the text to `buf` (unpaired surrogates become U+FFFD),
    /// allocating only to grow `buf`.
    pub fn push_to(self, buf: &mut String) {
        match self.as_ascii_str() {
            Some(text) => buf.push_str(text),
            None => buf.extend(self.chars()),
        }
    }

    /// The characters of the text, decoded as they are read; unpaired
    /// surrogates become U+FFFD. `chars().count()` is the number of code
    /// points.
    #[inline]
    pub fn chars(self) -> impl Iterator<Item = char> + 'a {
        Chars {
            units: Units(self.encoded),
        }
    }

    /// The stored UTF-16 code units, unpaired surrogates included: Java's
    /// `String.charAt` sequence. `code_units().count()` is Java's
    /// `String.length()`.
    #[inline]
    pub fn code_units(self) -> impl Iterator<Item = u16> + 'a {
        // A unit that is not malformed is at most 16 bits.
        Units(self.encoded).map(|unit| unit.map_or(REPLACEMENT, |u| u as u16))
    }
}

/// The code unit of U+FFFD.
const REPLACEMENT: u16 = 0xfffd;

impl fmt::Display for HollowStr<'_> {
    /// Writes the text; unpaired surrogates become U+FFFD.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.as_ascii_str() {
            Some(text) => f.pad(text),
            None => {
                if f.width().is_none() && f.precision().is_none() {
                    self.chars().try_for_each(|c| f.write_char(c))
                } else {
                    f.pad(&self.to_string_lossy())
                }
            }
        }
    }
}

impl fmt::Debug for HollowStr<'_> {
    /// Writes the text quoted and escaped, as `str`'s `Debug` does.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.as_ascii_str() {
            Some(text) => fmt::Debug::fmt(text, f),
            None => fmt::Debug::fmt(&*self.to_string_lossy(), f),
        }
    }
}

impl From<HollowStr<'_>> for String {
    /// Decodes the text into a new `String`; unpaired surrogates become
    /// U+FFFD.
    fn from(s: HollowStr<'_>) -> String {
        s.to_string_lossy().into_owned()
    }
}

impl<'a> From<HollowStr<'a>> for Cow<'a, str> {
    /// [`HollowStr::to_string_lossy`].
    fn from(s: HollowStr<'a>) -> Cow<'a, str> {
        s.to_string_lossy()
    }
}

impl PartialEq for HollowStr<'_> {
    /// Equal when the two hold the same UTF-16 code units.
    fn eq(&self, other: &HollowStr<'_>) -> bool {
        // Java's writer gives each unit one encoding: equal bytes are equal
        // units, and different bytes are different units unless a corrupt
        // blob encoded a unit in a longer form.
        self.encoded == other.encoded
            || (!(is_ascii(self.encoded) && is_ascii(other.encoded))
                && self.code_units().eq(other.code_units()))
    }
}

impl Eq for HollowStr<'_> {}

impl PartialEq<str> for HollowStr<'_> {
    /// Equal when the text is `other`, compared without decoding into a
    /// buffer. A string with an unpaired surrogate equals no `str`.
    fn eq(&self, other: &str) -> bool {
        if other.is_ascii() {
            // ASCII text is stored as itself, and any other text is stored
            // with at least one byte of 0x80 or more.
            self.encoded == other.as_bytes()
        } else {
            // The units of `other` are valid UTF-16, so a stored unpaired
            // surrogate never matches them, and a malformed unit matches
            // nothing.
            Units(self.encoded).eq(other.encode_utf16().map(|u| Some(u32::from(u))))
        }
    }
}

impl PartialEq<&str> for HollowStr<'_> {
    fn eq(&self, other: &&str) -> bool {
        *self == **other
    }
}

impl PartialEq<String> for HollowStr<'_> {
    fn eq(&self, other: &String) -> bool {
        *self == **other
    }
}

impl PartialEq<HollowStr<'_>> for str {
    fn eq(&self, other: &HollowStr<'_>) -> bool {
        *other == *self
    }
}

impl PartialEq<HollowStr<'_>> for &str {
    fn eq(&self, other: &HollowStr<'_>) -> bool {
        *other == **self
    }
}

impl Ord for HollowStr<'_> {
    /// Orders by code point, as `str` orders (and unlike Java's
    /// `String.compareTo`, which orders by UTF-16 code unit; the two differ
    /// only for text beyond U+FFFF). An unpaired surrogate orders as
    /// U+FFFD.
    fn cmp(&self, other: &HollowStr<'_>) -> Ordering {
        if is_ascii(self.encoded) && is_ascii(other.encoded) {
            self.encoded.cmp(other.encoded)
        } else {
            self.chars()
                .cmp(other.chars())
                // Equal text from different units (a replaced surrogate
                // against a stored U+FFFD): order by units, as Eq tells
                // them apart.
                .then_with(|| self.code_units().cmp(other.code_units()))
        }
    }
}

impl PartialOrd for HollowStr<'_> {
    fn partial_cmp(&self, other: &HollowStr<'_>) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialOrd<str> for HollowStr<'_> {
    /// Orders as [`Ord`] does, against a `str`.
    fn partial_cmp(&self, other: &str) -> Option<Ordering> {
        Some(match self.as_ascii_str() {
            Some(text) => text.cmp(other),
            None => self
                .chars()
                .cmp(other.chars())
                .then_with(|| self.code_units().cmp(other.encode_utf16())),
        })
    }
}

impl Hash for HollowStr<'_> {
    /// Hashes the code units, consistently with [`PartialEq`] between
    /// `HollowStr`s (not with `str`'s `Hash`).
    fn hash<H: Hasher>(&self, state: &mut H) {
        if is_ascii(self.encoded) {
            // The units are the bytes.
            for &b in self.encoded {
                state.write_u16(u16::from(b));
            }
        } else {
            for unit in self.code_units() {
                state.write_u16(unit);
            }
        }
        // A terminator, as str writes one, so that ("ab", "c") and ("a",
        // "bc") hash differently in a tuple.
        state.write_u8(0xff);
    }
}

/// The characters of a [`HollowStr`].
#[derive(Clone, Debug)]
struct Chars<'a> {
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

impl FusedIterator for Chars<'_> {}

/// The UTF-16 code units of stored string bytes; `None` for a malformed
/// unit: one of more than 16 bits, or one cut off by the end of the data.
///
/// A unit is a varint: up to three bytes, the last below 0x80. A unit of
/// more than three bytes is read as one malformed unit of three bytes.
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
        // Three bytes without an end, or the end of the data first.
        self.0 = rest.get(2..).unwrap_or_default();
        Some(None)
    }
}

impl FusedIterator for Units<'_> {}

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
    use std::collections::hash_map::DefaultHasher;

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

    fn hash(s: HollowStr<'_>) -> u64 {
        let mut h = DefaultHasher::new();
        s.hash(&mut h);
        h.finish()
    }

    const TEXTS: &[&str] = &[
        "",
        "a",
        "hello, world",
        "exactly8",
        "sixteen bytes!!!",
        "héllo",
        "日本語のテキスト",
        "emoji 😀 and 𝄞",
        "\u{7f}\u{80}\u{3fff}\u{4000}\u{ffff}",
        "quote \" and \\ backslash",
    ];

    #[test]
    fn decodes_and_compares_text() {
        for &text in TEXTS {
            let stored = encode(text);
            let s = HollowStr::from_stored(&stored);
            assert_eq!(s.code_point_count(), text.chars().count(), "{text}");
            assert_eq!(s.len_utf16(), text.encode_utf16().count(), "{text}");
            assert_eq!(String::from(s), text);
            assert_eq!(s.to_string(), text);
            assert_eq!(s.to_string_lossy(), text);
            assert_eq!(format!("{s:?}"), format!("{text:?}"));
            assert_eq!(format!("{s:>30}"), format!("{text:>30}"));
            assert_eq!(s.as_ascii_str(), text.is_ascii().then_some(text));
            assert_eq!(
                s.code_units().collect::<Vec<_>>(),
                text.encode_utf16().collect::<Vec<_>>()
            );
            let mut buf = String::from(">");
            s.push_to(&mut buf);
            assert_eq!(buf, format!(">{text}"));
            assert!(s == *text, "{text}");
            assert!(s == text);
            assert!(text == s);
            let owned = String::from(text);
            assert!(s == owned, "PartialEq<String>");
            assert!(s != *format!("{text}x"));
            assert_eq!(s.is_empty(), text.is_empty());
        }
    }

    #[test]
    fn orders_and_hashes_like_the_text() {
        let stored: Vec<Vec<u8>> = TEXTS.iter().map(|t| encode(t)).collect();
        for (a, sa) in TEXTS.iter().zip(&stored) {
            for (b, sb) in TEXTS.iter().zip(&stored) {
                let (x, y) = (HollowStr::from_stored(sa), HollowStr::from_stored(sb));
                assert_eq!(x.cmp(&y), a.cmp(b), "{a} vs {b}");
                assert_eq!(x.partial_cmp(*b), Some(a.cmp(b)), "{a} vs {b}");
                assert_eq!(x == y, a == b);
                if a == b {
                    assert_eq!(hash(x), hash(y));
                }
            }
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

    /// Java strings may hold unpaired surrogates: they are kept as code
    /// units and replaced in text, and such a string equals no `str`.
    #[test]
    fn unpaired_surrogates_and_malformed_units_are_replaced() {
        let r = char::REPLACEMENT_CHARACTER;
        // A lone high surrogate, a lone low one, and a high one at the end.
        let units = [0xd83d, 0x41, 0xde00, 0x42, 0xd83d];
        let stored = encode_units(&units);
        let s = HollowStr::from_stored(&stored);
        assert_eq!(s.chars().collect::<String>(), format!("{r}A{r}B{r}"));
        assert_eq!(s.code_units().collect::<Vec<_>>(), units);
        assert_eq!(s.code_point_count(), 5);
        assert!(s != *format!("{r}A{r}B{r}"));
        // A pair counts once.
        let stored = encode_units(&[0xd83d, 0xde00]);
        assert_eq!(HollowStr::from_stored(&stored).code_point_count(), 1);
        // A unit beyond 16 bits, and one cut off by the end of the data.
        let s = HollowStr::from_stored(&[0x84, 0x80, 0x00, b'a']);
        assert_eq!(s.chars().collect::<String>(), format!("{r}a"));
        assert_eq!(s.code_units().collect::<Vec<_>>(), [0xfffd, 0x61]);
        let s = HollowStr::from_stored(&[b'a', 0x81]);
        assert_eq!(s.chars().collect::<String>(), format!("a{r}"));
        let s = HollowStr::from_stored(&[0x81, 0x81, 0x81, b'a']);
        assert_eq!(s.chars().count(), 2);
        assert!(s != "a");
        // Every iterator stops on every input.
        for bytes in [
            &[0x81u8, 0x81, 0x81, 0x81, 0x81][..],
            &[0xff; 7],
            &[0x80, 0, 0x80],
        ] {
            let s = HollowStr::from_stored(bytes);
            assert!(s.chars().count() <= bytes.len());
            assert!(s.code_units().count() <= bytes.len());
            let _ = s.to_string();
            let _ = hash(s);
        }
    }
}
