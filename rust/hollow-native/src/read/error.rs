// SPDX-License-Identifier: Apache-2.0

use std::{error, fmt};

use crate::blob::DecodeError;
use crate::schema::FieldType;

/// Why a state could not be read, or a delta applied, or a [`Column`](super::Column)
/// created.
///
/// Errors about the data (`Decode`, `DeltaMismatch`) never leave anything
/// half done: the state a delta was applied to is unchanged, as always.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The blob is truncated or corrupt, is of another format version,
    /// declares a type above the limit on max ordinals, or its reader
    /// failed (the I/O error is the source of [`DecodeError::Io`]). A
    /// failure in a type's data is a [`DecodeError::InType`] naming the
    /// type; [`DecodeError::root`] is what was wrong.
    ///
    /// The variant is transparent: it displays as the decode error, and
    /// its [`source`](std::error::Error::source) is the decode error's.
    Decode(DecodeError),
    /// The delta does not start from the state it was applied to: its
    /// origin tag is not the state's [randomized tag](super::ReadState::randomized_tag).
    /// Nothing was read past the blob's header.
    DeltaMismatch {
        /// The randomized tag of the state the delta was applied to.
        state_tag: i64,
        /// The tag of the state the delta starts from.
        delta_origin_tag: i64,
    },
    /// The object type has no field of that name, or a filter excluded it.
    NoSuchField {
        /// The type's name.
        type_name: String,
        /// The field's name.
        field: String,
    },
    /// The field is not of the type it is read as.
    WrongFieldType {
        /// The type's name.
        type_name: String,
        /// The field's name.
        field: String,
        /// The field's type in the state's schema.
        found: FieldType,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Decode(err) => fmt::Display::fmt(err, f),
            Error::DeltaMismatch {
                state_tag,
                delta_origin_tag,
            } => write!(
                f,
                "delta does not originate from the current state: it applies to state {delta_origin_tag}, the state is {state_tag}"
            ),
            Error::NoSuchField { type_name, field } => {
                write!(f, "type {type_name} has no field {field}")
            }
            Error::WrongFieldType {
                type_name,
                field,
                found,
            } => write!(
                f,
                "field {type_name}.{field} is of type {found}, not of the type it is read as"
            ),
        }
    }
}

impl error::Error for Error {
    /// [`Error::Decode`] is transparent: it displays as its decode error
    /// and has that error's source.
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Error::Decode(err) => err.source(),
            _ => None,
        }
    }
}

impl From<DecodeError> for Error {
    fn from(err: DecodeError) -> Error {
        Error::Decode(err)
    }
}
