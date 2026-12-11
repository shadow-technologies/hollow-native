// SPDX-License-Identifier: Apache-2.0

//! A small, dependency-free JSON reader and writer, sufficient for the
//! parity protocol (`parity/README.md`).
//!
//! Rust's standard library has no JSON support and the driver may depend on
//! nothing but `hollow-native`, so, like the Java reference driver
//! (`parity/java/.../Json.java`), the driver carries its own. The reader
//! follows RFC 8259 strictly (as Go's `encoding/json`, which writes the
//! scenarios, does) with these choices, each taken from the Go driver:
//!
//! * Numbers keep their meaning exactly: an integer that fits `i64` is
//!   [`Number::Int`]; everything else is a [`Float`] holding the correctly
//!   rounded `f64` **and** the correctly rounded `f32` of the same token
//!   (parsing the token straight to `f32`, as Go's `ParseFloat(_, 32)` and
//!   Java's `Float.parseFloat` do, differs from rounding the `f64` twice).
//! * A string escape for an unpaired surrogate becomes U+FFFD, as in Go's
//!   `decodeState.unquote`; Rust strings cannot hold one.
//! * A duplicate object key keeps the last value, as in Go's decoder into a
//!   map; the key keeps the position of its first occurrence.
//! * Nesting deeper than a limit is an error rather than a stack overflow.
//!
//! The writer produces what the driver emits: compact JSON in which every
//! character outside printable ASCII is a `\uXXXX` escape of its UTF-16 code
//! units (`Json.quote` in the Java driver, `appendQuoted` in the Go
//! driver), so outputs compare byte for byte across drivers.

// Removed when the commands that use this module are written.

use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::io::{self, BufRead};

/// The nesting depth ([`Options::max_depth`]) the parser accepts by default.
/// Go's decoder allows 10000, but no protocol file nests anywhere near this
/// deep; 512 keeps the recursion far inside even a 2 MiB thread stack.
pub(crate) const DEFAULT_MAX_DEPTH: usize = 512;

/// Objects with more entries than this index their keys while parsing, so
/// that duplicate detection is not quadratic.
const OBJECT_INDEX_THRESHOLD: usize = 16;

/// A parsed JSON value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    /// `null`.
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// A number.
    Number(Number),
    /// A string.
    String(String),
    /// An array.
    Array(Vec<Value>),
    /// An object.
    Object(Object),
}

/// A JSON number: an exact integer, or a floating-point number.
///
/// Whether a token is an integer is decided by its syntax (no fraction and
/// no exponent), as the Go driver's `ParseInt` does: `1.0` is a float.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Number {
    /// An integer token that fits `i64`, exactly (`-0` excepted).
    Int(i64),
    /// The token `-0`: the integer zero for an `int`/`long` field and
    /// negative zero for a `float`/`double` field, as Go's `ParseInt` and
    /// `ParseFloat` read it.
    NegativeZero,
    /// Any other token: one with a fraction or exponent, or an integer
    /// beyond `i64`.
    Float(Float),
}

/// A floating-point JSON token, parsed once as `f64` and once as `f32`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Float {
    /// The token rounded to the nearest `f64` (infinite on overflow, which
    /// the protocol's float fields reject).
    pub(crate) double: f64,
    /// The token rounded to the nearest `f32` (infinite on overflow).
    pub(crate) single: f32,
    /// The token's text, kept when [`Options::float_text`] asks for it.
    pub(crate) text: Option<Box<str>>,
}

impl Number {
    /// The integer, for an integer token that fits `i64` (and `-0`).
    pub(crate) fn as_i64(&self) -> Option<i64> {
        match self {
            Number::Int(v) => Some(*v),
            Number::NegativeZero => Some(0),
            Number::Float(_) => None,
        }
    }

    /// The value as an `f64`: what `ParseFloat(token, 64)` returns.
    pub(crate) fn as_f64(&self) -> f64 {
        match self {
            Number::Int(v) => *v as f64,
            Number::NegativeZero => -0.0,
            Number::Float(f) => f.double,
        }
    }

    /// The value as an `f32`: what `ParseFloat(token, 32)` returns.
    pub(crate) fn as_f32(&self) -> f32 {
        match self {
            Number::Int(v) => *v as f32,
            Number::NegativeZero => -0.0,
            Number::Float(f) => f.single,
        }
    }

    /// Appends the number as JSON: an integer in decimal, a float as its
    /// token when it was kept and otherwise as the shortest text that reads
    /// back to the same `f64`. A non-finite float, which JSON cannot
    /// express, is written as `null`.
    pub(crate) fn write(&self, out: &mut String) {
        match self {
            Number::Int(v) => {
                let _ = write!(out, "{v}");
            }
            Number::NegativeZero => out.push_str("-0"),
            Number::Float(f) => match &f.text {
                Some(text) => out.push_str(text),
                None if f.double.is_finite() => {
                    let _ = write!(out, "{:?}", f.double);
                }
                None => out.push_str("null"),
            },
        }
    }
}

/// A JSON object: its members in source order, each key once.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Object {
    entries: Vec<(String, Value)>,
}

impl Object {
    /// An empty object.
    #[cfg(test)]
    pub(crate) fn new() -> Object {
        Object::default()
    }

    /// The number of members.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the object has no members.
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The value of a member.
    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// Whether the object has a member of that name.
    #[cfg(test)]
    pub(crate) fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// Sets a member. A key that is already present keeps its position and
    /// takes the new value, so the last of several duplicates wins.
    #[cfg(test)]
    pub(crate) fn insert(&mut self, key: String, value: Value) {
        match self.entries.iter_mut().find(|(k, _)| *k == key) {
            Some(entry) => entry.1 = value,
            None => self.entries.push((key, value)),
        }
    }

    /// Removes a member and returns its value, so that a large value can be
    /// taken out of a parsed document rather than cloned.
    pub(crate) fn take(&mut self, key: &str) -> Option<Value> {
        let at = self.entries.iter().position(|(k, _)| k == key)?;
        Some(self.entries.remove(at).1)
    }

    /// The members in order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v))
    }
}

impl Value {
    /// The name of the value's kind, for error messages.
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        }
    }

    /// Whether the value is `null`.
    pub(crate) fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// The boolean, for `true` and `false`.
    pub(crate) fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// The number.
    pub(crate) fn as_number(&self) -> Option<&Number> {
        match self {
            Value::Number(n) => Some(n),
            _ => None,
        }
    }

    /// The integer, for an integer number that fits `i64`.
    pub(crate) fn as_i64(&self) -> Option<i64> {
        self.as_number().and_then(Number::as_i64)
    }

    /// The string.
    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }

    /// The members of an object, by value.
    pub(crate) fn into_object(self) -> Result<Object, Value> {
        match self {
            Value::Object(o) => Ok(o),
            other => Err(other),
        }
    }

    /// The elements of an array.
    pub(crate) fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(items) => Some(items),
            _ => None,
        }
    }

    /// The members of an object.
    pub(crate) fn as_object(&self) -> Option<&Object> {
        match self {
            Value::Object(o) => Some(o),
            _ => None,
        }
    }

    /// The member of an object, `None` for another kind or a missing key.
    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        self.as_object().and_then(|o| o.get(key))
    }

    /// Appends the value as compact JSON, with strings escaped as
    /// [`write_quoted`] does.
    pub(crate) fn write(&self, out: &mut String) {
        match self {
            Value::Null => out.push_str("null"),
            Value::Bool(true) => out.push_str("true"),
            Value::Bool(false) => out.push_str("false"),
            Value::Number(n) => n.write(out),
            Value::String(s) => write_quoted(out, s),
            Value::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write(out);
                }
                out.push(']');
            }
            Value::Object(o) => {
                out.push('{');
                for (i, (key, value)) in o.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_quoted(out, key);
                    out.push(':');
                    value.write(out);
                }
                out.push('}');
            }
        }
    }

    /// The value as compact JSON text.
    pub(crate) fn to_json(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }
}

/// Appends `s` as a quoted string in which `"` and `\` are backslash-escaped
/// and every character outside printable ASCII (`0x20..=0x7e`) is written as
/// `\uXXXX` UTF-16 code units in lower-case hex. The result is pure ASCII.
/// This is `Json.quote` of the Java driver and `appendQuoted` of the Go
/// driver, which the dumps and query outputs are compared by.
pub(crate) fn write_quoted(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            ' '..='~' => out.push(c),
            _ => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
        }
    }
    out.push('"');
}

/// `s` as a quoted string, see [`write_quoted`].
#[cfg(test)]
pub(crate) fn quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    write_quoted(&mut out, s);
    out
}

/// Appends a key tuple of the `query` output (`parity/README.md`) as the
/// Go driver's `keyText` and the Java driver's `keyText` write it: `[`, the
/// values separated by `,`, `]`, with a string quoted by [`write_quoted`], and
/// any other scalar as its source text (a number as its token when the
/// value was parsed with [`Options::float_text`], `true`, `false`, `null`).
/// An array or object, which no key holds, is written as compact JSON.
pub(crate) fn write_key_tuple(out: &mut String, key: &[Value]) {
    out.push('[');
    for (i, value) in key.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        value.write(out);
    }
    out.push(']');
}

/// What a parse accepts and keeps.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Options {
    /// The deepest nesting of arrays and objects allowed.
    pub(crate) max_depth: usize,
    /// Keep the source text of floating-point tokens ([`Float::text`]), for
    /// values that are written back verbatim (query keys). It costs an
    /// allocation per float, so bulk readers leave it off.
    pub(crate) float_text: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            max_depth: DEFAULT_MAX_DEPTH,
            float_text: false,
        }
    }
}

/// A syntax error, with where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JsonError {
    /// The byte offset of the error in the input.
    pub(crate) offset: usize,
    /// Its line (from 1).
    pub(crate) line: usize,
    /// Its column in bytes (from 1).
    pub(crate) column: usize,
    /// What is wrong.
    pub(crate) message: String,
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "json: {} at line {}, column {} (byte offset {})",
            self.message, self.line, self.column, self.offset
        )
    }
}

impl std::error::Error for JsonError {}

/// Parses a JSON document held in a string.
#[cfg(test)]
pub(crate) fn parse(text: &str) -> Result<Value, JsonError> {
    parse_bytes(text.as_bytes())
}

/// Parses a JSON document held in bytes, which must be UTF-8 inside
/// strings (an invalid sequence is an error; Go's decoder would replace it).
#[cfg(test)]
pub(crate) fn parse_bytes(input: &[u8]) -> Result<Value, JsonError> {
    parse_with(input, Options::default())
}

/// Parses a JSON document held in bytes, which must be UTF-8 inside
/// strings, with explicit options.
pub(crate) fn parse_with(input: &[u8], options: Options) -> Result<Value, JsonError> {
    let mut p = Parser {
        input,
        pos: 0,
        options,
    };
    p.skip_ws();
    let value = p.value(0)?;
    p.skip_ws();
    if p.pos != input.len() {
        return p.fail(p.pos, "unexpected data after the value");
    }
    Ok(value)
}

/// A recursive-descent parser over a byte slice.
struct Parser<'a> {
    input: &'a [u8],
    pos: usize,
    options: Options,
}

impl<'a> Parser<'a> {
    fn error(&self, offset: usize, message: impl Into<String>) -> JsonError {
        let before = &self.input[..offset.min(self.input.len())];
        let line = before.iter().filter(|&&b| b == b'\n').count() + 1;
        let line_start = before
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |i| i + 1);
        JsonError {
            offset,
            line,
            column: before.len() - line_start + 1,
            message: message.into(),
        }
    }

    fn fail<T>(&self, offset: usize, message: impl Into<String>) -> Result<T, JsonError> {
        Err(self.error(offset, message))
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.input.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.input.get(self.pos).copied()
    }

    fn value(&mut self, depth: usize) -> Result<Value, JsonError> {
        let Some(b) = self.peek() else {
            return self.fail(self.pos, "unexpected end of input");
        };
        match b {
            b'{' => self.object(depth),
            b'[' => self.array(depth),
            b'"' => self.string().map(Value::String),
            b't' => self.literal(b"true", Value::Bool(true)),
            b'f' => self.literal(b"false", Value::Bool(false)),
            b'n' => self.literal(b"null", Value::Null),
            b'-' | b'0'..=b'9' => self.number(),
            _ => self.fail(self.pos, format!("unexpected {}", describe(b))),
        }
    }

    fn literal(&mut self, word: &'static [u8], value: Value) -> Result<Value, JsonError> {
        if self.input[self.pos..].starts_with(word) {
            self.pos += word.len();
            Ok(value)
        } else {
            let word = String::from_utf8_lossy(word);
            self.fail(self.pos, format!("invalid literal, expected {word}"))
        }
    }

    fn enter(&self, depth: usize) -> Result<(), JsonError> {
        if depth >= self.options.max_depth {
            return self.fail(
                self.pos,
                format!("nesting is deeper than {}", self.options.max_depth),
            );
        }
        Ok(())
    }

    fn array(&mut self, depth: usize) -> Result<Value, JsonError> {
        self.enter(depth)?;
        self.pos += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Value::Array(items));
        }
        loop {
            self.skip_ws();
            items.push(self.value(depth + 1)?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Value::Array(items));
                }
                Some(_) => return self.fail(self.pos, "expected ',' or ']'"),
                None => return self.fail(self.pos, "unexpected end of input in array"),
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Value, JsonError> {
        self.enter(depth)?;
        self.pos += 1;
        let mut entries: Vec<(String, Value)> = Vec::new();
        let mut index: Option<HashMap<String, usize>> = None;
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Value::Object(Object { entries }));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return match self.peek() {
                    None => self.fail(self.pos, "unexpected end of input in object"),
                    Some(_) => self.fail(self.pos, "expected an object key (a string)"),
                };
            }
            let key = self.string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return match self.peek() {
                    None => self.fail(self.pos, "unexpected end of input in object"),
                    Some(_) => self.fail(self.pos, "expected ':' after the object key"),
                };
            }
            self.pos += 1;
            self.skip_ws();
            let value = self.value(depth + 1)?;
            let existing = match &index {
                Some(index) => index.get(&key).copied(),
                None => entries.iter().position(|(k, _)| *k == key),
            };
            match existing {
                Some(i) => entries[i].1 = value,
                None => {
                    if let Some(index) = &mut index {
                        index.insert(key.clone(), entries.len());
                    }
                    entries.push((key, value));
                    if index.is_none() && entries.len() > OBJECT_INDEX_THRESHOLD {
                        index = Some(
                            entries
                                .iter()
                                .enumerate()
                                .map(|(i, (k, _))| (k.clone(), i))
                                .collect(),
                        );
                    }
                }
            }
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Value::Object(Object { entries }));
                }
                Some(_) => return self.fail(self.pos, "expected ',' or '}'"),
                None => return self.fail(self.pos, "unexpected end of input in object"),
            }
        }
    }

    /// The text of `input[from..to]`, which must be valid UTF-8.
    fn utf8(&self, from: usize, to: usize) -> Result<&'a str, JsonError> {
        let input: &'a [u8] = self.input;
        std::str::from_utf8(&input[from..to])
            .map_err(|e| self.error(from + e.valid_up_to(), "invalid UTF-8 in a string"))
    }

    /// Parses the string at the opening quote. Text between escapes is
    /// copied as whole segments, so a string without escapes costs one
    /// allocation.
    fn string(&mut self) -> Result<String, JsonError> {
        let open = self.pos;
        self.pos += 1;
        let mut segment = self.pos;
        let mut escaped: Option<String> = None;
        loop {
            let rest = &self.input[self.pos..];
            let Some(n) = rest
                .iter()
                .position(|&b| b == b'"' || b == b'\\' || b < 0x20)
            else {
                return self.fail(open, "unterminated string");
            };
            self.pos += n;
            match self.input[self.pos] {
                b'"' => {
                    let tail = self.utf8(segment, self.pos)?;
                    self.pos += 1;
                    return Ok(match escaped {
                        None => tail.to_owned(),
                        Some(mut s) => {
                            s.push_str(tail);
                            s
                        }
                    });
                }
                b'\\' => {
                    let out = escaped.get_or_insert_with(String::new);
                    out.push_str(self.utf8(segment, self.pos)?);
                    self.pos += 1;
                    self.escape(out)?;
                    segment = self.pos;
                }
                _ => return self.fail(self.pos, "raw control character in a string"),
            }
        }
    }

    /// Reads the escape after a backslash and appends what it stands for.
    fn escape(&mut self, out: &mut String) -> Result<(), JsonError> {
        let Some(e) = self.peek() else {
            return self.fail(self.pos, "unterminated string");
        };
        self.pos += 1;
        let c = match e {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let Some(first) = hex4_at(self.input, self.pos) else {
                    return self.fail(self.pos - 2, "invalid \\u escape");
                };
                self.pos += 4;
                self.unicode(first)
            }
            _ => return self.fail(self.pos - 2, format!("invalid escape \\{}", char::from(e))),
        };
        out.push(c);
        Ok(())
    }

    /// The character of a `\uXXXX` escape whose code unit is `first`,
    /// reading a following low-surrogate escape when `first` is a high
    /// one. An unpaired surrogate becomes U+FFFD and consumes nothing
    /// more, exactly as in Go's `decodeState.unquote`.
    fn unicode(&mut self, first: u32) -> char {
        const REPLACEMENT: char = '\u{fffd}';
        match first {
            0xd800..=0xdbff => {
                if self.input[self.pos..].starts_with(b"\\u") {
                    if let Some(second @ 0xdc00..=0xdfff) = hex4_at(self.input, self.pos + 2) {
                        self.pos += 6;
                        return char::from_u32(
                            0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00),
                        )
                        .unwrap_or(REPLACEMENT);
                    }
                }
                REPLACEMENT
            }
            0xdc00..=0xdfff => REPLACEMENT,
            _ => char::from_u32(first).unwrap_or(REPLACEMENT),
        }
    }

    fn number(&mut self) -> Result<Value, JsonError> {
        let input = self.input;
        let start = self.pos;
        let mut i = start;
        let negative = input.get(i) == Some(&b'-');
        if negative {
            i += 1;
        }
        let digits_start = i;
        match input.get(i) {
            Some(b'0') => {
                i += 1;
                if input.get(i).is_some_and(u8::is_ascii_digit) {
                    return self.fail(i, "leading zeros are not allowed in a number");
                }
            }
            Some(b'1'..=b'9') => {
                while input.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
            }
            _ => return self.fail(i, "expected a digit in a number"),
        }
        let int_end = i;
        let mut is_integer = true;
        if input.get(i) == Some(&b'.') {
            i += 1;
            if !input.get(i).is_some_and(u8::is_ascii_digit) {
                return self.fail(i, "expected a digit after the decimal point");
            }
            while input.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            is_integer = false;
        }
        if matches!(input.get(i), Some(b'e' | b'E')) {
            i += 1;
            if matches!(input.get(i), Some(b'+' | b'-')) {
                i += 1;
            }
            if !input.get(i).is_some_and(u8::is_ascii_digit) {
                return self.fail(i, "expected a digit in the exponent");
            }
            while input.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            is_integer = false;
        }
        self.pos = i;
        if is_integer {
            if let Some(n) = integer(&input[digits_start..int_end], negative) {
                return Ok(Value::Number(n));
            }
        }
        let token = std::str::from_utf8(&input[start..i])
            .map_err(|_| self.error(start, "invalid number"))?;
        let double: f64 = token
            .parse()
            .map_err(|_| self.error(start, "invalid number"))?;
        // A double that is exactly a float is the float; otherwise round the
        // token itself, not the double, to a float.
        let narrowed = double as f32;
        let single = if f64::from(narrowed) == double {
            narrowed
        } else {
            token.parse().unwrap_or(narrowed)
        };
        let text = self.options.float_text.then(|| token.into());
        Ok(Value::Number(Number::Float(Float {
            double,
            single,
            text,
        })))
    }
}

/// The integer with these decimal digits, `None` beyond the `i64` range.
fn integer(digits: &[u8], negative: bool) -> Option<Number> {
    let mut magnitude: u64 = 0;
    for &d in digits {
        magnitude = magnitude
            .checked_mul(10)?
            .checked_add(u64::from(d - b'0'))?;
    }
    if negative {
        if magnitude == 0 {
            return Some(Number::NegativeZero);
        }
        0i64.checked_sub_unsigned(magnitude).map(Number::Int)
    } else {
        i64::try_from(magnitude).ok().map(Number::Int)
    }
}

/// The value of the four hex digits at `at`.
fn hex4_at(input: &[u8], at: usize) -> Option<u32> {
    let digits = input.get(at..at.checked_add(4)?)?;
    digits.iter().try_fold(0u32, |acc, &b| {
        char::from(b).to_digit(16).map(|d| acc * 16 + d)
    })
}

/// A byte for an error message.
fn describe(b: u8) -> String {
    if b.is_ascii_graphic() {
        format!("character '{}'", char::from(b))
    } else {
        format!("byte 0x{b:02x}")
    }
}

/// An error reading a line-delimited JSON file.
#[derive(Debug)]
pub(crate) enum LinesError {
    /// The file could not be read.
    Io(io::Error),
    /// A line is not valid JSON.
    Json {
        /// The line number (from 1).
        line: u64,
        /// What is wrong with it.
        error: JsonError,
    },
}

impl fmt::Display for LinesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LinesError::Io(e) => write!(f, "read error: {e}"),
            LinesError::Json { line, error } => write!(f, "line {line}: {error}"),
        }
    }
}

impl std::error::Error for LinesError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            LinesError::Io(e) => Some(e),
            LinesError::Json { error, .. } => Some(error),
        }
    }
}

/// A streaming reader of line-delimited JSON: one value per line, parsed
/// from a reused byte buffer, so a file of any size costs one line of
/// memory. Blank lines (whitespace only) are skipped, as the Go and Java
/// drivers do. After an error the iterator can be asked for the next line
/// (a syntax error) or, for an I/O error, ends.
pub(crate) struct JsonLines<R> {
    reader: R,
    buf: Vec<u8>,
    line: u64,
    options: Options,
    failed: bool,
}

impl<R: BufRead> JsonLines<R> {
    /// Reads values from `reader` with default [`Options`].
    pub(crate) fn new(reader: R) -> JsonLines<R> {
        JsonLines::with_options(reader, Options::default())
    }

    /// Reads values from `reader`.
    pub(crate) fn with_options(reader: R, options: Options) -> JsonLines<R> {
        JsonLines {
            reader,
            buf: Vec::new(),
            line: 0,
            options,
            failed: false,
        }
    }

    /// The number of the line read last (from 1; 0 before the first).
    pub(crate) fn line(&self) -> u64 {
        self.line
    }
}

impl<R: BufRead> Iterator for JsonLines<R> {
    type Item = Result<Value, LinesError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed {
            return None;
        }
        loop {
            self.buf.clear();
            match self.reader.read_until(b'\n', &mut self.buf) {
                Ok(0) => return None,
                Ok(_) => {}
                Err(e) => {
                    self.failed = true;
                    return Some(Err(LinesError::Io(e)));
                }
            }
            self.line += 1;
            if self
                .buf
                .iter()
                .all(|&b| matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
            {
                continue;
            }
            return Some(
                parse_with(&self.buf, self.options).map_err(|error| LinesError::Json {
                    line: self.line,
                    error,
                }),
            );
        }
    }
}

#[cfg(test)]
mod tests;
