// SPDX-License-Identifier: Apache-2.0

use std::{error, fmt};

use crate::read::Ordinal;
use crate::schema::{Schema, SchemaError};

/// Why a Rust type's mapping is not valid (describing it), or why a record
/// cannot be read back into an owned value
/// ([`read_owned`](super::HollowType::read_owned)).
///
/// Describing happens once per model ([`Model::new`](super::Model::new),
/// [`WriteState::register`](crate::write::WriteState::register), the first
/// [`Writer::add`](crate::write::Writer::add) of a type): a mapping error is
/// a programming error in the model, found at startup.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The model refers to itself, directly or through other types, which
    /// Hollow does not support.
    CircularReference {
        /// The cycle, as `Type.field -> Type.field -> Type`.
        path: String,
    },
    /// Two types of the model map different schemas to one name.
    NameConflict {
        /// The name.
        type_name: String,
        /// The schema described first.
        first: Box<Schema>,
        /// The schema described second.
        second: Box<Schema>,
    },
    /// A field option does not apply to the field's type, such as
    /// `type_name` on an inline field or `hash_key` on a list.
    InvalidOption {
        /// The object type that holds the field.
        type_name: String,
        /// The field's Hollow name.
        field: String,
        /// What is wrong.
        reason: &'static str,
    },
    /// A primary key or hash key path does not lead to a field.
    InvalidKeyPath {
        /// The type the path starts from.
        type_name: String,
        /// The path.
        path: String,
        /// What is wrong, such as `"no field code in Country"`.
        reason: String,
    },
    /// A name or a schema is not one Hollow can represent (an empty or
    /// too long name, two fields with one name).
    InvalidSchema(SchemaError),
    /// A type's shard count is pinned twice with different counts, or is
    /// not a positive power of two.
    ShardConflict {
        /// The type's name.
        type_name: String,
        /// The first count.
        first: u32,
        /// The second count (equal to `first` for a count that is not a
        /// power of two).
        second: u32,
    },
    /// A null where the Rust type has no null: a field that is not an
    /// `Option`.
    Null,
    /// A stored value does not fit the Rust type, such as an `int` of
    /// `70000` read into a `u16`, or a `long` beyond `SystemTime`.
    OutOfRange {
        /// The stored value.
        value: i64,
    },
    /// An enum's `_name` names no variant.
    UnknownEnumName {
        /// The name.
        name: String,
    },
    /// A reference or element names an ordinal that holds no record.
    MissingRecord {
        /// The referenced type.
        type_name: String,
        /// The ordinal.
        ordinal: Ordinal,
    },
    /// An error reading back one field, with where it was found.
    Field {
        /// The object type.
        type_name: String,
        /// The field's Hollow name.
        field: String,
        /// The error.
        source: Box<Error>,
    },
}

impl Error {
    /// Wraps the error with the field it was found in: what generated
    /// `read_owned` code does for each field, so that the error names the
    /// path to the value.
    pub fn in_field(self, type_name: &str, field: &str) -> Error {
        Error::Field {
            type_name: type_name.to_owned(),
            field: field.to_owned(),
            source: Box::new(self),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::CircularReference { path } => write!(
                f,
                "circular reference {path}: Hollow does not support circular references"
            ),
            Error::NameConflict {
                type_name,
                first,
                second,
            } => write!(
                f,
                "type name {type_name} is used for two different schemas:\n{first}\nand\n{second}"
            ),
            Error::InvalidOption {
                type_name,
                field,
                reason,
            } => write!(f, "field {type_name}.{field}: {reason}"),
            Error::InvalidKeyPath {
                type_name,
                path,
                reason,
            } => write!(f, "key path {path} of {type_name}: {reason}"),
            Error::InvalidSchema(err) => fmt::Display::fmt(err, f),
            Error::ShardConflict {
                type_name,
                first,
                second,
            } if first == second => write!(
                f,
                "type {type_name}: shard count {first} is not a positive power of two"
            ),
            Error::ShardConflict {
                type_name,
                first,
                second,
            } => write!(
                f,
                "type {type_name} is pinned to {first} shards and to {second}"
            ),
            Error::Null => f.write_str("null where the Rust type has no null"),
            Error::OutOfRange { value } => {
                write!(f, "stored value {value} does not fit the Rust type")
            }
            Error::UnknownEnumName { name } => write!(f, "no variant is named {name:?}"),
            Error::MissingRecord { type_name, ordinal } => {
                write!(f, "no record of {type_name} at ordinal {ordinal}")
            }
            Error::Field {
                type_name,
                field,
                source,
            } => write!(f, "{type_name}.{field}: {source}"),
        }
    }
}

impl error::Error for Error {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Error::InvalidSchema(err) => Some(err),
            Error::Field { source, .. } => Some(&**source),
            _ => None,
        }
    }
}

impl From<SchemaError> for Error {
    fn from(err: SchemaError) -> Error {
        Error::InvalidSchema(err)
    }
}
