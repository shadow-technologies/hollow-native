// SPDX-License-Identifier: Apache-2.0

//! A native Rust implementation of Netflix Hollow.
//!
//! Hollow keeps a read-only data set in memory on every consumer and moves it
//! from one version to the next with snapshots and deltas. This crate reads
//! and writes the same blobs as Java Hollow.
//!
//! The crate is under construction; modules are added as they are built.
//! What exists today:
//!
//! - [`schema`]: the data model of Hollow types, the schema language
//!   (`.hollow` text) and the binary form schemas take inside blobs.
//! - [`blob`]: the header every blob starts with, blob kinds and file names,
//!   compression hooks, the announcement file, and [`blob::DecodeError`],
//!   the error every decoder of blob data returns.
//!
//! The consumer and producer sides are designed but not built yet: their
//! API is declared and documented, for review, and the functions that do
//! the work panic with `todo!()`.
//!
//! - [`read`]: immutable read states loaded from snapshots and moved by
//!   deltas, records read in place, hash-key lookups, type filters.
//! - [`index`]: unique key and hash indexes, as immutable values that
//!   follow a state.
//! - [`consumer`]: refreshing from a blob store, and publishing each version
//!   as a bundle of its state and the values attached to it.
//! - [`write`](mod@write): the write state, which records are added to from any number
//!   of threads and which writes snapshots, deltas and reverse deltas.
//! - [`producer`]: producer cycles (populate, publish, check, validate,
//!   announce), the incremental producer, listeners and validators.
//! - [`model`]: the typed layer that `#[derive(Hollow)]` (crate
//!   `hollow-native-derive`) implements: Rust types mapped to Hollow types
//!   with Java's rules, the object mapper, typed handles and indexes.
//! - [`codegen`]: Rust structs for the derive, generated from schema text
//!   at build time.
//!
//! ```
//! use hollow_native::schema::{self, Schema};
//!
//! let schemas = schema::parse_all(
//!     "Movie @PrimaryKey(id) { long id; string title; }
//!      MovieList List<Movie>;",
//! )?;
//! assert_eq!(schemas[1].to_string(), "MovieList List<Movie>;");
//! # Ok::<(), schema::ParseError>(())
//! ```

#![deny(unsafe_code)]
#![warn(missing_docs)]

pub mod blob;
pub mod codegen;
pub mod consumer;
pub mod index;
pub mod model;
pub mod producer;
pub mod read;
pub mod schema;
pub mod write;

// The crate-private foundations below are what the read engine, the delta
// applier and the write engine are built from; until those land, parts of
// them are used only by their own tests.
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "foundation for the read and write engines")
)]
mod encoding;
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "foundation for the read and write engines")
)]
mod packed;

mod spike;

/// The read path spike (`spike`), for the parity driver's measurements.
/// Not part of the API: it moves under the `read` module.
#[doc(hidden)]
pub mod __spike {
    pub use crate::spike::*;
}

#[cfg(test)]
mod test_util;
