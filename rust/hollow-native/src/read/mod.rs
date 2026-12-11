// SPDX-License-Identifier: Apache-2.0

//! Loading Hollow blobs and reading the records they hold: the consumer side
//! of the format, below the [`consumer`](crate::consumer).
//!
//! [`ReadState::read_snapshot`] loads a snapshot blob into a [`ReadState`],
//! and [`ReadState::apply_delta`] turns a state into the next one with a
//! delta or reverse delta blob. A state holds one [`TypeState`] per type of
//! the data model, which reads the type's records in place, in Hollow's
//! packed layout, without decoding them into Rust values first.
//!
//! **Under construction.** Reading snapshots, filtering them, reading
//! their records and computing their checksum work. Applying deltas
//! ([`ReadState::apply_delta`], [`ReadState::changes_since`]) and
//! hash-key lookups ([`SetRecord::find`], [`MapRecord::find`],
//! [`SetState::hash_key_types`], [`MapState::hash_key_types`]) are
//! declared and documented but not implemented yet: they panic with
//! `todo!()`.
//!
//! # Hollow concepts
//!
//! - A *state* is the data set at one version. A snapshot blob holds a whole
//!   state; a delta blob turns one state into the next, and a reverse delta
//!   turns it back.
//! - Each type of the data model has a type state holding its records. A
//!   record is identified within its type by its [`Ordinal`]. The
//!   [populated ordinals](TypeState::populated_ordinals) of a type are those
//!   that hold a record in the state; ordinals are not dense, since removed
//!   records leave holes.
//! - A reference field, and the elements of lists, sets and maps, hold the
//!   ordinals of records of the referenced (element, key, value) type.
//! - Any field can be *null*. Every read returns an [`Option`], and `None`
//!   is Hollow's null; ordinals are never `-1`.
//! - A set or map type may declare a *hash key*: field paths of its element
//!   (for a map, its key) type, by which an element is found in a set
//!   without a scan ([`SetRecord::find`], [`MapRecord::find`]).
//!
//! # Reading records
//!
//! [`ReadState::type_state`] returns the state of a type, an enum with one
//! variant per kind of type: [`ObjectState`], [`ListState`], [`SetState`] or
//! [`MapState`].
//!
//! An object field is read by its *position* in the type's schema, looked up
//! once with [`ObjectState::field_index`]; the reads (`read_int`,
//! [`read_str`](ObjectState::read_str), ...) take an ordinal and that
//! position. They are the fast path: a read is a bit-field extraction from
//! the packed data, plus the checks that make every read safe (the ordinal
//! is populated, the position is a field of the expected type). An
//! [`ObjectRecord`] ([`ObjectState::record`], [`ObjectState::records`])
//! locates a record once for reads of several of its fields. A
//! [`Column`] goes one step further: it checks once that a field exists
//! with the expected type, and then reads it by ordinal with a static Rust
//! type, which is what typed code (and the derive macro) uses.
//! [`ObjectState::read_value`] reads any field as a [`FieldValue`], for
//! generic code that does not know the data model.
//!
//! Strings are returned as [`HollowStr`], a borrowed view of the stored
//! text: Hollow stores a string as one variable-length integer per UTF-16
//! code unit, so a view compares, hashes and prints without building a
//! `String`, and converts to one when asked.
//!
//! Lists, sets and maps are read one record at a time through a *record
//! view* ([`ListRecord`], [`SetRecord`], [`MapRecord`]), whose iterators
//! allocate nothing. Sets and maps iterate in Hollow's bucket order, which
//! Java's iterators follow too: it is observable, and preserved.
//!
//! # Hash-key lookups
//!
//! [`SetRecord::find`] and [`MapRecord::find`] look an element (an entry) up
//! by the hash key its type declares, as Java's `findElement` and
//! `findEntry` do. A key is any [`Key`]: a scalar (`i64`, `&str`, ...), a
//! tuple of them for a compound key, or a slice of [`KeyValue`]s for code
//! that builds keys at run time. The lookups are generic over the key and
//! allocate nothing. A set or map state holds what it needs of its element
//! and key types' states, so the lookups need nothing else.
//!
//! # Filtering
//!
//! A [`TypeFilter`] (Java's `TypeFilter`) leaves types, or the types a field
//! leads to, out of a state to save memory. It is given once, in the
//! [`ReadOptions`] a snapshot is read with, and the states derived from that
//! snapshot by deltas stay filtered the same way.
//!
//! # Errors
//!
//! Blobs are validated as they are read. A truncated or corrupt blob, or a
//! reader that fails, is an [`Error::Decode`]; a delta that does not start
//! from the state it is applied to is an [`Error::DeltaMismatch`]. Nothing
//! in this module panics on bad input, and a failed
//! [`apply_delta`](ReadState::apply_delta) leaves nothing half applied: the
//! state it was called on never changes.
//!
//! # Threading
//!
//! Every type of this module is `Send + Sync`, and every state is immutable.
//! [`ReadState::apply_delta`] builds a new state that shares, through
//! [`Arc`](std::sync::Arc), every type (and every shard of a type) that the
//! delta did not change, so a state taken earlier keeps reading its own
//! version, from any number of threads, without locks, for as long as it is
//! held. Cloning a state is cheap (a reference count). Holding an old state
//! keeps its memory alive: every type changed since then exists twice.
//!
//! # Coming from Java
//!
//! | Java | Rust |
//! | --- | --- |
//! | `HollowReadStateEngine` | [`ReadState`] |
//! | `HollowBlobReader.readSnapshot`, `applyDelta` | [`ReadState::read_snapshot`], [`ReadOptions::read_snapshot`], [`ReadState::apply_delta`] |
//! | `getTypeState(name)`, `getTypeStates()` | [`ReadState::type_state`], [`ReadState::types`] |
//! | `HollowObjectTypeReadState`, `GenericHollowObject` | [`ObjectState`], [`ObjectRecord`] |
//! | `HollowList/Set/MapTypeReadState`, `GenericHollowList/Set/Map` | [`ListState`], [`SetState`], [`MapState`] and their record views |
//! | `getPopulatedOrdinals()` | [`TypeState::populated_ordinals`], an [`OrdinalSet`] |
//! | `readInt`, `readString`, ... (null sentinels) | [`ObjectState::read_int`], [`ObjectState::read_str`], ... (`Option`) |
//! | `isStringFieldEqual` | `PartialEq<str>` on [`HollowStr`] |
//! | `findElement`, `findKey`, `findValue`, `findEntry` | [`SetRecord::find`], [`MapRecord::find`] |
//! | `TypeFilter`, `TypeFilter.Builder` | [`TypeFilter`] |
//! | `HollowChecksum.forStateEngineWithCommonSchemas` | [`ReadState::checksum`], [`ReadState::checksum_with_common_schemas`] |
//! | `getPreviousOrdinals()`, populated ordinal listeners | [`ReadState::changes_since`] |
//!
//! Java's state engine is one mutable object that a delta updates in place,
//! with ghost records and a refresh lock to keep readers consistent; here a
//! delta builds a new immutable state, so there are no ghost records: an
//! ordinal a delta removed reads as absent in the new state, and as before
//! in the old one.
//!
//! # Example
//!
//! ```
//! use std::fs::File;
//! use std::io::BufReader;
//!
//! use hollow_native::read::{Column, Ordinal, ReadState};
//!
//! # let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/edge-dedup-snapshot-1.blob");
//! let state = ReadState::read_snapshot(BufReader::new(File::open(path)?))?;
//! let movies = state.object_type("Movie").ok_or("no movies")?;
//! let strings = state.object_type("String").ok_or("no strings")?;
//! let title: Column<Ordinal> = Column::new(movies, "title")?;
//! let text: Column<str> = Column::new(strings, "value")?;
//! let mut titles = Vec::new();
//! for ordinal in movies.populated_ordinals() {
//!     if let Some(title) = title.get(ordinal).and_then(|t| text.get(t)) {
//!         titles.push(title.to_string());
//!     }
//! }
//! titles.sort();
//! assert_eq!(titles, ["other", "same", "same"]);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod changes;
mod checksum;
mod collection;
mod delta;
mod error;
mod filter;
mod key;
mod load;
mod object;
mod ordinals;
mod parallel;
mod state;
mod string;

#[cfg(test)]
mod tests;

pub use collection::{
    ListIter, ListRecord, ListState, MapIter, MapRecord, MapState, SetIter, SetRecord, SetState,
};
pub use error::Error;
pub use filter::TypeFilter;
pub use key::{Key, KeyValue};
pub use object::{Column, ColumnType, FieldValue, ObjectRecord, ObjectState};
pub use ordinals::{OrdinalSet, Ordinals};
pub use changes::{StateChanges, TypeChanges};
pub use state::{ReadOptions, ReadState, TypeState};
pub use string::HollowStr;

/// The identifier of a record within its type: Hollow's *ordinal*.
///
/// Ordinals are assigned by the producer and lie between 0 and a little
/// more than the number of records of the type. A reference field holds the
/// ordinal of the record it refers to, and collections hold the ordinals of
/// their elements. Java uses `int` and `-1` for "none"; here absence is an
/// [`Option`].
pub type Ordinal = u32;

#[cfg(test)]
mod send_sync {
    use super::*;

    /// Every type of the module can be shared between threads.
    #[test]
    fn types_are_send_and_sync() {
        fn check<T: Send + Sync>() {}
        check::<ReadState>();
        check::<ReadOptions>();
        check::<TypeState>();
        check::<ObjectState>();
        check::<ListState>();
        check::<SetState>();
        check::<MapState>();
        check::<Column<str>>();
        check::<Column<i64>>();
        check::<Column<Ordinal>>();
        check::<HollowStr<'static>>();
        check::<ObjectRecord<'static>>();
        check::<ListRecord<'static>>();
        check::<SetRecord<'static>>();
        check::<MapRecord<'static>>();
        check::<FieldValue<'static>>();
        check::<KeyValue<'static>>();
        check::<OrdinalSet>();
        check::<StateChanges>();
        check::<TypeFilter>();
        check::<Error>();
    }
}
