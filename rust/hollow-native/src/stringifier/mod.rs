// SPDX-License-Identifier: Apache-2.0

//! Inspect an object of any schema as [text](object) or [JSON](object_json).
//!
//! References expand in place, including every occurrence of shared records,
//! so the output can be much larger than the state. A reference to a type
//! omitted by a filter shows just the type and ordinal. Cycles, missing
//! ordinals and invalid roots are errors. These inspection formats are not
//! a replacement for Hollow blobs.
//!
//! ```
//! use hollow_native::{read::ReadState, stringifier};
//! # let blob = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/edge-dedup-snapshot-1.blob"));
//! # let state = ReadState::read_snapshot(&blob[..])?;
//! # let ordinal = state.object_type("Movie").unwrap().records().next().unwrap().ordinal();
//! let text = stringifier::object(&state, "Movie", ordinal)?;
//! let json = stringifier::object_json(&state, "Movie", ordinal)?;
//! assert!(text.starts_with("Movie("));
//! assert!(json.contains(r#""_type":"Movie""#));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::collections::HashSet;
use std::fmt::{self, Write};

use crate::read::{FieldValue, ListIter, ObjectState, Ordinal, ReadState, TypeState};
use crate::schema::MapSchema;

/// Failure to render an object or one of its references.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The requested root type is absent or is a collection.
    NotObject(String),
    /// The given type has no record at this ordinal.
    MissingRecord(String, Ordinal),
    /// A record is already on the path being expanded.
    Cycle(String, Ordinal),
    /// JSON has no numeric representation for infinity or NaN.
    NonFinite(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotObject(t) => write!(f, "no object type {t}"),
            Self::MissingRecord(t, o) => write!(f, "missing record {t}({o})"),
            Self::Cycle(t, o) => write!(f, "cyclic reference to {t}({o})"),
            Self::NonFinite(field) => write!(f, "non-finite number in JSON field {field}"),
        }
    }
}

impl std::error::Error for Error {}

/// Render `Type(ordinal){field:value, ...}` in schema order. Lists use
/// brackets, sets and maps use braces. Sets and maps are sorted by ordinal.
/// Bytes are signed, as in Java's `Arrays.toString(byte[])`.
pub fn object(state: &ReadState, type_name: &str, ordinal: Ordinal) -> Result<String, Error> {
    render(state, type_name, ordinal, false)
}

/// Render an object as compact JSON. Objects include `_type` and `_ordinal`
/// unless fields with those names take precedence. Lists and sets become
/// arrays, maps become arrays of `{"key":...,"value":...}` pairs, and byte
/// arrays contain signed integers. Sets and maps are sorted by ordinal.
/// Non-finite numbers return [`Error::NonFinite`].
pub fn object_json(state: &ReadState, type_name: &str, ordinal: Ordinal) -> Result<String, Error> {
    render(state, type_name, ordinal, true)
}

type Record<'a> = (&'a str, Ordinal);

enum Action<'a> {
    Visit(Record<'a>),
    Fields(&'a ObjectState, Ordinal, usize),
    Elements(&'a str, Elements<'a>),
    Entries(&'a MapSchema, std::vec::IntoIter<(Ordinal, Ordinal)>),
    Literal(&'static str),
    Close(Record<'a>, char),
}

enum Elements<'a> {
    List(ListIter<'a>),
    Set(std::vec::IntoIter<Ordinal>),
}

impl Elements<'_> {
    fn next(&mut self) -> Option<(Ordinal, bool)> {
        match self {
            Self::List(it) => Some((it.next()?, it.len() > 0)),
            Self::Set(it) => Some((it.next()?, !it.as_slice().is_empty())),
        }
    }
}

fn render(
    state: &ReadState,
    type_name: &str,
    ordinal: Ordinal,
    json: bool,
) -> Result<String, Error> {
    if state.object_type(type_name).is_none() {
        return Err(Error::NotObject(type_name.to_owned()));
    }
    let mut output = String::new();
    let mut active = HashSet::new();
    let mut stack = vec![Action::Visit((type_name, ordinal))];
    let comma = if json { "," } else { ", " };
    // Resume each parent after one child, keeping the stack proportional
    // to nesting depth. Only unordered collections need sorting buffers.
    // Shared children expand again wherever they are referenced.
    while let Some(action) = stack.pop() {
        let record @ (name, ord) = match action {
            Action::Visit(record) => record,
            Action::Literal(text) => {
                output.push_str(text);
                continue;
            }
            Action::Close(r, end) => {
                output.push(end);
                active.remove(&r);
                continue;
            }
            Action::Fields(t, ord, i) => {
                let fields = t.schema().fields();
                let field = &fields[i];
                let value = t.read_value(ord, i);
                if i + 1 < fields.len() {
                    stack.push(Action::Fields(t, ord, i + 1));
                    stack.push(Action::Literal(comma));
                }
                if json {
                    quote(&mut output, field.name().encode_utf16());
                } else {
                    output.push_str(field.name());
                }
                output.push(':');
                if let Some(FieldValue::Ref(child)) = value {
                    let target = field.field_type().referenced_type().unwrap();
                    stack.push(Action::Visit((target, child)));
                } else {
                    scalar(&mut output, value, field.name(), json)?;
                }
                continue;
            }
            Action::Elements(name, mut items) => {
                if let Some((child, more)) = items.next() {
                    if more {
                        stack.push(Action::Elements(name, items));
                        stack.push(Action::Literal(comma));
                    }
                    stack.push(Action::Visit((name, child)));
                }
                continue;
            }
            Action::Entries(schema, mut entries) => {
                if let Some((key, value)) = entries.next() {
                    if !entries.as_slice().is_empty() {
                        stack.push(Action::Entries(schema, entries));
                        stack.push(Action::Literal(comma));
                    }
                    if json {
                        output.push_str("{\"key\":");
                        stack.push(Action::Literal("}"));
                    }
                    stack.push(Action::Visit((schema.value_type(), value)));
                    stack.push(Action::Literal(if json { ",\"value\":" } else { ":" }));
                    stack.push(Action::Visit((schema.key_type(), key)));
                }
                continue;
            }
        };
        let Some(ty) = state.type_state(name) else {
            if json {
                output.push_str("{\"_type\":");
                quote(&mut output, name.encode_utf16());
                write!(output, ",\"_ordinal\":{ord}}}").unwrap();
            } else {
                write!(output, "{name}({ord})").unwrap();
            }
            continue;
        };
        if !ty.populated_ordinals().contains(ord) {
            return Err(Error::MissingRecord(name.to_owned(), ord));
        }
        if !active.insert(record) {
            return Err(Error::Cycle(name.to_owned(), ord));
        }
        match ty {
            TypeState::Object(t) => {
                let mut metadata = false;
                if json {
                    output.push('{');
                    if t.field_index("_type").is_none() {
                        output.push_str("\"_type\":");
                        quote(&mut output, name.encode_utf16());
                        metadata = true;
                    }
                    if t.field_index("_ordinal").is_none() {
                        if metadata {
                            output.push(',');
                        }
                        write!(output, "\"_ordinal\":{ord}").unwrap();
                        metadata = true;
                    }
                } else {
                    write!(output, "{name}({ord}){{").unwrap();
                }
                stack.push(Action::Close(record, '}'));
                if !t.schema().fields().is_empty() {
                    if metadata {
                        output.push(',');
                    }
                    stack.push(Action::Fields(t, ord, 0));
                }
            }
            TypeState::List(t) => {
                output.push('[');
                stack.push(Action::Close(record, ']'));
                let children = t.record(ord).unwrap().iter();
                stack.push(Action::Elements(
                    t.schema().element_type(),
                    Elements::List(children),
                ));
            }
            TypeState::Set(t) => {
                output.push(if json { '[' } else { '{' });
                stack.push(Action::Close(record, if json { ']' } else { '}' }));
                let mut children: Vec<_> = t.record(ord).unwrap().iter().collect();
                children.sort_unstable();
                stack.push(Action::Elements(
                    t.schema().element_type(),
                    Elements::Set(children.into_iter()),
                ));
            }
            TypeState::Map(t) => {
                output.push(if json { '[' } else { '{' });
                stack.push(Action::Close(record, if json { ']' } else { '}' }));
                let mut entries: Vec<_> = t.record(ord).unwrap().iter().collect();
                entries.sort_unstable();
                stack.push(Action::Entries(t.schema(), entries.into_iter()));
            }
        }
    }
    Ok(output)
}

fn scalar(
    out: &mut String,
    value: Option<FieldValue<'_>>,
    field: &str,
    json: bool,
) -> Result<(), Error> {
    let Some(value) = value else {
        out.push_str("null");
        return Ok(());
    };
    match value {
        FieldValue::Int(v) => write!(out, "{v}").unwrap(),
        FieldValue::Long(v) => write!(out, "{v}").unwrap(),
        FieldValue::Bool(v) => write!(out, "{v}").unwrap(),
        FieldValue::Float(v) if json && !v.is_finite() => {
            return Err(Error::NonFinite(field.to_owned()));
        }
        FieldValue::Double(v) if json && !v.is_finite() => {
            return Err(Error::NonFinite(field.to_owned()));
        }
        FieldValue::Float(v) => write!(out, "{v}").unwrap(),
        FieldValue::Double(v) => write!(out, "{v}").unwrap(),
        FieldValue::String(s) => quote(out, s.code_units()),
        FieldValue::Bytes(bytes) => {
            out.push('[');
            for (i, &b) in bytes.iter().enumerate() {
                if i > 0 {
                    out.push_str(if json { "," } else { ", " });
                }
                write!(out, "{}", b as i8).unwrap();
            }
            out.push(']');
        }
        FieldValue::Ref(_) => unreachable!("references are expanded by the caller"),
    }
    Ok(())
}

fn quote(out: &mut String, units: impl Iterator<Item = u16>) {
    out.push('"');
    for c in char::decode_utf16(units) {
        match c {
            Ok('"') => out.push_str("\\\""),
            Ok('\\') => out.push_str("\\\\"),
            Ok('\n') => out.push_str("\\n"),
            Ok('\r') => out.push_str("\\r"),
            Ok('\t') => out.push_str("\\t"),
            Ok(c) if c < ' ' => write!(out, "\\u{:04x}", c as u32).unwrap(),
            Ok(c) => out.push(c),
            Err(err) => write!(out, "\\u{:04x}", err.unpaired_surrogate()).unwrap(),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests;
