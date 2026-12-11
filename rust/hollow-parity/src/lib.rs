// SPDX-License-Identifier: Apache-2.0

//! The Rust driver of the parity suite: it maps each command of the driver
//! protocol (`parity/README.md`) onto the public API of `hollow-native`, the
//! way an application would use it.
//!
//! The driver is a library with a thin binary (`src/main.rs`), so that the
//! programs `dump --api generated` builds (one per data model, around the
//! API `hollow_native::codegen` generates for it) depend on it and reuse its
//! dump code: [`genapi`] is what they call. Nothing else is public.

#![deny(unsafe_code)]

mod alloc;
mod args;
mod bench;
mod digest;
mod dump;
mod filter;
pub mod genapi;
mod generated;
mod incremental;
mod ingest;
mod input;
mod json;
mod mapped;
mod produce;
mod queries;
mod query;
mod scenario;

use std::process::ExitCode;

use args::Args;

#[global_allocator]
static GLOBAL: alloc::Counting = alloc::Counting;

/// The driver's command line: runs the command `std::env::args` names.
pub fn main() -> ExitCode {
    let mut argv = std::env::args().skip(1);
    let command = argv.next();
    let args = match Args::parse(argv) {
        Ok(args) => args,
        Err(err) => {
            eprintln!("hollow-parity: {err}");
            return ExitCode::from(2);
        }
    };
    let result = match command.as_deref() {
        Some("bench") => bench::run(&args),
        Some("dump") => dump::run(&args),
        Some("query") => query::run(&args),
        Some("produce") => produce::run(&args),
        Some("produce-mapped") => mapped::run(&args),
        _ => {
            eprintln!("usage: hollow-parity <produce|produce-mapped|dump|query|bench> ...");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("hollow-parity: {err}");
            ExitCode::FAILURE
        }
    }
}
