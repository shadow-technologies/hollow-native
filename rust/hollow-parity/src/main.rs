// SPDX-License-Identifier: Apache-2.0

//! The Rust driver of the parity suite: it maps each command of the driver
//! protocol (`parity/README.md`) onto the public API of `hollow-native`, the
//! way an application would use it.

#![deny(unsafe_code)]

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some(command @ ("produce" | "produce-mapped" | "dump" | "query" | "bench")) => {
            eprintln!("hollow-parity: {command} is not implemented yet");
            ExitCode::FAILURE
        }
        _ => {
            eprintln!("usage: hollow-parity <produce|produce-mapped|dump|query|bench> ...");
            ExitCode::from(2)
        }
    }
}
