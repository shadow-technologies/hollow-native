// SPDX-License-Identifier: Apache-2.0

//! Sustained refresh: one snapshot, warm-up deltas and measured deltas
//! through the same filesystem consumer as the functional suite.

use std::error::Error;
use std::fs;
use std::path::Path;
use std::time::Instant;

use hollow_native::read::ReadOptions;

use crate::{alloc, args::Args, digest, dump::Session};

pub(crate) fn run(args: &Args) -> Result<(), Box<dyn Error>> {
    args.allow_only(&["blobs", "versions", "warmup", "out"])?;
    let versions = fs::read_to_string(args.require("versions")?)?;
    let warmup = usize::try_from(args.int("warmup", 0)?)?;
    let out = args.require("out")?;
    let mut session = Session::new(Path::new(args.require("blobs")?), ReadOptions::new());
    let mut steps = Vec::new();
    for line in versions.lines() {
        let version = line.parse::<i64>()?;
        let kind = if steps.is_empty() {
            "snapshot"
        } else {
            "delta"
        };
        steps.push((
            version,
            format!("refresh:{version}"),
            format!("{kind}:{version}"),
        ));
    }
    if warmup >= steps.len().saturating_sub(1) {
        return Err("need a snapshot and at least one measured delta after warm-up".into());
    }
    let mut ns = Vec::with_capacity(steps.len() - warmup - 1);
    let mut start = 0;
    for (i, (version, step, transition)) in steps.iter().enumerate() {
        if i == warmup + 1 {
            start = alloc::thread_allocations();
        }
        let now = Instant::now();
        let state = session.apply(step).map_err(|e| e.to_string())?;
        if i > warmup {
            ns.push(now.elapsed().as_nanos());
        }
        if !session.refreshed_to(*version, transition) {
            return Err(format!("expected a single {transition} transition").into());
        }
        if i + 1 == steps.len() {
            let count = alloc::thread_allocations() - start;
            let digest = digest::read_all(&state).0;
            fs::write(
                out,
                format!(
                    r#"{{"ns":{ns:?},"digest":"{digest}","version":{version},"threadAllocations":{count}}}"#
                ),
            )?;
        }
    }
    Ok(())
}
