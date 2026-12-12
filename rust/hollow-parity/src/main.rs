// SPDX-License-Identifier: Apache-2.0

//! The Rust driver of the parity suite (`parity/README.md`); the commands
//! are in the library, `src/lib.rs`.

#![deny(unsafe_code)]

fn main() -> std::process::ExitCode {
    hollow_parity::main()
}
