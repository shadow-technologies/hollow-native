// SPDX-License-Identifier: Apache-2.0

//! Adding a scenario's records to a write state: each record is a JSON value
//! typed by the schema (`parity/README.md`, "A scenario is JSON") and is
//! added with every record it references, depth first, through the
//! low-level writer, the way Java's driver (`Ingest.java`) adds them with
//! write records and Go's (`produce.go`, `ingester`) with object records.
//!
//! The order matters for the ordinals, not for the data: fields are visited
//! in schema order, a referenced record is added before the record that
//! refers to it, list and set elements in array order, and map entries key
//! first. This is Java's order, so that the ordinals, and with them the
//! sizes of the blobs, are Java's.

use std::collections::HashMap;
use std::error::Error;
use std::fmt;

use hollow_native::read::Ordinal;
use hollow_native::schema::{FieldType, Schema};
use hollow_native::write::{self, ListType, MapType, ObjectType, SetType, WriteState, Writer};

use crate::json::Value;
use crate::scenario::{double_value, float_value};

/// A record that does not fit its type, or a write that failed.
#[derive(Debug)]
pub(crate) enum IngestError {
    /// The JSON value does not fit the schema.
    Data(String),
    /// The write state refused the record.
    Write(write::Error),
}

impl fmt::Display for IngestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IngestError::Data(why) => f.write_str(why),
            IngestError::Write(err) => fmt::Display::fmt(err, f),
        }
    }
}

impl Error for IngestError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            IngestError::Data(_) => None,
            IngestError::Write(err) => Some(err),
        }
    }
}

impl From<write::Error> for IngestError {
    fn from(err: write::Error) -> IngestError {
        IngestError::Write(err)
    }
}

fn data(why: impl Into<String>) -> IngestError {
    IngestError::Data(why.into())
}

/// A field of an object type, resolved once.
struct FieldPlan {
    name: String,
    field_type: FieldType,
    /// The index of the referenced type, for a reference.
    target: Option<usize>,
}

/// A type of the data model, resolved once: its handle and what its
/// records refer to, by index.
enum TypePlan {
    Object(ObjectType, Vec<FieldPlan>),
    List(ListType, usize),
    Set(SetType, usize),
    Map(MapType, usize, usize),
}

/// The data model resolved against a write state: adding a record looks
/// nothing up by name below its top-level type.
pub(crate) struct Ingest {
    types: Vec<TypePlan>,
    names: Vec<String>,
    by_name: HashMap<String, usize>,
}

impl Ingest {
    /// Resolves `schemas`, every one registered in `state`.
    pub(crate) fn new(state: &WriteState, schemas: &[Schema]) -> Result<Ingest, IngestError> {
        let by_name: HashMap<String, usize> = schemas
            .iter()
            .enumerate()
            .map(|(i, s)| (s.name().to_owned(), i))
            .collect();
        let index = |name: &str| {
            by_name
                .get(name)
                .copied()
                .ok_or_else(|| data(format!("unknown type {name}")))
        };
        let mut types = Vec::with_capacity(schemas.len());
        for s in schemas {
            types.push(match s {
                Schema::Object(o) => {
                    let mut fields = Vec::with_capacity(o.fields().len());
                    for f in o.fields() {
                        fields.push(FieldPlan {
                            name: f.name().to_owned(),
                            field_type: f.field_type().clone(),
                            target: f.field_type().referenced_type().map(index).transpose()?,
                        });
                    }
                    TypePlan::Object(state.object_type(o.name())?, fields)
                }
                Schema::List(l) => {
                    TypePlan::List(state.list_type(l.name())?, index(l.element_type())?)
                }
                Schema::Set(st) => {
                    TypePlan::Set(state.set_type(st.name())?, index(st.element_type())?)
                }
                Schema::Map(m) => TypePlan::Map(
                    state.map_type(m.name())?,
                    index(m.key_type())?,
                    index(m.value_type())?,
                ),
            });
        }
        Ok(Ingest {
            types,
            names: schemas.iter().map(|s| s.name().to_owned()).collect(),
            by_name,
        })
    }

    /// Adds a top-level record of the type `type_name`.
    pub(crate) fn add_record(
        &self,
        writer: &mut Writer<'_>,
        scratch: &mut Scratch,
        type_name: &str,
        value: &Value,
    ) -> Result<Ordinal, IngestError> {
        let index = *self
            .by_name
            .get(type_name)
            .ok_or_else(|| data(format!("unknown type {type_name}")))?;
        self.add(writer, scratch, index, value)
    }

    fn add(
        &self,
        writer: &mut Writer<'_>,
        scratch: &mut Scratch,
        index: usize,
        value: &Value,
    ) -> Result<Ordinal, IngestError> {
        let name = &self.names[index];
        match &self.types[index] {
            TypePlan::Object(ty, fields) => {
                let Value::Object(members) = value else {
                    return Err(data(format!("{name}: expected JSON object")));
                };
                let mut record = writer.object(ty);
                for (position, field) in fields.iter().enumerate() {
                    let Some(v) = members.get(&field.name).filter(|v| !v.is_null()) else {
                        continue;
                    };
                    let set = |why: &str| data(format!("{name}.{}: {why}", field.name));
                    match &field.field_type {
                        FieldType::Reference(_) => {
                            let target = field.target.unwrap_or(index);
                            let ordinal = self.add(record.writer(), scratch, target, v)?;
                            record.set_ref(position, ordinal);
                        }
                        FieldType::Int => {
                            let n = v
                                .as_number()
                                .and_then(|n| n.as_i64())
                                .and_then(|n| i32::try_from(n).ok())
                                .ok_or_else(|| set("expected an int"))?;
                            record.set_int(position, n);
                        }
                        FieldType::Long => {
                            let n = v
                                .as_number()
                                .and_then(|n| n.as_i64())
                                .ok_or_else(|| set("expected a long"))?;
                            record.set_long(position, n);
                        }
                        FieldType::Float => {
                            let f = float_value(v).ok_or_else(|| set("expected a float"))?;
                            record.set_float(position, f);
                        }
                        FieldType::Double => {
                            let d = double_value(v).ok_or_else(|| set("expected a double"))?;
                            record.set_double(position, d);
                        }
                        FieldType::Boolean => {
                            let b = v.as_bool().ok_or_else(|| set("expected a boolean"))?;
                            record.set_bool(position, b);
                        }
                        FieldType::String => {
                            let s = v.as_str().ok_or_else(|| set("expected a string"))?;
                            record.set_str(position, s);
                        }
                        FieldType::Bytes => {
                            let hex = v.as_str().ok_or_else(|| set("expected a hex string"))?;
                            let bytes = &mut scratch.bytes;
                            unhex(hex, bytes).ok_or_else(|| set("expected a hex string"))?;
                            record.set_bytes(position, bytes);
                        }
                    }
                }
                Ok(record.add()?)
            }
            TypePlan::List(_, element) | TypePlan::Set(_, element) => {
                let Value::Array(elements) = value else {
                    return Err(data(format!("{name}: expected JSON array")));
                };
                let mut ordinals = scratch.take_ordinals();
                let result = elements
                    .iter()
                    .try_for_each(|e| {
                        ordinals.push(self.add(writer, scratch, *element, e)?);
                        Ok::<(), IngestError>(())
                    })
                    .and_then(|()| {
                        Ok(match &self.types[index] {
                            TypePlan::List(ty, _) => writer.add_list(ty, &ordinals)?,
                            TypePlan::Set(ty, _) => writer.add_set(ty, &ordinals)?,
                            _ => unreachable!("a list or set"),
                        })
                    });
                scratch.ordinals.push(ordinals);
                result
            }
            TypePlan::Map(ty, key, val) => {
                let Value::Array(pairs) = value else {
                    return Err(data(format!("{name}: expected JSON array of pairs")));
                };
                let mut entries = scratch.take_entries();
                let result = pairs
                    .iter()
                    .try_for_each(|pair| {
                        let kv = pair
                            .as_array()
                            .filter(|kv| kv.len() == 2)
                            .ok_or_else(|| data(format!("{name}: expected [key, value] pair")))?;
                        let k = self.add(writer, scratch, *key, &kv[0])?;
                        let v = self.add(writer, scratch, *val, &kv[1])?;
                        entries.push((k, v));
                        Ok::<(), IngestError>(())
                    })
                    .and_then(|()| Ok(writer.add_map(ty, &entries)?));
                scratch.entries.push(entries);
                result
            }
        }
    }
}

/// Buffers reused across records: collections nest, so each level of a
/// nested value takes its own ordinal buffer.
#[derive(Default)]
pub(crate) struct Scratch {
    ordinals: Vec<Vec<Ordinal>>,
    entries: Vec<Vec<(Ordinal, Ordinal)>>,
    bytes: Vec<u8>,
}

impl Scratch {
    fn take_ordinals(&mut self) -> Vec<Ordinal> {
        let mut v = self.ordinals.pop().unwrap_or_default();
        v.clear();
        v
    }

    fn take_entries(&mut self) -> Vec<(Ordinal, Ordinal)> {
        let mut v = self.entries.pop().unwrap_or_default();
        v.clear();
        v
    }
}

/// Decodes a hex string into `out`, as Go's `hex.DecodeString` (an odd
/// length or a non-hex digit is an error).
pub(crate) fn unhex(hex: &str, out: &mut Vec<u8>) -> Option<()> {
    out.clear();
    let digits = hex.as_bytes();
    if digits.len() % 2 != 0 {
        return None;
    }
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    for pair in digits.chunks_exact(2) {
        out.push(digit(pair[0])? << 4 | digit(pair[1])?);
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_is_strict() {
        let mut out = Vec::new();
        assert_eq!(unhex("00ff7A", &mut out), Some(()));
        assert_eq!(out, [0, 255, 0x7a]);
        assert_eq!(unhex("abc", &mut out), None);
        assert_eq!(unhex("zz", &mut out), None);
        assert_eq!(unhex("", &mut out), Some(()));
        assert!(out.is_empty());
    }
}
