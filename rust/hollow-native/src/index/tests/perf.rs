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

use super::super::Update;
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
    let rounds = 41;
    for paths in [&["id"][..], &["name"][..]] {
        for v in 0..3 {
            let (from, to) = (&states[v], &states[v + 1]);
            let index = UniqueKeyIndex::new(from, "Title", paths).unwrap();
            let changes = to.changes_since(from).unwrap();
            let titles = changes.get("Title").unwrap();
            let (mut update_wall, mut update_cpu, mut build_wall, mut build_cpu) =
                (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            let mut outcome = None;
            for _ in 0..rounds {
                let ((updated, how), wall, cpu) = timed(|| index.update(to).unwrap());
                update_wall.push(wall);
                update_cpu.push(cpu);
                outcome = Some(how);
                let (fresh, wall, cpu) = timed(|| UniqueKeyIndex::new(to, "Title", paths).unwrap());
                build_wall.push(wall);
                build_cpu.push(cpu);
                drop((updated, fresh));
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
            let (uw, uw_min) = median_min(&mut update_wall);
            let (uc, _) = median_min(&mut update_cpu);
            let (bw, bw_min) = median_min(&mut build_wall);
            let (bc, _) = median_min(&mut build_cpu);
            println!(
                "{paths:?} delta {}-{}: removed {} added {} of {}: {outcome:?}; \
                 update cpu {uc} ns wall {uw} (min {uw_min}); rebuild cpu {bc} ns wall {bw} \
                 (min {bw_min}); heap {} vs {}",
                v + 1,
                v + 2,
                titles.removed().len(),
                titles.added().len(),
                root.populated_ordinals().len(),
                updated.approx_heap_size(),
                fresh.approx_heap_size(),
            );
            assert!(outcome.is_some_and(|o| o != Update::Shared));
        }
        // One hop across the three deltas.
        let index = UniqueKeyIndex::new(&states[0], "Title", paths).unwrap();
        let (_, how) = index.update(&states[3]).unwrap();
        println!("{paths:?} hop 1-4: {how:?}");
    }
}
