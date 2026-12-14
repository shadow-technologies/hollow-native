// SPDX-License-Identifier: Apache-2.0

//! The write workloads of `bench`: `produce` and `populate-concurrent`, as
//! the Go (`bench.go`) and Java (`Bench.java`) drivers define them. The
//! scenario's records are parsed before anything is timed: the measured
//! phases are the library's.

use std::error::Error;
use std::path::Path;
use std::thread;
use std::time::Instant;

use hollow_native::schema::{self, Schema};
use hollow_native::write::WriteState;

use super::{BenchResult, Phase, heap_bytes};
use crate::args::Args;
use crate::ingest::{Ingest, Scratch};
use crate::produce::register;
use crate::scenario::{Record, Scenario};

/// A scenario, its data model and the records of its first cycles, parsed.
struct Input {
    scenario: Scenario,
    schemas: Vec<Schema>,
    cycles: Vec<Vec<Record>>,
}

/// Loads the scenario and parses the records of its first `cycles` cycles.
fn load(args: &Args, cycles: usize) -> Result<Input, Box<dyn Error>> {
    let scenario = Scenario::load(Path::new(args.require("scenario")?))?;
    let schemas = schema::parse_all(&scenario.schema)?;
    let mut records = Vec::new();
    for cycle in scenario.cycles.iter().take(cycles) {
        let mut rs = Vec::new();
        for r in cycle.records()? {
            rs.push(r?.into_owned());
        }
        records.push(rs);
    }
    Ok(Input {
        scenario,
        schemas,
        cycles: records,
    })
}

/// A fresh write state with the data model registered, as the Go driver's
/// `registerTypes`.
fn new_state(scenario: &Scenario, schemas: &[Schema]) -> Result<WriteState, Box<dyn Error>> {
    let state = WriteState::new();
    register(&state, scenario, schemas)?;
    Ok(state)
}

/// Adds `records` from one thread.
fn populate(
    state: &WriteState,
    schemas: &[Schema],
    records: &[Record],
) -> Result<(), Box<dyn Error>> {
    let ingest = Ingest::new(state, schemas)?;
    let mut writer = state.writer();
    let mut scratch = Scratch::default();
    for r in records {
        ingest.add_record(&mut writer, &mut scratch, &r.type_name, &r.data)?;
    }
    Ok(())
}

fn populated_total(state: &WriteState, schemas: &[Schema]) -> u64 {
    schemas
        .iter()
        .map(|s| state.populated_count(s.name()).unwrap_or(0) as u64)
        .sum()
}

/// Populates a write state and writes a snapshot, then populates the next
/// cycle and writes the delta and reverse delta.
pub(super) fn produce(
    args: &Args,
    iterations: usize,
    r: &mut BenchResult,
) -> Result<(), Box<dyn Error>> {
    let Input {
        scenario,
        schemas,
        cycles,
    } = load(args, 2)?;
    let mut snapshot = Phase {
        name: "snapshot-cycle",
        ops: cycles[0].len() as u64,
        ns: Vec::with_capacity(iterations),
    };
    let mut delta = cycles.get(1).map(|c| Phase {
        name: "delta-cycle",
        ops: c.len() as u64,
        ns: Vec::with_capacity(iterations),
    });
    // The parsed input dwarfs the write state: memory is reported as
    // growth over it.
    let base = heap_bytes();
    let mut retained = None;
    for _ in 0..iterations {
        drop(retained.take());
        // A new buffer per iteration, as the Go and Java drivers write
        // into, which is not retained.
        let mut out = Vec::new();
        let mut state = new_state(&scenario, &schemas)?;
        let start = Instant::now();
        populate(&state, &schemas, &cycles[0])?;
        state.write_snapshot(&mut out)?;
        snapshot.ns.push(start.elapsed().as_nanos());
        r.counters.retain(|(n, _)| *n != "snapshotBytes");
        r.counters.push(("snapshotBytes", out.len() as i64));
        r.digest = r
            .digest
            .wrapping_mul(31)
            .wrapping_add(populated_total(&state, &schemas));
        if let Some(delta) = &mut delta {
            out.clear();
            let start = Instant::now();
            state.prepare_for_next_cycle();
            populate(&state, &schemas, &cycles[1])?;
            state.write_delta(&mut out)?;
            let delta_bytes = out.len();
            state.write_reverse_delta(&mut out)?;
            delta.ns.push(start.elapsed().as_nanos());
            r.counters
                .retain(|(n, _)| *n != "deltaBytes" && *n != "reverseDeltaBytes");
            r.counters.push(("deltaBytes", delta_bytes as i64));
            r.counters
                .push(("reverseDeltaBytes", (out.len() - delta_bytes) as i64));
            r.digest = r
                .digest
                .wrapping_mul(31)
                .wrapping_add(populated_total(&state, &schemas));
        }
        retained = Some(state);
    }
    r.heap_bytes = (heap_bytes() - base).max(1);
    drop(retained);
    let input: usize = cycles.iter().map(Vec::len).sum();
    r.counters.push(("inputRecords", input as i64));
    r.phases.push(snapshot);
    r.phases.extend(delta);
    Ok(())
}

/// Populates a write state with the first cycle from one thread, then a
/// fresh one from `--workers` threads that each add a contiguous share of
/// the records, the way a producer populates in parallel. The digest is
/// the number of distinct records, the same however the adds interleave.
pub(super) fn populate_concurrent(
    args: &Args,
    iterations: usize,
    r: &mut BenchResult,
) -> Result<(), Box<dyn Error>> {
    let workers = usize::try_from(args.int("workers", 4)?)
        .ok()
        .filter(|&w| w > 0)
        .ok_or("--workers must be positive")?;
    let Input {
        scenario,
        schemas,
        cycles,
    } = load(args, 1)?;
    let records = &cycles[0];
    let run = |n: usize| -> Result<(u128, u64), Box<dyn Error>> {
        let state = new_state(&scenario, &schemas)?;
        let start = Instant::now();
        let results: Vec<Result<(), String>> = thread::scope(|s| {
            let handles: Vec<_> = (0..n)
                .map(|w| {
                    let share = &records[records.len() * w / n..records.len() * (w + 1) / n];
                    let (state, schemas) = (&state, &schemas);
                    s.spawn(move || populate(state, schemas, share).map_err(|e| e.to_string()))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err("worker panicked".into())))
                .collect()
        });
        let elapsed = start.elapsed().as_nanos();
        for result in results {
            result?;
        }
        let total = populated_total(&state, &schemas);
        Ok((elapsed, total))
    };
    // Phase names are static in the result; the worker count is known only
    // now, and the process ends after the workload.
    let parallel_name: &'static str =
        Box::leak(format!("populate, {workers} workers").into_boxed_str());
    let mut single = Phase {
        name: "populate, 1 worker",
        ops: records.len() as u64,
        ns: Vec::with_capacity(iterations),
    };
    let mut parallel = Phase {
        name: parallel_name,
        ops: records.len() as u64,
        ns: Vec::with_capacity(iterations),
    };
    for _ in 0..iterations {
        let (ns, want) = run(1)?;
        single.ns.push(ns);
        let (ns, got) = run(workers)?;
        parallel.ns.push(ns);
        if got != want {
            return Err(
                format!("concurrent population produced {got} records, sequential {want}").into(),
            );
        }
        r.digest = want;
    }
    r.counters.push(("inputRecords", records.len() as i64));
    r.phases.push(single);
    r.phases.push(parallel);
    Ok(())
}
