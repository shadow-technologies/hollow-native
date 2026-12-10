// SPDX-License-Identifier: Apache-2.0

//! The binary form of schemas inside blobs (Java's `HollowSchema.writeTo`
//! and `HollowSchema.readFrom`).
//!
//! A schema starts with a type id byte, then its name in modified UTF-8:
//!
//! | id | kind | then |
//! |----|------|------|
//! | 0 | object | `u16` field count, then per field: name, type name (`"INT"` ... `"REFERENCE"`), and for a reference the referenced type |
//! | 6 | object with primary key | the key paths (varint count, then strings), then as 0 |
//! | 2 | list | element type |
//! | 1 | set | element type |
//! | 4 | set with hash key | element type, then the key paths |
//! | 3 | map | key type, value type |
//! | 5 | map with hash key | key type, value type, then the key paths |

use std::io::{self, Read, Write};

use super::{Field, FieldType, ListSchema, MapSchema, ObjectSchema, Schema, SetSchema};
use crate::blob::DecodeError;
use crate::encoding::{BlobInput, BlobOutput};

const OBJECT: u8 = 0;
const SET: u8 = 1;
const LIST: u8 = 2;
const MAP: u8 = 3;
const SET_WITH_HASH_KEY: u8 = 4;
const MAP_WITH_HASH_KEY: u8 = 5;
const OBJECT_WITH_PRIMARY_KEY: u8 = 6;

/// How many items of a list whose length comes from the data are allocated
/// for before they are read.
const EAGER_ITEMS: usize = 64;

impl Schema {
    /// Reads a schema in its binary form, as blobs hold it (Java's
    /// `HollowSchema.readFrom`).
    ///
    /// The reader is read through a buffer, so bytes after the schema may
    /// be consumed too: give it exactly the schema's bytes, or a reader you
    /// do not read further.
    ///
    /// ```
    /// use hollow_native::schema::{Schema, SetSchema};
    ///
    /// let set = Schema::from(SetSchema::new("ActorSet", "Actor", &["actorId"])?);
    /// let mut bytes = Vec::new();
    /// set.write_binary(&mut bytes)?;
    /// assert_eq!(bytes[0], 4, "the type id of a set with a hash key");
    /// assert_eq!(Schema::read_binary(&bytes[..])?, set);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn read_binary<R: Read>(reader: R) -> Result<Schema, DecodeError> {
        Schema::decode(&mut BlobInput::new(reader))
    }

    /// Writes the schema in its binary form (Java's `HollowSchema.writeTo`).
    pub fn write_binary<W: Write>(&self, writer: W) -> io::Result<()> {
        let mut out = BlobOutput::new(writer);
        self.encode(&mut out)?;
        out.finish().map(drop)
    }

    /// Reads a schema from blob data.
    pub(crate) fn decode<R: Read>(input: &mut BlobInput<R>) -> Result<Schema, DecodeError> {
        let id = input.read_u8()?;
        let name = input.read_utf()?;
        let schema = match id {
            OBJECT | OBJECT_WITH_PRIMARY_KEY => {
                let primary_key = if id == OBJECT_WITH_PRIMARY_KEY {
                    read_paths(input)?
                } else {
                    Vec::new()
                };
                // Java reads the count as a signed short; validation refuses
                // what Java would fail on.
                let count = usize::from(input.read_u16()?);
                let mut fields = Vec::with_capacity(count.min(EAGER_ITEMS));
                for _ in 0..count {
                    let field_name = input.read_utf()?;
                    let field_type = read_field_type(input)?;
                    fields.push(Field::new(field_name, field_type));
                }
                Schema::from(ObjectSchema::from_parts(name, fields, primary_key)?)
            }
            LIST => Schema::from(ListSchema::new(name, input.read_utf()?)?),
            SET | SET_WITH_HASH_KEY => {
                let element = input.read_utf()?;
                let hash_key = if id == SET_WITH_HASH_KEY {
                    read_paths(input)?
                } else {
                    Vec::new()
                };
                Schema::from(SetSchema::from_parts(name, element, hash_key)?)
            }
            MAP | MAP_WITH_HASH_KEY => {
                let key = input.read_utf()?;
                let value = input.read_utf()?;
                let hash_key = if id == MAP_WITH_HASH_KEY {
                    read_paths(input)?
                } else {
                    Vec::new()
                };
                Schema::from(MapSchema::from_parts(name, key, value, hash_key)?)
            }
            _ => return Err(DecodeError::Corrupt("unknown schema type id")),
        };
        Ok(schema)
    }

    /// Writes the schema to blob data.
    pub(crate) fn encode<W: Write>(&self, out: &mut BlobOutput<W>) -> io::Result<()> {
        match self {
            Schema::Object(s) => {
                let has_key = s.primary_key().is_some();
                out.write_u8(if has_key {
                    OBJECT_WITH_PRIMARY_KEY
                } else {
                    OBJECT
                })?;
                out.write_utf(s.name())?;
                if has_key {
                    write_paths(out, &s.primary_key)?;
                }
                // Validation keeps the count at most i16::MAX.
                out.write_u16(s.fields().len() as u16)?;
                for field in s.fields() {
                    out.write_utf(field.name())?;
                    out.write_utf(field.field_type().java_name())?;
                    if let FieldType::Reference(target) = field.field_type() {
                        out.write_utf(target)?;
                    }
                }
            }
            Schema::List(s) => {
                out.write_u8(LIST)?;
                out.write_utf(s.name())?;
                out.write_utf(s.element_type())?;
            }
            Schema::Set(s) => {
                let has_key = s.hash_key().is_some();
                out.write_u8(if has_key { SET_WITH_HASH_KEY } else { SET })?;
                out.write_utf(s.name())?;
                out.write_utf(s.element_type())?;
                if has_key {
                    write_paths(out, &s.hash_key)?;
                }
            }
            Schema::Map(s) => {
                let has_key = s.hash_key().is_some();
                out.write_u8(if has_key { MAP_WITH_HASH_KEY } else { MAP })?;
                out.write_utf(s.name())?;
                out.write_utf(s.key_type())?;
                out.write_utf(s.value_type())?;
                if has_key {
                    write_paths(out, &s.hash_key)?;
                }
            }
        }
        Ok(())
    }
}

fn read_field_type<R: Read>(input: &mut BlobInput<R>) -> Result<FieldType, DecodeError> {
    Ok(match input.read_utf()?.as_str() {
        "INT" => FieldType::Int,
        "LONG" => FieldType::Long,
        "BOOLEAN" => FieldType::Boolean,
        "FLOAT" => FieldType::Float,
        "DOUBLE" => FieldType::Double,
        "STRING" => FieldType::String,
        "BYTES" => FieldType::Bytes,
        "REFERENCE" => FieldType::Reference(input.read_utf()?),
        _ => return Err(DecodeError::Corrupt("unknown field type")),
    })
}

/// Reads key field paths: a varint count, then each path.
fn read_paths<R: Read>(input: &mut BlobInput<R>) -> Result<Vec<String>, DecodeError> {
    let count = input.read_count("negative key path count")?;
    let mut paths = Vec::with_capacity(count.min(EAGER_ITEMS));
    for _ in 0..count {
        paths.push(input.read_utf()?);
    }
    Ok(paths)
}

fn write_paths<W: Write>(out: &mut BlobOutput<W>, paths: &[String]) -> io::Result<()> {
    let count = i32::try_from(paths.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "too many key field paths"))?;
    out.write_vint(count)?;
    paths.iter().try_for_each(|path| out.write_utf(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{SchemaError, generator};
    use crate::test_util::{Rng, flip_bit, proper_prefixes};

    fn encode(schema: &Schema) -> Vec<u8> {
        let mut bytes = Vec::new();
        schema
            .write_binary(&mut bytes)
            .expect("writing to a vector");
        bytes
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The bytes Java's HollowSchema.writeTo writes for an object with a
    /// primary key.
    #[test]
    fn object_layout_matches_java() {
        let movie = Schema::parse(
            "Movie @PrimaryKey(id) { long id; string title; int rating; Person director; }",
        )
        .unwrap();
        assert_eq!(
            hex(&encode(&movie)),
            "0600054d6f766965010002696400040002696400044c4f4e4700057469746c650006535452494e47\
             0006726174696e670003494e5400086469726563746f7200095245464552454e43450006506572736f6e"
        );
    }

    #[test]
    fn collection_layouts() {
        let cases = [
            ("L List<E>;", "0200014c000145"),
            ("S Set<E>;", "01000153000145"),
            ("S Set<E> @HashKey(a, b);", "0400015300014502000161000162"),
            ("M Map<K,V>;", "0300014d00014b000156"),
            ("M Map<K,V> @HashKey(k);", "0500014d00014b0001560100016b"),
        ];
        for (text, want) in cases {
            let schema = Schema::parse(text).unwrap();
            let bytes = encode(&schema);
            assert_eq!(hex(&bytes), want, "{text}");
            assert_eq!(Schema::read_binary(&bytes[..]).unwrap(), schema);
        }
    }

    #[test]
    fn generated_schemas_round_trip_through_binary() {
        let mut rng = Rng::new(3);
        for _ in 0..2000 {
            let schema = generator::schema(&mut rng);
            let bytes = encode(&schema);
            let back = Schema::read_binary(&bytes[..]).unwrap();
            assert_eq!(back, schema);
            assert_eq!(encode(&back), bytes);
        }
    }

    /// Several schemas share one input, as in a blob header: each decode
    /// leaves the input at the start of the next.
    #[test]
    fn decoding_consumes_exactly_one_schema() {
        let mut rng = Rng::new(4);
        let model = generator::data_model(&mut rng, 50);
        let mut out = BlobOutput::new(Vec::new());
        for schema in &model {
            schema.encode(&mut out).unwrap();
        }
        out.write_u8(0xee).unwrap();
        let bytes = out.finish().unwrap();
        let mut input = BlobInput::with_buffer_size(&bytes[..], 16);
        for schema in &model {
            assert_eq!(&Schema::decode(&mut input).unwrap(), schema);
        }
        assert_eq!(input.read_u8().unwrap(), 0xee);
    }

    /// Every truncation is an error, and damaged bytes give an error or a
    /// valid schema, never a panic.
    #[test]
    fn damaged_encodings_are_refused_or_valid() {
        let mut rng = Rng::new(5);
        for _ in 0..300 {
            let bytes = encode(&generator::schema(&mut rng));
            for prefix in proper_prefixes(&bytes) {
                assert!(
                    matches!(Schema::read_binary(prefix), Err(DecodeError::UnexpectedEof)),
                    "prefix of {} bytes",
                    prefix.len()
                );
            }
            for bit in 0..bytes.len() * 8 {
                if let Ok(schema) = Schema::read_binary(&flip_bit(&bytes, bit)[..]) {
                    let again = encode(&schema);
                    assert_eq!(Schema::read_binary(&again[..]).unwrap(), schema);
                }
            }
        }
    }

    #[test]
    fn malformed_encodings_say_why() {
        let corrupt = |bytes: &[u8]| match Schema::read_binary(bytes) {
            Err(DecodeError::Corrupt(what)) => what,
            other => panic!("{bytes:x?}: {other:?}"),
        };
        assert_eq!(corrupt(b"\x07\x00\x01A"), "unknown schema type id");
        assert_eq!(
            corrupt(b"\x00\x00\x01A\x00\x01\x00\x01f\x00\x03INX"),
            "unknown field type"
        );
        assert_eq!(
            corrupt(b"\x06\x00\x01A\x8f\xff\xff\xff\x7f"),
            "negative key path count"
        );
        assert!(matches!(
            Schema::read_binary(&b"\x02\x00\x00\x00\x01E"[..]),
            Err(DecodeError::InvalidSchema(SchemaError::EmptyName))
        ));
        assert!(matches!(
            Schema::read_binary(
                &b"\x00\x00\x01A\x00\x02\x00\x01f\x00\x03INT\x00\x01f\x00\x04LONG"[..]
            ),
            Err(DecodeError::InvalidSchema(
                SchemaError::DuplicateField { .. }
            ))
        ));
        // A field count Java reads as negative.
        let mut bytes = b"\x00\x00\x01A\x80\x00".to_vec();
        for i in 0..0x8000 {
            let name = format!("f{i}");
            bytes.extend_from_slice(&(name.len() as u16).to_be_bytes());
            bytes.extend_from_slice(name.as_bytes());
            bytes.extend_from_slice(b"\x00\x03INT");
        }
        assert!(matches!(
            Schema::read_binary(&bytes[..]),
            Err(DecodeError::InvalidSchema(SchemaError::TooManyFields {
                count: 0x8000,
                ..
            }))
        ));
    }

    /// A count of key paths far beyond the data fails at the end of the
    /// data, without allocating for the count first.
    #[test]
    fn huge_counts_fail_at_end_of_data() {
        let bytes = b"\x04\x00\x01S\x00\x01E\x87\xff\xff\xff\x7f\x00\x01a";
        assert!(matches!(
            Schema::read_binary(&bytes[..]),
            Err(DecodeError::UnexpectedEof)
        ));
    }
}
