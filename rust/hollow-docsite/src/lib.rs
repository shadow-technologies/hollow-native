// SPDX-License-Identifier: Apache-2.0

//! Every Rust code sample of the documentation site (`docs/` at the
//! repository root), as code that `cargo test` compiles and runs.
//!
//! The pages quote this crate; the tests of `go/internal/docsite` check
//! every Markdown file under `docs/` against it, and fail when:
//!
//! - a ` ```rust ` block does not appear verbatim (ignoring indentation and
//!   blank lines) in a `.rs` file of this crate;
//! - a block titled `Output` in the Rust section, or in a Rust tab or box,
//!   is not part of a file under `output/`, which the test that prints it
//!   compares itself with;
//! - a block titled `movie.hollow` is not part of this crate's
//!   `movie.hollow`;
//! - an API link to docs.rs (`[...][hollow_native::read::ReadState]`) is
//!   not defined in `docs/.includes/api-links.md`, or `src/api_links.rs`,
//!   which names every linked item so that this crate compiles only when
//!   each exists, is not what the links generate.
//!
//! The tests of this crate check the rest: that `movie.hollow` is the schema
//! of [`movie::Movie`] (its build script generates [`movie_api`] from that
//! file), and that every recorded output is what the samples print today. After changing what a sample prints, rewrite the recorded outputs
//! with
//!
//! ```text
//! DOCSITE_UPDATE=1 cargo test -p hollow-docsite
//! ```
//!
//! The samples are in one module per page of the Rust section, compiled for
//! the tests only; [`quickstart`] is also the program of the first-run page
//! (`cargo run -p hollow-docsite --bin quickstart`).

#![deny(unsafe_code)]

#[rustfmt::skip] // generated, in the order of the links
pub mod api_links;
pub mod movie;
pub mod movie_api;
pub mod quickstart;

#[cfg(test)]
mod add_records;
#[cfg(test)]
mod consume;
#[cfg(test)]
mod index_and_query;
#[cfg(test)]
mod model_data;
#[cfg(test)]
mod produce;
#[cfg(test)]
mod production;
#[cfg(test)]
mod read_data;
#[cfg(test)]
mod readme;
#[cfg(test)]
mod state_engines;
#[cfg(test)]
mod test_page;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod tools;
#[cfg(test)]
mod validate;
#[cfg(test)]
mod walkthrough;
