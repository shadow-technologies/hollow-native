// SPDX-License-Identifier: Apache-2.0

//! `bench --workload W --out FILE [--iterations N] ...`: runs one
//! performance workload and writes its measurements as JSON, as the Go and
//! Java drivers do (`parity/README.md`).

use std::error::Error;
use std::fmt::Write as _;
use std::fs::File;
use std::path::Path;
use std::time::Instant;

use hollow_native::index::{HashIndex, UniqueKeyIndex};
use hollow_native::read::ReadState;

use crate::args::Args;

#[path = "bench_typed.rs"]
mod typed;
#[path = "bench_write.rs"]
mod write;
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
        // Outside the protocol: the typed layer against the by-position API.
        "read-all-typed" => typed::read_all(args, iterations, &mut result)?,
        "populate-typed" => typed::populate(args, iterations, false, &mut result)?,
        "populate-by-position" => typed::populate(args, iterations, true, &mut result)?,
        "primary-key-index" => primary_key_index(args, iterations, &mut result)?,
        "hash-index" => hash_index(args, iterations, &mut result)?,
        "produce" => write::produce(args, iterations, &mut result)?,
        "populate-concurrent" => write::populate_concurrent(args, iterations, &mut result)?,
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
fn apply_deltas(args: &Args, iterations: usize, r: &mut BenchResult) -> Result<(), Box<dyn Error>> {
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
                .map_err(|e| format!("apply delta {delta}: {}", crate::chain(&e)))?;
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

/// The values of the field `--field` of every record of the object type
/// `--type`, read with `read`, null as 0 (as the Go driver reads them).
fn field_values<T>(
    state: &ReadState,
    args: &Args,
    read: impl Fn(&hollow_native::read::ObjectState, u32, usize) -> Option<T>,
    null: T,
) -> Result<Vec<T>, Box<dyn Error>>
where
    T: Copy,
{
    let type_name = args.require("type")?;
    let field = args.require("field")?;
    let objects = state
        .object_type(type_name)
        .ok_or_else(|| format!("no object type {type_name}"))?;
    let index = objects
        .field_index(field)
        .ok_or_else(|| format!("no field {field} in {type_name}"))?;
    Ok(objects
        .populated_ordinals()
        .iter()
        .map(|ordinal| read(objects, ordinal, index).unwrap_or(null))
        .collect())
}

/// Builds a unique key index on `--type`'s `long` field `--field`, then
/// looks up every live key and as many misses (`-key - 1`), on a fresh
/// state per iteration; `indexHeapBytes` is the growth of the live heap
/// across one more build.
fn primary_key_index(
    args: &Args,
    iterations: usize,
    r: &mut BenchResult,
) -> Result<(), Box<dyn Error>> {
    let type_name = args.require("type")?;
    let field = args.require("field")?;
    let mut state = load(args)?;
    let values = field_values(&state, args, |o, ordinal, f| o.read_long(ordinal, f), 0)?;
    // Each key, then a miss.
    let mut keys = Vec::with_capacity(values.len() * 2);
    for key in values {
        keys.extend([key, key.wrapping_neg().wrapping_sub(1)]);
    }
    let mut build = Phase {
        name: "build",
        ops: 1,
        ns: Vec::with_capacity(iterations),
    };
    let mut lookup = Phase {
        name: "lookup",
        ops: keys.len() as u64,
        ns: Vec::with_capacity(iterations),
    };
    for i in 0..iterations {
        if i > 0 {
            // A fresh state per iteration, so no build reuses earlier work.
            drop(state);
            state = load(args)?;
        }
        let start = Instant::now();
        let index = UniqueKeyIndex::new(&state, type_name, [field])?;
        build.ns.push(start.elapsed().as_nanos());
        let start = Instant::now();
        let mut d = 0u64;
        for &key in std::hint::black_box(&keys) {
            let ordinal = index.find(key).map_or(-1, i64::from);
            d = d.wrapping_mul(31).wrapping_add(ordinal as u64);
        }
        lookup.ns.push(start.elapsed().as_nanos());
        r.digest = d;
    }
    // Index memory: a fresh state without the index, then with it. The
    // keys are dead by then, as they are in the Go driver, whose collector
    // has freed them when it measures.
    drop(keys);
    drop(state);
    let state = load(args)?;
    let base = heap_bytes();
    let index = UniqueKeyIndex::new(&state, type_name, [field])?;
    r.heap_bytes = heap_bytes();
    r.counters.push(("indexHeapBytes", r.heap_bytes - base));
    drop(index);
    r.phases.push(build);
    r.phases.push(lookup);
    Ok(())
}

/// Builds a hash index on `--type`'s `int` field `--field`, then queries it
/// once per record, with that record's value, on a fresh state per
/// iteration; `indexHeapBytes` as for the primary key index.
fn hash_index(args: &Args, iterations: usize, r: &mut BenchResult) -> Result<(), Box<dyn Error>> {
    let type_name = args.require("type")?;
    let field = args.require("field")?;
    let mut state = load(args)?;
    let keys: Vec<i32> = field_values(&state, args, |o, ordinal, f| o.read_int(ordinal, f), 0)?;
    let mut build = Phase {
        name: "build",
        ops: 1,
        ns: Vec::with_capacity(iterations),
    };
    let mut lookup = Phase {
        name: "lookup",
        ops: keys.len() as u64,
        ns: Vec::with_capacity(iterations),
    };
    for i in 0..iterations {
        if i > 0 {
            drop(state);
            state = load(args)?;
        }
        let start = Instant::now();
        let index = HashIndex::new(&state, type_name, [field])?;
        build.ns.push(start.elapsed().as_nanos());
        let start = Instant::now();
        let mut d = 0u64;
        for &key in std::hint::black_box(&keys) {
            let matches = index.find_matches(key);
            if matches.is_empty() {
                d = d.wrapping_mul(31).wrapping_add(7);
                continue;
            }
            let sum = matches
                .iter()
                .fold(0u64, |sum, o| sum.wrapping_add(u64::from(o)));
            d = d
                .wrapping_mul(31)
                .wrapping_add(matches.len() as u64)
                .wrapping_mul(31)
                .wrapping_add(sum);
        }
        lookup.ns.push(start.elapsed().as_nanos());
        r.digest = d;
    }
    drop(keys);
    drop(state);
    let state = load(args)?;
    let base = heap_bytes();
    let index = HashIndex::new(&state, type_name, [field])?;
    r.heap_bytes = heap_bytes();
    r.counters.push(("indexHeapBytes", r.heap_bytes - base));
    drop(index);
    r.phases.push(build);
    r.phases.push(lookup);
    Ok(())
}
