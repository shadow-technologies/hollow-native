// SPDX-License-Identifier: Apache-2.0

use std::{error, fmt};

use crate::read::Ordinal;
use crate::schema::{FieldType, SchemaKind};

/// Why an index could not be built or updated, or why a key cannot be
/// looked up ([`UniqueKeyIndex::check_key`](super::UniqueKeyIndex::check_key)).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The state holds no type of that name (it is not in the data model,
    /// or a filter left it out).
    NoSuchType {
        /// The type's name.
        type_name: String,
    },
    /// The type is not an object type: only object types are indexed.
    NotAnObjectType {
        /// The type's name.
        type_name: String,
        /// The type's kind.
        kind: SchemaKind,
    },
    /// The type's schema declares no primary key.
    NoPrimaryKey {
        /// The type's name.
        type_name: String,
    },
    /// No field path was given (for a hash index, no match path).
    NoFieldPaths,
    /// A field path does not lead to a field from the indexed type.
    InvalidFieldPath {
        /// The indexed type's name.
        type_name: String,
        /// The path, as given.
        path: String,
        /// What is wrong, such as `"no field actor in Movie"`.
        reason: String,
    },
    /// A record's key path crosses a null reference, so the record has no
    /// key a unique key index can hold. Java's `HollowPrimaryKeyIndex`
    /// throws a `NullPointerException` in the same case. (A null field at
    /// the end of a path is indexed under the value Hollow reads it as.)
    NullKeyField {
        /// The indexed type's name.
        type_name: String,
        /// The key path, as given.
        path: String,
        /// The record's ordinal.
        ordinal: Ordinal,
    },
    /// A hash index would hold more matches than it can count (2^32 - 1),
    /// which Java's cannot either.
    TooManyMatches {
        /// The indexed type's name.
        type_name: String,
    },
    /// A key has the wrong number of values.
    KeyLength {
        /// The number of key fields.
        expected: usize,
        /// The number of values given.
        found: usize,
    },
    /// A key value does not convert to its field's type (see
    /// [`KeyValue`](crate::read::KeyValue)).
    KeyValueType {
        /// The position of the value in the key.
        position: usize,
        /// The type of the key field.
        field_type: FieldType,
    },
    /// A key value is null for a field whose null cannot be looked up (any
    /// type but `boolean` and `string`, as in Java).
    NullKeyValue {
        /// The position of the value in the key.
        position: usize,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NoSuchType { type_name } => write!(f, "no type {type_name} in the state"),
            Error::NotAnObjectType { type_name, kind } => {
                write!(f, "{type_name} is a {kind} type, not an object type")
            }
            Error::NoPrimaryKey { type_name } => {
                write!(f, "type {type_name} declares no primary key")
            }
            Error::NoFieldPaths => f.write_str("an index needs at least one field path"),
            Error::InvalidFieldPath {
                type_name,
                path,
                reason,
            } => write!(f, "field path {path} of {type_name}: {reason}"),
            Error::NullKeyField {
                type_name,
                path,
                ordinal,
            } => write!(
                f,
                "the key path {path} of {type_name} record {ordinal} crosses a null reference"
            ),
            Error::TooManyMatches { type_name } => {
                write!(f, "a hash index on {type_name} would hold too many matches")
            }
            Error::KeyLength { expected, found } => {
                write!(f, "key has {found} values, the index has {expected} fields")
            }
            Error::KeyValueType {
                position,
                field_type,
            } => write!(
                f,
                "key value {position} cannot be compared with a field of type {field_type}"
            ),
            Error::NullKeyValue { position } => {
                write!(f, "key value {position} is null, which cannot be looked up")
            }
        }
    }
}

impl error::Error for Error {}
