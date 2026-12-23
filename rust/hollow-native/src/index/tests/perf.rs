// SPDX-License-Identifier: Apache-2.0

//! Measurements on the performance comparison's dataset (40,000 `Title`
//! records, three deltas: `go/parity/perf.go`), ignored by default. Run in
//! release, one at a time, with the blobs in `HOLLOW_PERF_DIR`:
//!
//! ```text
//! HOLLOW_PERF_DIR=... cargo test --release -p hollow-native measure_ -- --ignored --nocapture --test-threads=1
//! ```

use std::fs::File;
use std::io::BufReader;
use std::time::Instant;

use super::super::{Update, unique};
use super::*;
use crate::test_util::{median_min, perf_dir, thread_cpu_ns};

/// The states of the dataset: the snapshot of version 1 and each delta
/// applied in turn.
fn perf_states() -> Vec<ReadState> {
    let dir = perf_dir();
    let open = |name: &str| BufReader::new(File::open(dir.join(name)).unwrap());
    let mut states = vec![ReadState::read_snapshot(open("snapshot-1")).unwrap()];
    for v in 1..4 {
        let next = states[v - 1]
            .apply_delta(open(&format!("delta-{v}-{}", v + 1)))
            .unwrap();
        states.push(next);
    }
    states
}

/// The updates or builds timed together.
const BLOCK: u64 = 15;

/// Times `f` (wall and thread CPU), returning its value.
fn timed<T>(f: impl FnOnce() -> T) -> (T, u64, u64) {
    let cpu = thread_cpu_ns().unwrap_or(0);
    let start = Instant::now();
    let value = f();
    let wall = start.elapsed().as_nanos() as u64;
    (value, wall, thread_cpu_ns().unwrap_or(0) - cpu)
}

/// The incremental update of a unique key index against a rebuild, for each
/// delta of the dataset: CPU per update, the outcome, and the same answers.
#[test]
#[ignore = "a measurement: needs HOLLOW_PERF_DIR, run in release"]
fn measure_unique_key_index_updates() {
    let states = perf_states();
    let rounds = 9;
    for paths in [&["id"][..], &["name"][..]] {
        for v in 0..3 {
            let (from, to) = (&states[v], &states[v + 1]);
            let index = UniqueKeyIndex::new(from, "Title", paths).unwrap();
            let changes = to.changes_since(from).unwrap();
            let titles = changes.get("Title").unwrap();
            // As shipped, forced incremental, and a rebuild, interleaved by
            // blocks of `BLOCK` (the thread CPU clock counts milliseconds
            // on some machines).
            let mut walls: [Vec<u64>; 3] = Default::default();
            let mut cpus: [Vec<u64>; 3] = Default::default();
            let mut outcome = None;
            for _ in 0..rounds {
                let (how, wall, cpu) = timed(|| {
                    (0..BLOCK)
                        .fold(None, |_, _| Some(index.update(to).unwrap().1))
                        .unwrap()
                });
                outcome = Some(how);
                walls[0].push(wall / BLOCK);
                cpus[0].push(cpu / BLOCK);
                unique::cost::ignore(true);
                let (forced, wall, cpu) = timed(|| {
                    (0..BLOCK)
                        .fold(None, |_, _| Some(index.update(to).unwrap().1))
                        .unwrap()
                });
                unique::cost::ignore(false);
                assert_eq!(forced, Update::Incremental);
                walls[1].push(wall / BLOCK);
                cpus[1].push(cpu / BLOCK);
                let (_, wall, cpu) = timed(|| {
                    for _ in 0..BLOCK {
                        drop(UniqueKeyIndex::new(to, "Title", paths).unwrap());
                    }
                });
                walls[2].push(wall / BLOCK);
                cpus[2].push(cpu / BLOCK);
            }
            // The same answers.
            let (updated, _) = index.update(to).unwrap();
            let fresh = UniqueKeyIndex::new(to, "Title", paths).unwrap();
            let root = to.object_type("Title").unwrap();
            for o in root.populated_ordinals() {
                let key = updated.record_key(o).unwrap();
                assert_eq!(key, fresh.record_key(o).unwrap());
                let probes: Vec<Probe> = key
                    .into_iter()
                    .zip(fresh.field_types())
                    .map(|(v, t)| super::updates::probe(v, t))
                    .collect();
                let values: Vec<KeyValue<'_>> = probes.iter().map(Probe::key_value).collect();
                assert_eq!(updated.find(&values[..]), fresh.find(&values[..]));
            }
            assert_eq!(
                updated.duplicate_keys().count(),
                fresh.duplicate_keys().count()
            );
            let stats: Vec<String> = ["updated", "incremental", "rebuild"]
                .iter()
                .zip(walls.iter_mut().zip(cpus.iter_mut()))
                .map(|(name, (wall, cpu))| {
                    let (w, w_min) = median_min(wall);
                    let (c, _) = median_min(cpu);
                    format!("{name}: cpu {c} ns, wall {w} (min {w_min})")
                })
                .collect();
            println!(
                "{paths:?} delta {}-{}: removed {} added {} of {}: {outcome:?}; {}",
                v + 1,
                v + 2,
                titles.removed().len(),
                titles.added().len(),
                root.populated_ordinals().len(),
                stats.join("; "),
            );
            assert!(outcome.is_some_and(|o| o != Update::Shared));
        }
        // One hop across the three deltas.
        let index = UniqueKeyIndex::new(&states[0], "Title", paths).unwrap();
        let (_, how) = index.update(&states[3]).unwrap();
        println!("{paths:?} hop 1-4: {how:?}");
    }
}

/// Direct hash lookups of one and many results on the same records.
#[test]
#[ignore = "a measurement: run in release"]
fn measure_hash_match_iteration() {
    use crate::{schema, write::WriteState};
    use std::hint::black_box;

    let mut state = WriteState::new();
    for s in schema::parse_all("Title { int id; int year; }").unwrap() {
        state.add_type(s).unwrap();
    }
    let title = state.object_type("Title").unwrap();
    {
        let mut w = state.writer();
        for id in 0..40_000 {
            w.object(&title)
                .set_int(0, id)
                .set_int(1, id % 120)
                .add()
                .unwrap();
        }
    }
    let mut b = Vec::new();
    state.write_snapshot(&mut b).unwrap();
    let snapshot = ReadState::read_snapshot(&b[..]).unwrap();
    for (field, times, limit) in [("year", 1500u64, 120i32), ("id", 50, 40_000)] {
        let index = HashIndex::new(&snapshot, "Title", [field]).unwrap();
        let start = Instant::now();
        let mut total = 0u64;
        for _ in 0..times {
            for k in 0..limit {
                let n = black_box(&index)
                    .find_matches(k)
                    .iter()
                    .map(u64::from)
                    .sum::<u64>();
                total += black_box(n);
            }
        }
        let queries = times * limit as u64;
        let ns = start.elapsed().as_nanos() as f64 / queries as f64;
        assert_eq!(total, times * 39_999 * 40_000 / 2);
        println!("BenchmarkRustHash_{field} {queries} {ns:.3} ns/op");
    }
}
