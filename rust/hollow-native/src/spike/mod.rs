// SPDX-License-Identifier: Apache-2.0

//! The shape of the read path: loading a snapshot into immutable,
//! exact-size storage, and reading records by position.
//!
//! This is the measured spike the read engine is built on; it moves under
//! the `read` module when that module lands. Type filters and deltas are
//! not here yet.
//!
//! A [`ReadState`] holds one [`TypeState`] per type of the snapshot. Each
//! type's records are spread over a power of two of shards: ordinal `o`
//! lives in shard `o & (shards - 1)` at shard ordinal `o >> log2(shards)`.
//!
//! - An object shard is one packed array of fixed-length records (each
//!   field as wide as its values need) and one byte array per `string` or
//!   `bytes` field, whose fixed-length slot holds where the record's bytes
//!   end ([`ObjectState`]).
//! - A list, set or map shard is one packed array of headers (end pointer,
//!   then size for sets and maps) and one packed array of units: list
//!   elements, set buckets, map buckets ([`ListState`], [`SetState`],
//!   [`MapState`]).
//!
//! The loader checks once everything the reads rely on (see
//! [`ReadState::read_snapshot`]), so reads of populated records never leave
//! their arrays. A read locates its record (one bit test for the populated
//! ordinals, a mask and a shift for the shard) and then reads one value:
//! [`Record`], [`ListRef`], [`SetRef`] and [`MapRef`] are those located
//! records, `Copy` handles that borrow the state.

mod collection;
pub mod digest;
mod load;
mod object;
mod populated;
mod string;

#[cfg(test)]
mod tests;

use std::io::Read;

pub use collection::{
    ListElements, ListRef, ListState, MapEntries, MapRef, MapState, SetElements, SetRef, SetState,
};
pub use object::{NULL_DOUBLE_BITS, NULL_FLOAT_BITS, ObjectState, Record};
pub use populated::{Ordinals, Populated};
pub use string::{Chars, HollowStr};

use crate::blob::{BlobHeader, DecodeError};
use crate::schema::SchemaKind;

/// The data of a snapshot, as a consumer holds it.
#[derive(Debug)]
pub struct ReadState {
    header: BlobHeader,
    /// In the blob's order.
    types: Box<[TypeState]>,
}

impl ReadState {
    pub(crate) fn new(header: BlobHeader, types: Box<[TypeState]>) -> Self {
        ReadState { header, types }
    }

    /// Reads a snapshot blob.
    ///
    /// The data is checked as it is read: widths and shard counts, that the
    /// fixed-length data holds every record, that the offsets of `string`
    /// and `bytes` values and the pointers of collections never decrease
    /// and stay within their data, and that every populated ordinal has a
    /// record. Data that fails a check, or ends early, is a
    /// [`DecodeError`]; no input makes it panic.
    ///
    /// `reader` need not be buffered.
    pub fn read_snapshot<R: Read>(reader: R) -> Result<ReadState, DecodeError> {
        load::read_snapshot(reader)
    }

    /// The snapshot's header.
    pub fn header(&self) -> &BlobHeader {
        &self.header
    }

    /// The types, in the order of the blob.
    pub fn types(&self) -> &[TypeState] {
        &self.types
    }

    /// The type named `name`.
    pub fn type_state(&self, name: &str) -> Option<&TypeState> {
        self.types.iter().find(|t| t.name() == name)
    }
}

/// The records of one type.
#[derive(Debug)]
pub enum TypeState {
    /// An object type.
    Object(ObjectState),
    /// A list type.
    List(ListState),
    /// A set type.
    Set(SetState),
    /// A map type.
    Map(MapState),
}

impl TypeState {
    /// The type's name.
    pub fn name(&self) -> &str {
        match self {
            TypeState::Object(s) => s.schema().name(),
            TypeState::List(s) => s.schema().name(),
            TypeState::Set(s) => s.schema().name(),
            TypeState::Map(s) => s.schema().name(),
        }
    }

    /// The type's kind.
    pub fn kind(&self) -> SchemaKind {
        match self {
            TypeState::Object(_) => SchemaKind::Object,
            TypeState::List(_) => SchemaKind::List,
            TypeState::Set(_) => SchemaKind::Set,
            TypeState::Map(_) => SchemaKind::Map,
        }
    }

    /// The ordinals that hold a record.
    pub fn populated(&self) -> &Populated {
        match self {
            TypeState::Object(s) => s.populated(),
            TypeState::List(s) => s.populated(),
            TypeState::Set(s) => s.populated(),
            TypeState::Map(s) => s.populated(),
        }
    }

    /// The number of shards.
    pub fn shard_count(&self) -> usize {
        match self {
            TypeState::Object(s) => s.shard_count(),
            TypeState::List(s) => s.shard_count(),
            TypeState::Set(s) => s.shard_count(),
            TypeState::Map(s) => s.shard_count(),
        }
    }
}
