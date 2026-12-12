// SPDX-License-Identifier: Apache-2.0

use std::{error, fmt, io};

use super::Ordinal;
use crate::model;
use crate::schema::{FieldType, Schema, SchemaKind};

/// Why a record could not be added, a type registered, a blob written or a
/// cycle-level operation done on a [`WriteState`](super::WriteState).
///
/// An add that fails changes nothing of the record it was adding; records it
/// referenced and that were added before the failure stay added, as in Java
/// and Go (they are removed by the next cycle unless added again).
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// No type of that name is registered.
    UnknownType {
        /// The type's name.
        type_name: String,
    },
    /// The type is of another kind than the operation needs, such as a list
    /// type given where a set type is expected.
    WrongKind {
        /// The type's name.
        type_name: String,
        /// The kind the operation needs.
        expected: SchemaKind,
        /// The type's kind.
        found: SchemaKind,
    },
    /// A field position is not a position of the object type's schema.
    NoSuchField {
        /// The type's name.
        type_name: String,
        /// The position given.
        position: usize,
    },
    /// A field was set with a value of another type than the field's, such
    /// as [`RecordBuilder::set_int`](super::RecordBuilder::set_int) on a
    /// `long` field.
    WrongFieldType {
        /// The type's name.
        type_name: String,
        /// The field's name.
        field: String,
        /// The type of value set, in the schema language (`int`, `string`,
        /// `reference`, ...).
        given: &'static str,
        /// The field's type.
        found: FieldType,
    },
    /// A reference or an element is an ordinal no record can have: Hollow's
    /// ordinals are below 2^29.
    OrdinalOutOfRange {
        /// The type whose record was being added.
        type_name: String,
        /// The ordinal given.
        ordinal: Ordinal,
    },
    /// The type holds as many records as Hollow's ordinals can number
    /// (2^29) and a new one was added. Nothing was stored. Java's
    /// partitioned ordinal map, which lifts the limit, is not ported.
    TooManyRecords {
        /// The type's name.
        type_name: String,
    },
    /// A record's encoding passed 4 GiB (a string or bytes field that
    /// large): the record was not added.
    RecordTooLarge {
        /// The type's name.
        type_name: String,
    },
    /// A type is already registered under the name with a different schema.
    SchemaConflict {
        /// The type's name.
        type_name: String,
        /// The schema registered.
        registered: Box<Schema>,
        /// The schema given.
        given: Box<Schema>,
    },
    /// A shard count is not a positive power of two, or differs from the
    /// count the type was registered with.
    ShardCount {
        /// The type's name.
        type_name: String,
        /// The shard count given.
        shards: u32,
        /// The count registered, when it differs.
        registered: Option<u32>,
    },
    /// Records were added, or carried over, after the cycle's first blob
    /// was written: the state is closed to records until
    /// [`prepare_for_next_cycle`](super::WriteState::prepare_for_next_cycle)
    /// or [`reset_to_last_prepare_for_next_cycle`](super::WriteState::reset_to_last_prepare_for_next_cycle)
    /// (Java's `IllegalStateException`, Go's `ErrNotAcceptingRecords`).
    /// Nothing was stored.
    CycleWritten,
    /// A value the object mapper does not store, because Hollow would read
    /// back something else (see the [`model`](crate::model) documentation,
    /// "Values that are refused").
    Value {
        /// The type whose record was being added.
        type_name: String,
        /// The field, or `element`, `key` or `value` for a collection.
        field: String,
        /// Why, such as `"i32::MIN is Hollow's null"`.
        reason: &'static str,
    },
    /// A Rust type's mapping is not valid (see [`model::Error`]): the first
    /// [`Writer::add`](super::Writer::add) of the type, or
    /// [`WriteState::register`](super::WriteState::register), describes it.
    Mapping(model::Error),
    /// The hash key of a set or map type names a field path that does not
    /// lead to a value of the element (key) type: a field it lacks, a field
    /// that is not a reference followed by more of the path, or a reference
    /// that cannot be expanded. Java fails the write the same way; a path
    /// through a type that is not registered falls back to hashing ordinals
    /// instead, as in Java. Reported by the writes of blobs.
    InvalidHashKey {
        /// The set or map type.
        type_name: String,
        /// What is wrong with the path.
        reason: String,
    },
    /// A key-based mutation names a type that declares no primary key.
    NoPrimaryKey {
        /// The type's name.
        type_name: String,
    },
    /// A key given to [`Mutations::delete_key`](super::Mutations::delete_key)
    /// does not fit the type's primary key: the wrong number of values, or a
    /// value that does not convert to its field's type (see
    /// [`KeyValue`](crate::read::KeyValue)); or a record given to another
    /// mutation is of a type whose primary key ends at a reference, which
    /// cannot key a record.
    KeyMismatch {
        /// The type's name.
        type_name: String,
        /// What does not fit.
        reason: String,
    },
    /// A record built for a mutation
    /// ([`Mutations::add_or_modify_with`](super::Mutations::add_or_modify_with))
    /// refers to an ordinal that is not a record of the referenced type
    /// added before it through the mutation's writer, or the ordinal its
    /// builder returned names no record: a mutation carries every record it
    /// refers to.
    MutationReference {
        /// The type whose record was being added.
        type_name: String,
        /// The ordinal given.
        ordinal: Ordinal,
    },
    /// A type handle, a writer or a set of mutations of another write state
    /// was given.
    ForeignHandle,
    /// The read state given as the write state's previous state does not
    /// hold it: [`restore_from`](super::WriteState::restore_from) on a state
    /// that already holds records, or
    /// [`apply_mutations`](super::WriteState::apply_mutations) and the
    /// compaction methods with a read state of another version.
    PriorState {
        /// What does not match.
        reason: String,
    },
    /// The read state given to [`restore_from`](super::WriteState::restore_from)
    /// or [`restored_from`](super::WriteState::restored_from) (or as the
    /// previous state of [`apply_mutations`](super::WriteState::apply_mutations)
    /// or a compaction) was read with a
    /// [`TypeFilter`](crate::read::TypeFilter) that left out a type or a
    /// field of its snapshot. Its records, or their values, are missing:
    /// the next cycle's delta would add records over the live ones of every
    /// consumer that holds them, or rewrite every record. Restore from a
    /// state read without a filter (Java's producer always reads one).
    FilteredState,
    /// Writing a blob failed; the blob is incomplete. The write state is
    /// unchanged and the write can be retried.
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::UnknownType { type_name } => write!(f, "no type {type_name} is registered"),
            Error::WrongKind {
                type_name,
                expected,
                found,
            } => write!(f, "{type_name} is a {found} type, not a {expected} type"),
            Error::NoSuchField {
                type_name,
                position,
            } => write!(f, "type {type_name} has no field at position {position}"),
            Error::WrongFieldType {
                type_name,
                field,
                given,
                found,
            } => write!(f, "field {type_name}.{field} is {found}, not {given}"),
            Error::OrdinalOutOfRange { type_name, ordinal } => write!(
                f,
                "record of {type_name}: ordinal {ordinal} is beyond Hollow's ordinals"
            ),
            Error::TooManyRecords { type_name } => {
                write!(f, "type {type_name} already holds 2^29 records")
            }
            Error::RecordTooLarge { type_name } => {
                write!(f, "a record of type {type_name} is larger than 4 GiB")
            }
            Error::SchemaConflict {
                type_name,
                registered,
                given,
            } => write!(
                f,
                "type {type_name} is registered as\n{registered}\nand cannot be registered as\n{given}"
            ),
            Error::ShardCount {
                type_name,
                shards,
                registered: Some(registered),
            } => write!(
                f,
                "type {type_name} has {registered} shards and cannot be given {shards}"
            ),
            Error::ShardCount {
                type_name, shards, ..
            } => write!(
                f,
                "type {type_name}: shard count {shards} is not a positive power of two"
            ),
            Error::CycleWritten => f.write_str(
                "the write state has written this cycle's state; prepare the next cycle before adding records",
            ),
            Error::Value {
                type_name,
                field,
                reason,
            } => write!(f, "{type_name}.{field}: {reason}"),
            Error::Mapping(err) => fmt::Display::fmt(err, f),
            Error::InvalidHashKey { type_name, reason } => {
                write!(f, "hash key of {type_name}: {reason}")
            }
            Error::NoPrimaryKey { type_name } => {
                write!(f, "type {type_name} declares no primary key")
            }
            Error::KeyMismatch { type_name, reason } => {
                write!(f, "key of {type_name}: {reason}")
            }
            Error::MutationReference { type_name, ordinal } => write!(
                f,
                "record of {type_name} for a mutation: ordinal {ordinal} is not a record added before through the mutation's writer"
            ),
            Error::ForeignHandle => {
                f.write_str("a type handle, writer or mutations of another write state")
            }
            Error::PriorState { reason } => write!(f, "previous state: {reason}"),
            Error::FilteredState => f.write_str(
                "previous state: the read state was read with a type filter that left out \
                 types or fields, and a delta from it would corrupt unfiltered consumers; \
                 restore from a state read without a filter",
            ),
            Error::Io(_) => f.write_str("writing a blob failed"),
        }
    }
}

impl error::Error for Error {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            // Transparent: displayed as the mapping error, whose source is
            // this one's.
            Error::Mapping(err) => err.source(),
            Error::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Error {
        Error::Io(err)
    }
}

impl From<model::Error> for Error {
    fn from(err: model::Error) -> Error {
        Error::Mapping(err)
    }
}
