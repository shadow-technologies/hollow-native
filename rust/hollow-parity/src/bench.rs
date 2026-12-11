// SPDX-License-Identifier: Apache-2.0

//! `bench --workload W --out FILE [--iterations N] ...`: runs one
//! performance workload and writes its measurements as JSON, as the Go and
//! Java drivers do (`parity/README.md`).

use std::error::Error;
use std::fmt::Write as _;
use std::fs::File;
use std::path::Path;
use std::time::Instant;

use hollow_native::read::ReadState;

use crate::args::Args;
use crate::{alloc, digest};

/// One timed phase: operations per iteration and nanoseconds per iteration.
struct Phase {
    name: &'static str,
    ops: u64,
    ns: Vec<u128>,
}

/// The measurements of a workload.
struct BenchResult {
    workload: String,
    phases: Vec<Phase>,
    counters: Vec<(&'static str, i64)>,
    heap_bytes: i64,
    digest: u64,
}

impl BenchResult {
    fn to_json(&self) -> String {
        let mut out = String::new();
        // Workload and phase names are plain ASCII words: no escaping.
        let _ = write!(out, "{{\"workload\":\"{}\",\"phases\":{{", self.workload);
        for (i, p) in self.phases.iter().enumerate() {
            let ns: Vec<String> = p.ns.iter().map(u128::to_string).collect();
            let sep = if i > 0 { "," } else { "" };
            let _ = write!(
                out,
                "{sep}\"{}\":{{\"ops\":{},\"ns\":[{}]}}",
                p.name,
                p.ops,
                ns.join(",")
            );
        }
        out.push_str("},\"counters\":{");
        for (i, (name, value)) in self.counters.iter().enumerate() {
            let sep = if i > 0 { "," } else { "" };
            let _ = write!(out, "{sep}\"{name}\":{value}");
        }
        let _ = writeln!(
            out,
            "}},\"heapBytes\":{},\"peakRssBytes\":{},\"digest\":\"{}\"}}",
            self.heap_bytes,
            peak_rss(),
            self.digest
        );
        out
    }
}

/// The process's peak resident set size (`VmHWM`), or -1 where `/proc` does
/// not tell.
fn peak_rss() -> i64 {
    let Ok(status) = std::fs::read_to_string("/proc/self/status") else {
        return -1;
    };
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))
        .and_then(|rest| {
            rest.trim()
                .trim_end_matches("kB")
                .trim()
                .parse::<i64>()
                .ok()
        })
        .map_or(-1, |kb| kb * 1024)
}

/// The live heap, in bytes.
fn heap_bytes() -> i64 {
    i64::try_from(alloc::live_bytes()).unwrap_or(i64::MAX)
}

pub(crate) fn run(args: &Args) -> Result<(), Box<dyn Error>> {
    args.allow_only(&[
        "workload",
        "out",
        "iterations",
        "blobs",
        "snapshot",
        "deltas",
        "type",
        "field",
        "scenario",
        "workers",
    ])?;
    let workload = args.require("workload")?;
    let out = args.require("out")?;
    let iterations = usize::try_from(args.int("iterations", 5)?)
        .ok()
        .filter(|&n| n > 0)
        .ok_or("--iterations must be positive")?;
    let mut result = BenchResult {
        workload: workload.to_owned(),
        phases: Vec::new(),
        counters: Vec::new(),
        heap_bytes: -1,
        digest: 0,
    };
    match workload {
        "load-snapshot" => load_snapshot(args, iterations, &mut result)?,
        "apply-deltas" => apply_deltas(args, iterations, &mut result)?,
        "read-all" => read_all(args, iterations, &mut result)?,
        _ => return Err(format!("workload {workload} is not implemented").into()),
    }
    std::fs::write(out, result.to_json())?;
    Ok(())
}

/// Loads `--blobs DIR`/`snapshot-<--snapshot V>`.
fn load(args: &Args) -> Result<ReadState, Box<dyn Error>> {
    let blobs = args.require("blobs")?;
    let version = args.require("snapshot")?;
    let path = Path::new(blobs).join(format!("snapshot-{version}"));
    let file = File::open(&path).map_err(|e| format!("open {}: {e}", path.display()))?;
    Ok(ReadState::read_snapshot(file)?)
}

fn load_snapshot(
    args: &Args,
    iterations: usize,
    r: &mut BenchResult,
) -> Result<(), Box<dyn Error>> {
    let mut phase = Phase {
        name: "load",
        ops: 1,
        ns: Vec::with_capacity(iterations),
    };
    let mut state = None;
    for _ in 0..iterations {
        // The previous state is freed before the next load, as Go and Java
        // let theirs be collected.
        drop(state.take());
        let start = Instant::now();
        let loaded = load(args)?;
        phase.ns.push(start.elapsed().as_nanos());
        state = Some(loaded);
    }
    r.heap_bytes = heap_bytes();
    let state = state.expect("at least one iteration");
    r.digest = digest::read_all(&state).0;
    r.phases.push(phase);
    Ok(())
}

/// Loads `--snapshot` and applies `--deltas A-B,B-C,...` to it, timing the
/// deltas, as many times as `iterations`; reports the heap holding the last
/// state and the `read-all` digest of it.
fn apply_deltas(
    args: &Args,
    iterations: usize,
    r: &mut BenchResult,
) -> Result<(), Box<dyn Error>> {
    let blobs = Path::new(args.require("blobs")?);
    let deltas: Vec<&str> = args.require("deltas")?.split(',').collect();
    let mut phase = Phase {
        name: "apply",
        ops: deltas.len() as u64,
        ns: Vec::with_capacity(iterations),
    };
    let mut state = None;
    for _ in 0..iterations {
        // The previous chain's state is freed first, as Go and Java let
        // theirs be collected.
        drop(state.take());
        let mut current = load(args)?;
        let start = Instant::now();
        for delta in &deltas {
            let path = blobs.join(format!("delta-{delta}"));
            let file = File::open(&path).map_err(|e| format!("open {}: {e}", path.display()))?;
            // The library reads through a buffer of its own.
            current = current
                .apply_delta(file)
                .map_err(|e| format!("apply delta {delta}: {e}"))?;
        }
        phase.ns.push(start.elapsed().as_nanos());
        state = Some(current);
    }
    r.heap_bytes = heap_bytes();
    let state = state.expect("at least one iteration");
    r.digest = digest::read_all(&state).0;
    r.phases.push(phase);
    Ok(())
}

fn read_all(args: &Args, iterations: usize, r: &mut BenchResult) -> Result<(), Box<dyn Error>> {
    let state = load(args)?;
    let mut phase = Phase {
        name: "scan",
        ops: 0,
        ns: Vec::with_capacity(iterations),
    };
    for _ in 0..iterations {
        let start = Instant::now();
        let (d, ops) = digest::read_all(std::hint::black_box(&state));
        phase.ns.push(start.elapsed().as_nanos());
        r.digest = d;
        phase.ops = ops;
    }
    r.heap_bytes = heap_bytes();
    r.phases.push(phase);
    Ok(())
}
