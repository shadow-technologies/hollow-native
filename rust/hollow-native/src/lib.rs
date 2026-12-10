// SPDX-License-Identifier: Apache-2.0

//! A native Rust implementation of Netflix Hollow.
//!
//! Hollow keeps a read-only data set in memory on every consumer and moves it
//! from one version to the next with snapshots and deltas. This crate reads
//! and writes the same blobs as Java Hollow.
//!
//! The crate is under construction; modules are added as they are built.

#![deny(unsafe_code)]
#![warn(missing_docs)]
