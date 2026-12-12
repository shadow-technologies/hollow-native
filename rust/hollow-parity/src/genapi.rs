// SPDX-License-Identifier: Apache-2.0

//! What the generated-API dump programs call (`dump --api generated`, see
//! `crate::generated`): each program implements [`GeneratedApi`] by
//! reading every record of every type through the handles of the typed API
//! `hollow_native::codegen` generated for its data model, renders fields
//! with the functions below, and hands itself to [`run`], which runs the
//! dump command with this driver's code. The format therefore has one
//! implementation: the generic dump renders fields with the same
//! functions.

use std::fmt::Write as _;
use std::process::ExitCode;

use hollow_native::read::{HollowStr, Ordinal, ReadState, TypeState};
use hollow_native::schema::Schema;

use crate::args::Args;

/// A generated typed API, as a dump program uses it.
pub trait GeneratedApi {
    /// Renders every record of the type `t` of `state` in the ordinal
    /// dump's record format, in ascending ordinal order, reading through
    /// the generated handles, and gives each to `emit` with its ordinal.
    /// Returns `false` for a type the API does not know.
    fn records(
        &self,
        state: &ReadState,
        t: &TypeState,
        emit: &mut dyn FnMut(Ordinal, &str),
    ) -> bool;
}

/// Runs the dump command given by the process's arguments (the flags and
/// steps of `dump`, without `--api`), reading records through `api`.
pub fn run(api: &dyn GeneratedApi) -> ExitCode {
    let args = match Args::parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(err) => {
            eprintln!("generated-API dump: {err}");
            return ExitCode::from(2);
        }
    };
    match crate::dump::run_with(&args, Some(api)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("generated-API dump: {err}");
            ExitCode::FAILURE
        }
    }
}

/// For each field of the state's schema of `t`, the position of the field
/// of that name among `api_fields` (the generated struct's fields, in its
/// schema order), or `None` when the generated API has none.
pub fn field_order(t: &TypeState, api_fields: &[&str]) -> Vec<Option<usize>> {
    match t.schema() {
        Schema::Object(o) => o
            .fields()
            .iter()
            .map(|f| api_fields.iter().position(|name| *name == f.name()))
            .collect(),
        _ => Vec::new(),
    }
}

/// Appends a null.
fn null(line: &mut String) {
    line.push('~');
}

/// Appends an `int`, or `~`.
pub fn push_int(line: &mut String, v: Option<i32>) {
    match v {
        Some(v) => write!(line, "{v}").expect("writing to a String"),
        None => null(line),
    }
}

/// Appends a `long`, or `~`.
pub fn push_long(line: &mut String, v: Option<i64>) {
    match v {
        Some(v) => write!(line, "{v}").expect("writing to a String"),
        None => null(line),
    }
}

/// Appends a `boolean`, or `~`.
pub fn push_bool(line: &mut String, v: Option<bool>) {
    match v {
        Some(v) => write!(line, "{v}").expect("writing to a String"),
        None => null(line),
    }
}

/// Appends a `float` as `f` and its raw bits in hex, or `~`.
pub fn push_float(line: &mut String, v: Option<f32>) {
    match v {
        Some(v) => write!(line, "f{:08x}", v.to_bits()).expect("writing to a String"),
        None => null(line),
    }
}

/// Appends a `double` as `d` and its raw bits in hex, or `~`.
pub fn push_double(line: &mut String, v: Option<f64>) {
    match v {
        Some(v) => write!(line, "d{:016x}", v.to_bits()).expect("writing to a String"),
        None => null(line),
    }
}

/// Appends a `string`, quoted, or `~`.
pub fn push_str(line: &mut String, v: Option<HollowStr<'_>>) {
    match v {
        Some(v) => crate::dump::push_hollow_str(line, v),
        None => null(line),
    }
}

/// Appends `bytes` as `x` and hex, or `~`.
pub fn push_bytes(line: &mut String, v: Option<&[u8]>) {
    match v {
        Some(bytes) => {
            line.push('x');
            for b in bytes {
                write!(line, "{b:02x}").expect("writing to a String");
            }
        }
        None => null(line),
    }
}

/// Appends a reference as `@` and the referenced ordinal, or `~`.
pub fn push_ref(line: &mut String, ordinal: Option<Ordinal>) {
    match ordinal {
        Some(o) => write!(line, "@{o}").expect("writing to a String"),
        None => null(line),
    }
}

/// Appends an element's ordinal, as lists, sets and maps list them.
pub fn push_ordinal(line: &mut String, ordinal: Ordinal) {
    write!(line, "{ordinal}").expect("writing to a String");
}
