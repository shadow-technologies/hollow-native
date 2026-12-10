// SPDX-License-Identifier: Apache-2.0

//! A borrowed view of a string stored in a state.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};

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
///   [`code_units`](HollowStr::code_units).
///
/// # Text that is not valid UTF-16
///
/// Java strings may hold unpaired surrogates, which no Rust `str` can. A
/// conversion to Rust text (`chars`, `Display`, `to_string_lossy`, ...)
/// replaces each with U+FFFD, as [`String::from_utf16_lossy`] does, and
/// such a string is equal to no `str`. [`code_units`](HollowStr::code_units)
/// returns what is stored, unpaired surrogates included. The same
/// replacement applies to bytes that are not a valid encoding, which only a
/// corrupt blob holds.
///
/// A `HollowStr` borrows the state it was read from (`'a`), is `Copy`, and
/// is two words.
#[derive(Clone, Copy)]
pub struct HollowStr<'a> {
    encoded: &'a [u8],
}

impl<'a> HollowStr<'a> {
    /// The text as a `&str` without copying, when it is ASCII (stored as
    /// its own bytes); `None` otherwise. A cheap check: one pass over the
    /// bytes.
    pub fn as_ascii_str(&self) -> Option<&'a str> {
        todo!()
    }

    /// The text: borrowed when it is ASCII, decoded into a new `String`
    /// otherwise (unpaired surrogates become U+FFFD).
    pub fn to_string_lossy(self) -> Cow<'a, str> {
        todo!()
    }

    /// Appends the text to `buf` (unpaired surrogates become U+FFFD),
    /// allocating only to grow `buf`.
    pub fn push_to(self, buf: &mut String) {
        todo!()
    }

    /// The characters of the text, decoded as they are read; unpaired
    /// surrogates become U+FFFD. `chars().count()` is the number of code
    /// points.
    pub fn chars(self) -> impl Iterator<Item = char> + 'a {
        std::iter::from_fn(|| todo!())
    }

    /// The stored UTF-16 code units, unpaired surrogates included: Java's
    /// `String.charAt` sequence. `code_units().count()` is Java's
    /// `String.length()`.
    pub fn code_units(self) -> impl Iterator<Item = u16> + 'a {
        std::iter::from_fn(|| todo!())
    }
}

impl fmt::Display for HollowStr<'_> {
    /// Writes the text; unpaired surrogates become U+FFFD.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

impl fmt::Debug for HollowStr<'_> {
    /// Writes the text quoted and escaped, as `str`'s `Debug` does.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

impl From<HollowStr<'_>> for String {
    /// Decodes the text into a new `String`; unpaired surrogates become
    /// U+FFFD.
    fn from(s: HollowStr<'_>) -> String {
        todo!()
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
        todo!()
    }
}

impl Eq for HollowStr<'_> {}

impl PartialEq<str> for HollowStr<'_> {
    /// Equal when the text is `other`, compared without decoding into a
    /// buffer. A string with an unpaired surrogate equals no `str`.
    fn eq(&self, other: &str) -> bool {
        todo!()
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
        todo!()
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
        todo!()
    }
}

impl Hash for HollowStr<'_> {
    /// Hashes the code units, consistently with [`PartialEq`] between
    /// `HollowStr`s (not with `str`'s `Hash`).
    fn hash<H: Hasher>(&self, state: &mut H) {
        todo!()
    }
}
