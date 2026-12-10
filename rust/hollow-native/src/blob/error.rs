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
            DecodeError::InvalidSchema(err) => write!(f, "invalid schema in hollow blob: {err}"),
            DecodeError::Io(err) => write!(f, "reading hollow blob: {err}"),
        }
    }
}

impl error::Error for DecodeError {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            DecodeError::InvalidSchema(err) => Some(err),
            DecodeError::Io(err) => Some(err),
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
