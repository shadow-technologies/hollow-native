// SPDX-License-Identifier: Apache-2.0

//! The ordinal map's tests, ported from Go's `ordinalmap_test.go`: each
//! encodes a property of Java's `ByteArrayOrdinalMap` or a bug Go's map had.

use std::collections::HashMap;
use std::sync::{Barrier, Mutex};
use std::thread;

use super::*;

fn assign(m: &OrdinalMap, bytes: &[u8]) -> (u32, bool) {
    m.assign(bytes, &Populated::default())
        .expect("ordinals left")
}

fn marked(m: &OrdinalMap, bytes: &[u8], populated: &Populated) -> u32 {
    m.assign(bytes, populated).expect("ordinals left").0
}

/// Checks a map populated from empty with `records`, `records[i]` under
/// `ordinals[i]`: every record holds its own ordinal, is indexed once and is
/// marked in `populated`, and no ordinal was handed out without ending up
/// holding one of the records, so the ordinals are exactly 0 to n-1. The map
/// is frozen and thawed again (keeping every record) to read it by ordinal.
fn check(m: &mut OrdinalMap, populated: &Populated, records: &[Vec<u8>], ordinals: &[u32]) {
    let n = records.len();
    let mut seen = HashMap::new();
    for (i, &o) in ordinals.iter().enumerate() {
        if let Some(j) = seen.insert(o, i) {
            panic!("records {j} and {i} share ordinal {o}");
        }
        assert_eq!(m.get(&records[i]), Some(o), "lookup of record {i}");
        assert!(
            populated.contains(o),
            "ordinal {o} of record {i} is not populated"
        );
    }
    assert_eq!(m.indexed(), n, "records indexed");
    assert_eq!(populated.count(), n, "ordinals populated");
    assert_eq!(m.next_ordinal() as usize, n, "next ordinal");
    assert_eq!(m.free_count(), 0, "free ordinals");
    let frozen = m.freeze();
    assert_eq!(frozen.len(), n, "highest ordinal + 1");
    for (i, &o) in ordinals.iter().enumerate() {
        assert_eq!(frozen.record(o), Some(&records[i][..]), "ordinal {o}");
    }
    m.thaw(&frozen, &populated.to_bitset());
}

fn record(i: usize) -> Vec<u8> {
    format!("record {i}").into_bytes()
}

#[test]
fn deduplicates() {
    let m = OrdinalMap::default();
    assert_eq!(assign(&m, b"alpha"), (0, true));
    assert_eq!(assign(&m, b"beta"), (1, true));
    assert_eq!(assign(&m, b"alpha"), (0, false));
    assert_eq!(m.get(b"beta"), Some(1));
    assert_eq!(m.get(b"gamma"), None);
    // The empty record is a record like any other.
    assert_eq!(assign(&m, b""), (2, true));
    assert_eq!(m.get(b""), Some(2));
}

#[test]
fn grows() {
    let mut m = OrdinalMap::default();
    let n = 200_000;
    let big = vec![b'x'; 4 * PAGE_MAX]; // larger than any page
    let rec = |i: usize| {
        let mut r = record(i);
        if i == n / 2 {
            r.extend_from_slice(&big);
        }
        r
    };
    for i in 0..n {
        assert_eq!(assign(&m, &rec(i)), (i as u32, true), "record {i}");
    }
    for i in 0..n {
        assert_eq!(m.get(&rec(i)), Some(i as u32), "record {i} after growth");
    }
    let frozen = m.freeze();
    assert_eq!(frozen.len(), n);
    for i in 0..n {
        assert_eq!(frozen.record(i as u32), Some(&rec(i)[..]));
    }
}

/// Records whose 32-bit hashes collide are still told apart by their bytes,
/// before and after compaction.
#[test]
fn hash_collisions() {
    let mut seen = HashMap::new();
    let (a, b) = (0..)
        .find_map(|i| {
            let rec = format!("k{i}").into_bytes();
            seen.insert(hash(&rec), rec.clone())
                .map(|other| (other, rec))
        })
        .unwrap();
    let mut m = OrdinalMap::default();
    let (oa, _) = assign(&m, &a);
    let (ob, added) = assign(&m, &b);
    assert!(added && oa != ob, "colliding records share ordinal {oa}");
    assert_eq!((m.get(&a), m.get(&b)), (Some(oa), Some(ob)));
    let mut keep = BitSet::new();
    keep.set(oa as usize);
    keep.set(ob as usize);
    let frozen = m.freeze();
    m.thaw(&frozen, &keep);
    assert_eq!((m.get(&a), m.get(&b)), (Some(oa), Some(ob)));
}

/// Free ordinals below the highest kept one are reused smallest first, then
/// new ones follow (Java's `FreeOrdinalTracker`, sorted).
#[test]
fn compaction_frees_ordinals_smallest_first() {
    let mut m = OrdinalMap::default();
    for i in 0..6u8 {
        assign(&m, &[i]);
    }
    let mut keep = BitSet::new();
    keep.set(1);
    keep.set(4);
    let frozen = m.freeze();
    m.thaw(&frozen, &keep);
    assert_eq!(
        (m.get(&[0]), m.get(&[1]), m.get(&[4])),
        (None, Some(1), Some(4))
    );
    for want in [0, 2, 3, 5, 6] {
        assert_eq!(assign(&m, &[100 + want as u8]).0, want);
    }
}

/// Many threads add overlapping records, each in its own order, growing the
/// tables and splitting the map while they run: every distinct record gets
/// one ordinal, ordinals are dense and the population marks exactly them.
#[test]
fn concurrent_adds_are_dense() {
    for split_early in [false, true] {
        let mut m = OrdinalMap::default();
        let populated = Populated::default();
        let (threads, n) = (16, 20_000);
        let records: Vec<Vec<u8>> = (0..n).map(record).collect();
        let got: Vec<Vec<u32>> = thread::scope(|s| {
            let handles: Vec<_> = (0..threads)
                .map(|t| {
                    let (m, populated, records) = (&m, &populated, &records);
                    s.spawn(move || {
                        let mut got = vec![0; n];
                        for k in 0..n {
                            let i = (k * 7919 + t * 104_729) % n; // a permutation per thread
                            got[i] = marked(m, &records[i], populated);
                            if split_early && t == 0 && k == 100 {
                                m.split();
                            }
                        }
                        got
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert!(
            m.is_split(),
            "split_early={split_early}: the map did not split"
        );
        for g in &got[1..] {
            assert_eq!(g, &got[0], "threads disagree on an ordinal");
        }
        check(&mut m, &populated, &records, &got[0]);
        // A compaction after a concurrent cycle keeps every record under
        // its ordinal; with this many records the map stays split.
        let frozen = m.freeze();
        m.thaw(&frozen, &populated.to_bitset());
        assert!(m.is_split());
        check(&mut m, &populated, &records, &got[0]);
    }
}

/// A map populated from one thread never splits, so it works, and costs, as
/// a single-threaded map.
#[test]
fn one_thread_stays_unsplit() {
    let m = OrdinalMap::default();
    let populated = Populated::default();
    for i in 0..10_000 {
        assert_eq!(marked(&m, &record(i), &populated), i as u32);
    }
    assert!(!m.is_split());
}

/// Records below the large-record threshold but larger than the page the
/// arena would allocate next, at every point of the page growth sequence:
/// the page must hold them (a bug of Go's arena).
#[test]
fn record_larger_than_the_next_page() {
    for size in [
        PAGE_MIN - 1,
        PAGE_MIN,
        PAGE_MIN + 1,
        3 * PAGE_MIN,
        LARGE - 10,
        LARGE - 6,
        LARGE - 5,
        LARGE,
        LARGE + 1,
    ] {
        let mut m = OrdinalMap::default();
        let mut want = Vec::new();
        for i in 0..40u8 {
            // Alternate small and large records so that a large one often
            // arrives when the current page is nearly full.
            let n = if i % 2 == 0 { 7 } else { size };
            let rec = vec![i + 1; n];
            assert_eq!(assign(&m, &rec).0 as usize, want.len(), "size {size}");
            want.push(rec);
        }
        let frozen = m.freeze();
        for (o, rec) in want.iter().enumerate() {
            assert_eq!(
                frozen.record(o as u32),
                Some(&rec[..]),
                "size {size}: ordinal {o}"
            );
        }
    }
}

/// Records of every size around the arena's page sizes and large-record
/// threshold, from many threads, over cycles of compaction: the map splits
/// under contention, returns to one stripe when compaction finds it small,
/// and splits again; every record keeps one ordinal and reads back intact.
#[test]
fn concurrent_boundary_sizes_over_cycles() {
    let mut sizes = Vec::new();
    for b in [0, 1, 127, 128, PAGE_MIN, LARGE, PAGE_MAX / 2, PAGE_MAX] {
        for d in 0..5 {
            if let Some(n) = (b + d).checked_sub(2 + 5) {
                sizes.push(n); // less the entry's hash and length
            }
        }
    }
    let rec = |cycle: u8, i: usize| {
        let n = if i < 3 * sizes.len() {
            sizes[i % sizes.len()]
        } else {
            5 + i % 20
        };
        let mut r: Vec<u8> = (0..n).map(|k| (i + k) as u8).collect();
        // Some records survive every cycle, the others change.
        if i % 3 != 0 {
            r.push(cycle);
        }
        r.extend_from_slice(&(i as u32).to_be_bytes());
        r
    };
    let mut m = OrdinalMap::default();
    let threads = 8;
    for cycle in 0..4u8 {
        let count = if cycle == 2 { 40 } else { UNSPLIT_BELOW + 1000 };
        let populated = Populated::default();
        let got: Vec<Vec<u32>> = thread::scope(|s| {
            let handles: Vec<_> = (0..threads)
                .map(|t| {
                    let (m, populated, rec) = (&m, &populated, &rec);
                    s.spawn(move || {
                        let mut got = vec![0; count];
                        for k in 0..count {
                            let i = (k * 31 + t * 7) % count;
                            got[i] = marked(m, &rec(cycle, i), populated);
                            if t == 0 && k == 30 {
                                m.split(); // mid-cycle, contended or not
                            }
                        }
                        got
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for g in &got[1..] {
            assert_eq!(g, &got[0], "cycle {cycle}: threads disagree");
        }
        assert!(m.is_split(), "cycle {cycle}: the map did not split");
        let mut seen = HashMap::new();
        for (i, &o) in got[0].iter().enumerate() {
            assert!(
                seen.insert(o, i).is_none(),
                "cycle {cycle}: ordinal {o} shared"
            );
            assert!(populated.contains(o));
        }
        assert_eq!(populated.count(), count, "cycle {cycle}");
        let frozen = m.freeze();
        for (i, &o) in got[0].iter().enumerate() {
            assert_eq!(
                frozen.record(o),
                Some(&rec(cycle, i)[..]),
                "cycle {cycle}: record {i}"
            );
        }
        m.thaw(&frozen, &populated.to_bitset());
        assert_eq!(
            m.is_split(),
            cycle != 2,
            "cycle {cycle}: split after compaction"
        );
        for (i, &o) in got[0].iter().enumerate() {
            assert_eq!(
                m.get(&rec(cycle, i)),
                Some(o),
                "cycle {cycle}: record {i} lost"
            );
        }
    }
}

/// Threads add the same few new records at once, from a map whose stripe
/// they all contend for: one ordinal per record, and no ordinal left unused
/// below the ones assigned (Go's map took an ordinal before it knew it had
/// room, then gave it back while other threads raced past it; its version
/// of this test failed in 25 to 55% of runs).
#[test]
fn racing_adds_of_the_same_new_records_stay_dense() {
    let rounds = 1000;
    let threads = 8;
    for round in 0..rounds {
        let existing = 8usize << (round % 6);
        let fresh = 1 + round / 6 % 4;
        let mut m = OrdinalMap::default();
        let populated = Populated::default();
        let records: Vec<Vec<u8>> = (0..existing + fresh).map(record).collect();
        let mut ordinals: Vec<u32> = records[..existing]
            .iter()
            .map(|r| marked(&m, r, &populated))
            .collect();
        let start = Barrier::new(threads);
        let got: Vec<Vec<u32>> = thread::scope(|s| {
            let handles: Vec<_> = (0..threads)
                .map(|t| {
                    let (m, populated, records, start) = (&m, &populated, &records, &start);
                    s.spawn(move || {
                        start.wait();
                        let mut got = vec![0; fresh];
                        for k in 0..fresh {
                            let i = (k + t) % fresh;
                            got[i] = marked(m, &records[existing + i], populated);
                        }
                        got
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for g in &got[1..] {
            assert_eq!(g, &got[0], "round {round}");
        }
        ordinals.extend_from_slice(&got[0]);
        check(&mut m, &populated, &records, &ordinals);
    }
}

/// The interleaving that left a hole in Go's map: thread A adds record b and
/// is held up while taking an ordinal (here, by the free list's lock), and
/// another thread adds b meanwhile. Both must get one ordinal and the holes
/// must be filled smallest first, with none left behind.
#[test]
fn an_add_held_up_taking_an_ordinal_leaves_no_hole() {
    let mut m = OrdinalMap::default();
    for i in 0..4 {
        assign(&m, &record(i));
    }
    let mut keep = BitSet::new();
    keep.set(0);
    keep.set(3);
    let frozen = m.freeze();
    m.thaw(&frozen, &keep); // ordinals 1 and 2 are free
    let populated = Populated::from_bitset(&keep);
    let b = b"b".to_vec();
    let held = lock(&m.free);
    let (a, other) = thread::scope(|s| {
        let a = s.spawn(|| marked(&m, &b, &populated));
        // Give A time to block on the free list with its stripe locked;
        // the other add of b then waits for that stripe.
        thread::sleep(std::time::Duration::from_millis(20));
        let other = s.spawn(|| marked(&m, &b, &populated));
        thread::sleep(std::time::Duration::from_millis(20));
        drop(held);
        (a.join().unwrap(), other.join().unwrap())
    });
    assert_eq!((a, other), (1, 1), "b's ordinals");
    assert_eq!(assign(&m, b"c").0, 2, "the next hole");
    assert_eq!(assign(&m, b"d").0, 4, "then a new ordinal");
}

/// After a compaction freed every other ordinal, threads add the records
/// kept and new ones at once: kept records keep their ordinals, new ones take
/// the free ordinals and then new ones, and the ordinals stay dense.
#[test]
fn concurrent_adds_reuse_free_ordinals() {
    let rounds = 600;
    let threads = 8;
    for round in 0..rounds {
        let n = 16usize << (round % 6);
        let mut m = OrdinalMap::default();
        let mut keep = BitSet::new();
        let mut records = Vec::new();
        let mut kept_ordinals = Vec::new();
        for i in 0..n {
            let rec = format!("old {i}").into_bytes();
            let (o, _) = assign(&m, &rec);
            if i % 2 == 0 {
                keep.set(o as usize);
                records.push(rec);
                kept_ordinals.push(o);
            }
        }
        let frozen = m.freeze();
        m.thaw(&frozen, &keep);
        let (kept, holes) = (records.len(), m.free_count());
        records.extend((0..holes + round % 5).map(|i| format!("new {i}").into_bytes()));
        let populated = Populated::default();
        let start = Barrier::new(threads);
        let got: Vec<Vec<u32>> = thread::scope(|s| {
            let handles: Vec<_> = (0..threads)
                .map(|t| {
                    let (m, populated, records, start) = (&m, &populated, &records, &start);
                    s.spawn(move || {
                        start.wait();
                        let len = records.len();
                        let mut got = vec![0; len];
                        for k in 0..len {
                            // 7919 is a prime above len: a permutation.
                            let i = (k * 7919 + t * 104_729) % len;
                            got[i] = marked(m, &records[i], populated);
                        }
                        got
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for g in &got[1..] {
            assert_eq!(g, &got[0], "round {round}");
        }
        assert_eq!(
            &got[0][..kept],
            &kept_ordinals[..],
            "round {round}: kept records moved"
        );
        check(&mut m, &populated, &records, &got[0]);
    }
}

/// A new record that needs an ordinal beyond Hollow's 29 bits is refused
/// before anything is stored or marked, as Java's `assignOrdinal` checks
/// before assigning; an existing record is still found.
#[test]
fn a_full_map_refuses_new_records_and_stores_nothing() {
    let m = OrdinalMap::default();
    let populated = Populated::default();
    assert_eq!(marked(&m, b"one", &populated), 0);
    m.set_next_ordinal(MAX_ORDINAL + 1);
    let errors = Mutex::new(0);
    thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                for i in 0..100 {
                    if m.assign(format!("new {i}").as_bytes(), &populated) == Err(Full) {
                        *errors.lock().unwrap() += 1;
                    }
                }
            });
        }
    });
    assert_eq!(*errors.lock().unwrap(), 400);
    assert_eq!(m.next_ordinal(), MAX_ORDINAL + 1);
    assert_eq!(m.get(b"new 1"), None);
    assert_eq!(populated.count(), 1);
    assert_eq!(marked(&m, b"one", &populated), 0);
    // The last ordinal is still usable.
    m.set_next_ordinal(MAX_ORDINAL);
    assert_eq!(marked(&m, b"last", &populated), MAX_ORDINAL);
    assert!(m.assign(b"beyond", &populated).is_err());
}

/// Restoring puts records under given ordinals; a duplicate is stored but
/// not indexed, and the holes are free, smallest first.
#[test]
fn puts_keep_ordinals_and_holes() {
    let mut m = OrdinalMap::default();
    m.put(5, b"five");
    m.put(2, b"two");
    m.put(7, b"two"); // a duplicate of 2
    m.finish_puts();
    assert_eq!(m.get(b"two"), Some(2));
    assert_eq!(m.free_count(), 5); // 0, 1, 3, 4, 6
    let frozen = m.freeze();
    assert_eq!(frozen.record(7), Some(&b"two"[..]));
    assert_eq!(frozen.record(3), None);
    let mut keep = BitSet::new();
    for o in [2, 5, 7] {
        keep.set(o);
    }
    m.thaw(&frozen, &keep);
    assert_eq!(m.get(b"two"), Some(2));
    for want in [0, 1, 3, 4, 6, 8] {
        assert_eq!(assign(&m, format!("n{want}").as_bytes()).0, want);
    }
}

#[test]
fn hash_spreads_over_stripes_and_buckets() {
    let mut stripes = [0usize; STRIPES];
    let mut low = [0usize; 256];
    for i in 0..64_000 {
        let tag = hash(&record(i));
        stripes[stripe_of(tag)] += 1;
        low[(tag & 255) as usize] += 1;
    }
    assert!(
        stripes.iter().all(|&n| (1_500..2_500).contains(&n)),
        "{stripes:?}"
    );
    assert!(low.iter().all(|&n| (150..350).contains(&n)), "{low:?}");
}

/// Compaction moves a record to a lower ordinal (`relocate`), keeping the
/// old slot's bytes, unindexed, for the reverse delta. A map split after
/// that (by records added concurrently in the same cycle) must index what
/// the map indexed: it re-put stripe 0's slots in slot order, so the old
/// slot, stored first, was indexed again, and the record added again went
/// back to its old ordinal, which the cycle had removed, beside its copy
/// at the new one.
#[test]
fn a_split_after_a_relocation_keeps_the_moved_records() {
    // Records at ordinals 0 to 39 but 3, a hole (as a restored state has).
    let mut m = OrdinalMap::default();
    let records: Vec<Vec<u8>> = (0..40).map(record).collect();
    for (i, r) in records.iter().enumerate().filter(|&(i, _)| i != 3) {
        m.put(i as u32, r);
    }
    m.finish_puts();
    // Compaction moves the highest record into the hole.
    m.relocate(&[(39, 3)]);
    assert_eq!(m.get(&records[39]), Some(3));
    assert!(!m.is_split());
    m.split();
    assert!(m.is_split());
    assert_eq!(m.get(&records[39]), Some(3), "after the split");
    for (i, r) in records.iter().enumerate().take(39).filter(|&(i, _)| i != 3) {
        assert_eq!(m.get(r), Some(i as u32), "record {i}");
    }
    // Adding the moved record again finds it where it moved.
    assert_eq!(assign(&m, &records[39]), (3, false));
}
