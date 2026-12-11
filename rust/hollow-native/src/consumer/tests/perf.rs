// SPDX-License-Identifier: Apache-2.0

//! Measurements of the consumer on the performance comparison's dataset
//! (40,000 `Title` records, three deltas: `go/parity/perf.go`), ignored by
//! default. Run in release, one at a time, with the blobs in
//! `HOLLOW_PERF_DIR`:
//!
//! ```text
//! HOLLOW_PERF_DIR=... cargo test --release -p hollow-native measure_ -- --ignored --nocapture --test-threads=1
//! ```

use std::fs::File;
use std::io::BufReader;

use super::*;
use crate::index::HashIndex;
use crate::test_util::{median_min, perf_dir, thread_cpu_ns};

/// Wall and thread CPU nanoseconds of `f`.
fn timed(f: impl FnOnce()) -> (u64, u64) {
    let cpu = thread_cpu_ns().unwrap_or(0);
    let start = Instant::now();
    f();
    (
        start.elapsed().as_nanos() as u64,
        thread_cpu_ns().unwrap_or(0) - cpu,
    )
}

/// One thread for everything, so that the calling thread's CPU time is the
/// work's.
fn one_thread() -> ReadOptions {
    ReadOptions::new().max_threads(1)
}

/// `Consumer::refresh_to` across the dataset's three deltas against
/// applying the same deltas with `ReadState::apply_delta`.
#[test]
#[ignore = "a measurement: needs HOLLOW_PERF_DIR, run in release"]
fn measure_refresh_against_apply_delta() {
    let dir = perf_dir();
    let rounds = 15;
    let (mut refresh, mut manual) = (Vec::new(), Vec::new());
    let (mut refresh_wall, mut manual_wall) = (Vec::new(), Vec::new());
    for _ in 0..rounds {
        let consumer = Consumer::builder(FilesystemRetriever::new(&dir))
            .read_options(one_thread())
            .build();
        consumer.refresh_to(1).unwrap();
        let (wall, cpu) = timed(|| {
            consumer.refresh_to(4).unwrap();
        });
        refresh.push(cpu);
        refresh_wall.push(wall);
        let checksum = consumer.current().state().checksum();
        drop(consumer);

        let open = |name: &str| BufReader::new(File::open(dir.join(name)).unwrap());
        let first = one_thread().read_snapshot(open("snapshot-1")).unwrap();
        let mut last = None;
        let (wall, cpu) = timed(|| {
            let mut state = first.clone();
            for v in 1..4 {
                state = state
                    .apply_delta(File::open(dir.join(format!("delta-{v}-{}", v + 1))).unwrap())
                    .unwrap();
            }
            last = Some(state);
        });
        manual.push(cpu);
        manual_wall.push(wall);
        assert_eq!(last.unwrap().checksum(), checksum);
    }
    let (r, r_min) = median_min(&mut refresh);
    let (m, m_min) = median_min(&mut manual);
    let (rw, _) = median_min(&mut refresh_wall);
    let (mw, _) = median_min(&mut manual_wall);
    println!(
        "three deltas, cpu median (min): refresh_to {r} ({r_min}) ns, apply_delta {m} ({m_min}) ns; \
         wall medians {rw} and {mw} ns"
    );
}

/// `Consumer::current`, and a `BundleReader` per thread, from four threads
/// while another refreshes back and forth, against the same without
/// refreshes and from one thread.
#[test]
#[ignore = "a measurement: needs HOLLOW_PERF_DIR, run in release"]
fn measure_current_under_refreshes() {
    let dir = perf_dir();
    let consumer = Consumer::builder(FilesystemRetriever::new(&dir)).build();
    consumer.refresh_to(1).unwrap();
    const BATCH: u64 = 1000;
    let run = |readers: usize, refreshing: bool, per_thread: bool| {
        let stop = AtomicBool::new(false);
        let refreshes = AtomicUsize::new(0);
        let batches = thread::scope(|scope| {
            let workers: Vec<_> = (0..readers)
                .map(|_| {
                    scope.spawn(|| {
                        let mut reader = consumer.reader();
                        let mut batches = Vec::new();
                        while !stop.load(Ordering::Relaxed) {
                            let start = Instant::now();
                            if per_thread {
                                for _ in 0..BATCH {
                                    std::hint::black_box(reader.current());
                                }
                            } else {
                                for _ in 0..BATCH {
                                    std::hint::black_box(consumer.current());
                                }
                            }
                            batches.push(start.elapsed().as_nanos() as u64);
                        }
                        batches
                    })
                })
                .collect();
            let writer = refreshing.then(|| {
                scope.spawn(|| {
                    while !stop.load(Ordering::Relaxed) {
                        consumer.refresh_to(4).unwrap();
                        consumer.refresh_to(1).unwrap();
                        refreshes.fetch_add(2, Ordering::Relaxed);
                    }
                })
            });
            thread::sleep(Duration::from_secs(4));
            stop.store(true, Ordering::Relaxed);
            if let Some(writer) = writer {
                writer.join().unwrap();
            }
            workers
                .into_iter()
                .flat_map(|w| w.join().unwrap())
                .collect::<Vec<u64>>()
        });
        let mut batches = batches;
        batches.sort_unstable();
        let at = |q: f64| batches[((batches.len() - 1) as f64 * q) as usize] as f64 / BATCH as f64;
        println!(
            "{} {readers} threads{}: {} calls, ns per call: median {:.1}, p99 {:.1}, max {:.1} \
             (per batch of {BATCH}); {} refreshes",
            if per_thread {
                "BundleReader::current"
            } else {
                "Consumer::current"
            },
            if refreshing {
                " and a refreshing thread"
            } else {
                ""
            },
            batches.len() as u64 * BATCH,
            at(0.5),
            at(0.99),
            at(1.0),
            refreshes.load(Ordering::Relaxed),
        );
    };
    for _ in 0..3 {
        for per_thread in [false, true] {
            run(1, false, per_thread);
            run(4, false, per_thread);
            run(4, true, per_thread);
        }
    }
}

/// A refresh with a unique key index and a hash index attached, built in
/// parallel (the consumer's default) and on one thread, against the same
/// refreshes without attachments.
#[test]
#[ignore = "a measurement: needs HOLLOW_PERF_DIR, run in release"]
fn measure_attachments_in_parallel() {
    let dir = perf_dir();
    let rounds = 11;
    // (attachments, threads) -> wall time of the three one-delta refreshes.
    let mut times: BTreeMap<(bool, usize), Vec<u64>> = BTreeMap::new();
    let mut parts: BTreeMap<&str, Vec<u64>> = BTreeMap::new();
    for _ in 0..rounds {
        for attachments in [false, true] {
            for threads in [1, 4] {
                let consumer = Consumer::builder(FilesystemRetriever::new(&dir))
                    .read_options(ReadOptions::new().max_threads(threads))
                    .build();
                let handles = attachments.then(|| {
                    (
                        consumer.attach_index(|s| UniqueKeyIndex::new(s, "Title", ["id"])),
                        consumer
                            .attach_index(|s| HashIndex::new(s, "Title", ["genres.element.value"])),
                    )
                });
                consumer.refresh_to(1).unwrap();
                let (wall, _) = timed(|| {
                    for v in 2..=4 {
                        consumer.refresh_to(v).unwrap();
                    }
                });
                if let Some((unique, hash)) = &handles {
                    let bundle = consumer.current();
                    assert!(bundle.get(unique).is_ok() && bundle.get(hash).is_ok());
                }
                times.entry((attachments, threads)).or_default().push(wall);
            }
        }
        // Each attachment's update alone, for each delta.
        let consumer = Consumer::builder(FilesystemRetriever::new(&dir)).build();
        let mut previous = consumer.refresh_to(1).unwrap();
        let mut unique = UniqueKeyIndex::new(previous.state(), "Title", ["id"]).unwrap();
        let mut hash = HashIndex::new(previous.state(), "Title", ["genres.element.value"]).unwrap();
        let (mut u, mut h) = (0, 0);
        for v in 2..=4 {
            let bundle = consumer.refresh_to(v).unwrap();
            u += timed(|| unique = unique.updated(bundle.state()).unwrap()).0;
            h += timed(|| hash = hash.updated(bundle.state()).unwrap()).0;
            previous = bundle;
        }
        drop(previous);
        parts.entry("unique key index").or_default().push(u);
        parts.entry("hash index").or_default().push(h);
    }
    for ((attachments, threads), mut walls) in times {
        let (median, min) = median_min(&mut walls);
        println!(
            "three refreshes, attachments {attachments}, max_threads {threads}: wall median {median} ns (min {min})"
        );
    }
    for (name, mut walls) in parts {
        let (median, min) = median_min(&mut walls);
        println!("{name} updated for three deltas: wall median {median} ns (min {min})");
    }
}
