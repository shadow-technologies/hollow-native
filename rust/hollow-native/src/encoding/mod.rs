// SPDX-License-Identifier: Apache-2.0

//! The primitive encodings of Hollow blobs, shared by every decoder and
//! encoder in the crate.
//!
//! - [`varint`]: Hollow's variable-length integers (Java's `VarInt`) and
//!   zig-zag encoding (Java's `ZigZag`).
//! - [`hash`]: the hash functions whose values are visible in blobs (Java's
//!   `HashCodes`) and Java's `String.hashCode`.
//! - [`mutf8`]: Java's modified UTF-8 (`DataOutput.writeUTF`), which names
//!   and header tags are written in.
//! - [`BlobInput`] and [`BlobOutput`]: the buffered reader and writer every
//!   decoder and encoder goes through. `BlobInput` is where untrusted bytes
//!   enter the crate; it never panics on bad input and never allocates more
//!   than [`EAGER_ALLOC_LIMIT`] bytes ahead of data that has arrived.
//!
//! All multi-byte integers outside varints are big-endian, as Java's
//! `DataOutputStream` writes them.

pub(crate) mod hash;
mod input;
pub(crate) mod mutf8;
mod output;
pub(crate) mod varint;

pub(crate) use input::{BlobInput, EAGER_ALLOC_LIMIT};
pub(crate) use output::BlobOutput;
