// SPDX-License-Identifier: Apache-2.0

//! Finding records by the values of their fields: Java's
//! `HollowPrimaryKeyIndex` ([`UniqueKeyIndex`]) and `HollowHashIndex`
//! ([`HashIndex`]).
//!
//! # Starting points
//!
//! - [`UniqueKeyIndex::primary_key`] indexes an object type by the primary
//!   key its schema declares, and [`UniqueKeyIndex::new`] by any field
//!   paths; [`find`](UniqueKeyIndex::find) returns the ordinal of the record
//!   with a key.
//! - [`HashIndex::new`] indexes an object type by one or more match paths,
//!   and [`HashIndex::with_select`] also selects records along a select
//!   path from each match; [`find_matches`](HashIndex::find_matches)
//!   returns every matching (or selected) ordinal.
//! - A [`Consumer`](crate::consumer::Consumer) keeps indexes in step with
//!   the versions it publishes: [`Consumer::attach_index`](crate::consumer::Consumer::attach_index).
//! - For a data model with Rust types, the typed indexes of
//!   [`model`](crate::model) ([`PrimaryKeyIndex`](crate::model::PrimaryKeyIndex),
//!   [`UniqueIndex`](crate::model::UniqueIndex),
//!   [`HashIndex`](crate::model::HashIndex)) wrap these and return handles.
//!
//! # Hollow concepts
//!
//! - An index holds ordinals, not values: a lookup hashes the key it is
//!   given and compares it with the fields of the records it probes, read
//!   in place from the state. Indexes are therefore small (a few bits per
//!   record), and allocate nothing per lookup.
//! - A *field path* names a value by the fields that lead to it from the
//!   indexed type, separated by dots. Unique keys follow references only
//!   (`director.name`) and expand a path that ends at a reference to a type
//!   with a single field, or a single-field primary key (`title` and
//!   `title.value` are the same for a referenced `String`); a path ending
//!   in `!` stops at the reference, whose ordinal is then the key. Hash
//!   index paths also step into lists and sets with `element` and into maps
//!   with `key` and `value` (`actors.element.actorId`), and are never
//!   expanded.
//!
//! # Indexes are values
//!
//! An index is immutable and built over one [`ReadState`],
//! which it holds (a cheap clone): every ordinal it returns is an ordinal of
//! [`state()`](UniqueKeyIndex::state), the state the answer was found in,
//! however a consumer has moved on since. To follow a consumer, an index is
//! updated into a new value for the next state with
//! [`updated`](UniqueKeyIndex::updated), which reuses what it can: the
//! whole index when the types it reads are the same type states, its tables
//! when they hold the same records ([`ReadState::changes_since`]), and for a
//! unique key index a copy of its table with the records removed since
//! taken out and those added put in, as Java's delta update does; it
//! rebuilds otherwise. A consumer does this for every version it publishes,
//! before publishing it, for the indexes attached to it.
//!
//! # Memory
//!
//! A unique key index is one table of ordinals, bit-packed, that takes at
//! most the memory of Java's `HollowPrimaryKeyIndex` for the same records,
//! and spends the room Java leaves empty on a few bits of each key's hash,
//! which let a lookup skip most of the records it probes without reading
//! them. A hash index is four packed arrays: a table of keys, one record
//! per key whose fields a lookup compares, and the selected ordinals of
//! each key. [`approx_heap_size`](UniqueKeyIndex::approx_heap_size) reports
//! them.
//!
//! # Keys, nulls and mismatches
//!
//! Lookups take any [`Key`](crate::read::Key): a scalar, a tuple for a
//! compound key, or a slice of [`KeyValue`](crate::read::KeyValue)s built
//! at run time. Values convert to the field types as `KeyValue` documents.
//! Field paths, nulls and equality follow Java, which the parity suite
//! checks:
//!
//! - A null `int` or `long` field is indexed under the value Hollow reads it
//!   as, `i32::MIN` or `i64::MIN`; a null reference as -1; a null `float`
//!   or `double` as NaN.
//! - A unique key compares `float` and `double` with `==`, so NaN finds
//!   nothing; a hash index compares their bits, so NaN finds NaN (and null).
//! - A unique key finds a null `boolean` or `string` field with
//!   [`KeyValue::Null`](crate::read::KeyValue::Null); a hash index never
//!   matches null `boolean`, `string` or `bytes` fields.
//!
//! Where Java throws on a lookup (the wrong number of values, a value of a
//! type the field cannot take, a null for most field types), these indexes
//! find nothing; [`UniqueKeyIndex::check_key`] says why a key cannot match.
//! Where Java cannot build an index (a key path crossing a null reference,
//! a path that does not resolve), building returns an [`Error`].
//!
//! # Threading
//!
//! Indexes are `Send + Sync`; lookups take `&self`, never lock, and may run
//! on any number of threads.
//!
//! # Coming from Java
//!
//! | Java | Rust |
//! | --- | --- |
//! | `HollowPrimaryKeyIndex(engine, type, fields...)`, `HollowUniqueKeyIndex` | [`UniqueKeyIndex::new`] |
//! | `HollowPrimaryKeyIndex(engine, primaryKey)` | [`UniqueKeyIndex::primary_key`] |
//! | `getMatchingOrdinal(keys...)` | [`UniqueKeyIndex::find`], `Option<Ordinal>` |
//! | `containsDuplicates()`, `getDuplicateKeys()` | [`UniqueKeyIndex::contains_duplicates`], [`UniqueKeyIndex::duplicate_keys`] |
//! | `HollowHashIndex(engine, type, "", match...)`, `HollowHashIndex(engine, type, select, match...)` | [`HashIndex::new`], [`HashIndex::with_select`] |
//! | `findMatches(...)`, `HollowHashIndexResult`, `HollowOrdinalIterator` | [`HashIndex::find_matches`], [`Matches`] |
//! | `listenForDeltaUpdates()`, `detachFromDeltaUpdates()` | [`updated`](UniqueKeyIndex::updated), and [`Consumer::attach_index`](crate::consumer::Consumer::attach_index) with dropping its handle |
//! | `approxHeapFootprintInBytes()` | [`UniqueKeyIndex::approx_heap_size`], [`HashIndex::approx_heap_size`] |
//!
//! # Example
//!
//! ```no_run
//! use hollow_native::index::{HashIndex, UniqueKeyIndex};
//! use hollow_native::read::ReadState;
//!
//! # fn f(state: &ReadState) -> Result<(), Box<dyn std::error::Error>> {
//! let by_id = UniqueKeyIndex::primary_key(state, "Movie")?;
//! if let Some(ordinal) = by_id.find(6i64) {
//!     println!("movie 6 is ordinal {ordinal}");
//! }
//! let by_title_and_year = UniqueKeyIndex::new(state, "Movie", ["title", "releaseYear"])?;
//! let matrix = by_title_and_year.find(("The Matrix", 1999));
//!
//! let by_actor = HashIndex::new(state, "Movie", ["actors.element.actorId"])?;
//! for movie in by_actor.find_matches(102i64) {
//!     println!("actor 102 is in movie {movie}");
//! }
//! # Ok(())
//! # }
//! ```

mod error;
mod hash;
mod table;
mod unique;
mod value;

pub use error::Error;
pub use hash::{HashIndex, MatchIter, Matches};
pub use unique::{DuplicateKey, UniqueKeyIndex};

use std::sync::Arc;

use crate::read::{ObjectState, ReadState, TypeState};

/// An index that can be updated from one state to the next: what
/// [`Consumer::attach_index`](crate::consumer::Consumer::attach_index)
/// needs to keep an index in step with a consumer.
///
/// [`UniqueKeyIndex`] and [`HashIndex`] implement it, and so can the typed
/// indexes generated code builds on them.
pub trait Updatable: Sized + Send + Sync + 'static {
    /// The index over `next`, built from this one as cheaply as possible,
    /// or from scratch. `self` is unchanged.
    ///
    /// # Errors
    ///
    /// The errors of building the index over `next`.
    fn updated(&self, next: &ReadState) -> Result<Self, Error>;
}

/// How an index's `updated` made the index over the next state: what the
/// tests and measurements check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Update {
    /// The types the index reads are the same type states: its tables are
    /// shared.
    Shared,
    /// They are other type states with the same records: the paths are
    /// bound again, and the tables shared.
    Rebound,
    /// A copy of the table with the removed records taken out and the
    /// added ones put in (unique key indexes).
    Incremental,
    /// Built from scratch, for this reason.
    Rebuilt(Rebuild),
}

/// Why an update built the table from scratch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rebuild {
    /// What changed since the index's state is unknown
    /// ([`ReadState::changes_since`] is `None`): a snapshot, or a state
    /// that does not descend from it by deltas.
    Unrelated,
    /// The paths read other fields, or fields of other types.
    KeyChanged,
    /// The ordinals need another number of bits.
    OrdinalWidth,
    /// A record that a key reads through a reference was replaced by
    /// another at its ordinal, so a record that did not change may have
    /// another key.
    ReplacedReference,
    /// More than a tenth of the records were removed (Java's rule).
    ManyRemoved,
    /// The table would be fuller than `MAX_DELTA_LOAD` or emptier than
    /// `MIN_DELTA_LOAD`.
    Load,
    /// The table would be larger than one built from scratch may be.
    Memory,
    /// The update would cost more than a rebuild: more than a fifth of the
    /// records removed and added together, or more key reads than half a
    /// rebuild's (long runs of duplicate keys).
    Costly,
    /// The records a hash index reads changed: it is not updated
    /// incrementally, as Java's is not.
    Changed,
    /// A record to remove was not in the table, or a record to add has a
    /// key path crossing a null reference (which the build reports).
    Failed,
}

/// The object state named `type_name` of `state`.
fn object_type<'s>(state: &'s ReadState, type_name: &str) -> Result<&'s Arc<ObjectState>, Error> {
    match state.type_state(type_name) {
        None => Err(Error::NoSuchType {
            type_name: type_name.to_owned(),
        }),
        Some(TypeState::Object(root)) => Ok(root),
        Some(other) => Err(Error::NotAnObjectType {
            type_name: type_name.to_owned(),
            kind: other.kind(),
        }),
    }
}

#[cfg(test)]
mod tests;
