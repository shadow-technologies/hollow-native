// SPDX-License-Identifier: Apache-2.0

//! A native Rust implementation of Netflix Hollow.
//!
//! Hollow distributes a read-only data set from one *producer* to many
//! *consumers*, each of which keeps the whole data set in memory, in a
//! compact encoding, and reads it with no network call. The producer
//! publishes each version of the data set as files (*blobs*) to a blob
//! store: a *snapshot* holds a whole version, and a *delta* turns one
//! version into the next, so that consumers follow changes cheaply. This
//! crate reads and writes the same blobs as Java Hollow, so Rust producers
//! and consumers mix with Java and Go ones.
//!
//! # Modules
//!
//! | Module | Java counterpart | Role |
//! | --- | --- | --- |
//! | [`producer`] | `HollowProducer` | Producer cycles (populate, publish, check, validate, announce), the incremental producer, listeners, metrics, and the traits to a blob store. |
//! | [`producer::validation`] | `com.netflix.hollow.api.producer.validation` | The validator trait and the validators Java ships. |
//! | [`consumer`] | `HollowConsumer` | Refreshing from a blob store, and publishing each version as a bundle of its state and the indexes and views attached to it. |
//! | [`model`] | `HollowObjectMapper`, the generated `HollowAPI` | The typed layer `#[derive(Hollow)]` implements: Rust types mapped to Hollow types, the object mapper, typed handles and indexes. |
//! | [`codegen`] | `HollowAPIGenerator` | Rust structs for the derive, generated from schema text at build time. |
//! | [`write`](mod@write) | `HollowWriteStateEngine`, `HollowBlobWriter` | The write state: records added from any number of threads; snapshots, deltas and reverse deltas; mutations; compaction. |
//! | [`read`] | `HollowReadStateEngine`, `HollowBlobReader`, `HollowChecksum` | Immutable read states loaded from snapshots and moved by deltas; records read in place; filters, hash-key lookups, checksums. |
//! | [`index`] | `HollowPrimaryKeyIndex`, `HollowHashIndex` | Unique key and hash indexes over any read state. |
//! | [`diff`], [`history`] | `HollowDiff`, `HollowHistory` | Compare states by key or content and retain a bounded set of versions. |
//! | [`stringifier`] | `HollowRecordStringifier`, `HollowRecordJsonStringifier` | Print an object and its references as text or JSON. |
//! | [`schema`] | `HollowSchema`, `HollowSchemaParser` | The data model's types, the schema language, and their binary form. |
//! | [`blob`] | `HollowBlobHeader`, `BlobCompressor` | Blob identities and headers, decoding errors, compression hooks, the filesystem layout's announcement file. |
//!
//! A service uses [`producer`] or [`consumer`] with [`model`] and
//! `#[derive(Hollow)]`; [`read`], [`write`](mod@write) and [`index`] are the
//! layer below, for tools, tests and data models known only at run time.
//!
//! # A first example
//!
//! A data model as a Rust struct, a producer that publishes it, and a
//! consumer that follows the blob store with a typed primary key index
//! attached, read per request from one version (with the `derive`
//! feature; the blob store is in memory here, a directory or an object
//! store in a service):
//!
//! ```
//! # #[cfg(feature = "derive")]
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use hollow_native::Hollow;
//! use hollow_native::consumer::Consumer;
//! use hollow_native::model::Model;
//! use hollow_native::producer::{InMemoryBlobStager, InMemoryPublisher, Producer};
//! use hollow_native::write;
//!
//! #[derive(Hollow)]
//! struct Movie {
//!     #[hollow(key)]
//!     id: i64,
//!     #[hollow(inline)]
//!     title: String,
//!     release_year: i32,
//! }
//!
//! // The producer publishes each version of the data set to the blob store.
//! let store = InMemoryPublisher::new();
//! let mut producer = Producer::builder(store.clone())
//!     .blob_stager(InMemoryBlobStager)
//!     .build()?;
//! producer.run_cycle(|cycle| {
//!     let mut writer = cycle.writer();
//!     writer.add(&Movie { id: 1, title: "The Matrix".into(), release_year: 1999 })?;
//!     writer.add(&Movie { id: 2, title: "Inception".into(), release_year: 2010 })?;
//!     Ok::<(), write::Error>(())
//! })?;
//!
//! // The consumer, with the index attached once, before the first refresh:
//! // every version it publishes carries the index built for it.
//! let consumer = Consumer::builder(store).build();
//! let by_id = consumer.attach(Model::<Movie>::new()?.primary_key_index());
//! consumer.refresh()?;
//!
//! // Per request: one bundle, one consistent version, read in place.
//! let bundle = consumer.current();
//! let movie = bundle.get(&by_id)?.find(2).ok_or("no movie 2")?;
//! assert_eq!(movie.title().map(|t| t.to_string()).as_deref(), Some("Inception"));
//! assert_eq!(movie.release_year(), Some(2010));
//! # Ok(())
//! # }
//! # #[cfg(not(feature = "derive"))]
//! # fn main() {}
//! ```
//!
//! Below the producer and consumer, a state built from schema text,
//! written as a snapshot and read back by field position, needs no derive:
//!
//! ```
//! use hollow_native::read::ReadState;
//! use hollow_native::schema;
//! use hollow_native::write::WriteState;
//!
//! let mut state = WriteState::new();
//! for s in schema::parse_all("Movie @PrimaryKey(id) { long id; string title; }")? {
//!     state.add_type(s)?;
//! }
//! let movie = state.object_type("Movie")?;
//! state.writer().object(&movie).set_long(0, 1).set_str(1, "The Matrix").add()?;
//!
//! let mut snapshot = Vec::new();
//! state.write_snapshot(&mut snapshot)?;
//! let read = ReadState::read_snapshot(&snapshot[..])?;
//! let movies = read.object_type("Movie").ok_or("no Movie type")?;
//! let title = movies.read_str(0, 1).ok_or("no title")?;
//! assert_eq!(title, "The Matrix");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Features
//!
//! - `derive` (off by default): `#[derive(Hollow)]`, re-exported as
//!   [`Hollow`](macro@Hollow) from the crate `hollow-native-derive`, which
//!   maps a Rust type to Hollow types and generates its typed read handle
//!   ([`model`] documents the mapping and its attributes). Without it the
//!   crate has no dependency at all.
//!
//! # Requirements and design
//!
//! Rust 1.85 or later (edition 2024). The crate uses nothing but the
//! standard library and contains no `unsafe` code. It is synchronous by
//! design: blob I/O is [`std::io`], cycles and refreshes block the calling
//! thread, and no thread runs unless a program starts it (a
//! [`consumer::Follower`]). Every type is `Send + Sync` where it is shared,
//! and states are immutable values shared through `Arc`. Corrupt or
//! truncated blobs are errors, never panics.
//!
//! The repository's parity suite runs this crate and the
//! [pinned Java Hollow reference](https://github.com/Netflix/hollow/commit/b1410e64a0ff30031b4aa4961e31931cb852531e)
//! over the same scenarios to check compatibility in both directions.
//!
//! # Documentation
//!
//! The [documentation site](https://github.com/shadow-technologies/hollow-native/blob/main/docs/rust/index.md)
//! of the repository has a guide to this crate (install and first run, a
//! walkthrough, modelling, producing, consuming, indexing, validating,
//! running in production, testing, migrating from Java), Hollow's concepts,
//! and how compatibility with Java is established. The
//! [`examples`](https://github.com/shadow-technologies/hollow-native/tree/main/rust/hollow-native/examples)
//! directory holds complete programs.

#![deny(unsafe_code)]
#![warn(missing_docs)]

pub mod blob;
pub mod codegen;
pub mod consumer;
pub mod diff;
pub mod history;
pub mod index;
pub mod model;
pub mod producer;
pub mod read;
pub mod schema;
pub mod stringifier;
pub mod write;

/// `#[derive(Hollow)]`: maps a struct with named fields or a fieldless enum
/// to a Hollow type, with Java's mapping rules, and generates its typed read
/// handle. Enabled by the `derive` feature (crate `hollow-native-derive`);
/// the mapping and the `#[hollow(...)]` options are documented in
/// [`model`], with examples.
#[cfg(feature = "derive")]
pub use hollow_native_derive::Hollow;

mod encoding;
mod packed;

#[cfg(test)]
mod test_util;
