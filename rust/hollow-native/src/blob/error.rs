// SPDX-License-Identifier: Apache-2.0

use std::{error, fmt, io};

use crate::encoding::varint::VarIntError;
use crate::schema::SchemaError;

/// Why blob data could not be decoded.
///
/// Every decoder of blob data in this crate returns it: the header reader,
/// the schema decoder and the readers of type states. Data that is truncated
/// or corrupt always produces an error, never a panic.
#[derive(Debug)]
#[non_exhaustive]
pub enum DecodeError {
    /// The data ended before what was being read was complete.
    UnexpectedEof,
    /// The data is not a valid encoding; the description says what was
    /// wrong, such as `"negative schema count"`.
    Corrupt(&'static str),
    /// The blob starts with a format version other than
    /// [`HEADER_VERSION`](super::HEADER_VERSION), the only one Hollow
    /// defines.
    UnsupportedVersion(i32),
    /// A schema decoded from the data is not well formed.
    InvalidSchema(SchemaError),
    /// The reader of the data failed.
    Io(io::Error),
    /// A type's max ordinal is above the limit the reader accepts
    /// ([`ReadOptions::max_ordinal`](crate::read::ReadOptions::max_ordinal)):
    /// the memory of a type's state grows with its max ordinal, whatever
    /// the number of records it holds.
    MaxOrdinalLimit {
        /// The max ordinal the blob declares.
        max_ordinal: u32,
        /// The highest max ordinal the reader accepts.
        limit: u32,
    },
    /// The data of one type could not be decoded: `source` says why.
    InType {
        /// The type's name.
        type_name: String,
        /// The shard whose data it was, when the failure is in a shard's.
        shard: Option<u32>,
        /// What was wrong.
        source: Box<DecodeError>,
    },
}

impl DecodeError {
    /// The error `self`, in the data of the type `type_name` (of its shard
    /// `shard`): an error that already names its type is kept as it is.
    pub(crate) fn in_type(self, type_name: &str, shard: Option<u32>) -> DecodeError {
        match self {
            err @ DecodeError::InType { .. } => err,
            err => DecodeError::InType {
                type_name: type_name.to_owned(),
                shard,
                source: Box::new(err),
            },
        }
    }

    /// The error without the context of [`DecodeError::InType`]: what was
    /// wrong, wherever it was.
    pub fn root(&self) -> &DecodeError {
        match self {
            DecodeError::InType { source, .. } => source.root(),
            err => err,
        }
    }
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DecodeError::UnexpectedEof => f.write_str("unexpected end of hollow blob data"),
            DecodeError::Corrupt(what) => write!(f, "corrupt hollow blob: {what}"),
            DecodeError::UnsupportedVersion(version) => write!(
                f,
                "unsupported hollow blob format version {version}, expected {}",
                super::HEADER_VERSION
            ),
            DecodeError::InvalidSchema(_) => f.write_str("invalid schema in hollow blob"),
            DecodeError::Io(_) => f.write_str("reading hollow blob failed"),
            DecodeError::MaxOrdinalLimit { max_ordinal, limit } => {
                write!(f, "max ordinal {max_ordinal} is above the limit of {limit}")
            }
            DecodeError::InType {
                type_name,
                shard: Some(shard),
                ..
            } => write!(f, "in shard {shard} of type {type_name}"),
            DecodeError::InType {
                type_name,
                shard: None,
                ..
            } => write!(f, "in type {type_name}"),
        }
    }
}

impl error::Error for DecodeError {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            DecodeError::InvalidSchema(err) => Some(err),
            DecodeError::Io(err) => Some(err),
            DecodeError::InType { source, .. } => Some(&**source),
            _ => None,
        }
    }
}

/// An I/O error of kind [`UnexpectedEof`](io::ErrorKind::UnexpectedEof),
/// such as a decompressor reports for a truncated stream, becomes
/// [`DecodeError::UnexpectedEof`]; any other becomes [`DecodeError::Io`].
impl From<io::Error> for DecodeError {
    fn from(err: io::Error) -> Self {
        if err.kind() == io::ErrorKind::UnexpectedEof {
            DecodeError::UnexpectedEof
        } else {
            DecodeError::Io(err)
        }
    }
}

impl From<SchemaError> for DecodeError {
    fn from(err: SchemaError) -> Self {
        DecodeError::InvalidSchema(err)
    }
}

impl From<VarIntError> for DecodeError {
    fn from(err: VarIntError) -> Self {
        match err {
            VarIntError::Truncated => DecodeError::UnexpectedEof,
            VarIntError::Null => DecodeError::Corrupt("null varint where a value is required"),
            VarIntError::Overlong => DecodeError::Corrupt("varint longer than its type allows"),
        }
    }
}
