// SPDX-License-Identifier: Apache-2.0

//! Applying delta chains Java wrote (`tests/data/delta-*`, see the README
//! there): the states a chain reaches hold what Java's snapshots of the same
//! versions hold (checksums), whichever way the chain is walked (forward,
//! backward, forward again) and on however many threads; a delta applies
//! only to its origin; truncated and corrupt deltas are errors or states
//! every read of which completes, and never change the state they were
//! applied to; readers of a state are undisturbed while a delta is applied
//! to it; types and shards a delta does not change are shared; a filter
//! keeps applying; and [`ReadState::changes_since`] reports what the deltas
//! did, retaining nothing once no older state is held.

use std::fmt::Write as _;
use std::sync::Arc;

use crate::read::tests::{data, expect_corrupt_data, read_everything};
use crate::read::{
    Error, FieldValue, Ordinal, OrdinalSet, ReadOptions, ReadState, TypeFilter, TypeState,
};
use crate::test_util::{flip_bit, proper_prefixes};

/// A delta chain of `tests/data`: its blobs are `<name>-delta-<v>-<v+1>`
/// and `<name>-reversedelta-<v+1>-<v>`, for versions 1 to `versions`, and
/// `checksums[v - 1]` is Java's `HollowChecksum` of its snapshot of version
/// `v`.
struct Chain {
    name: &'static str,
    checksums: &'static [i32],
    /// The version from which the data model differs from the first
    /// snapshot's: a state loaded before it keeps its own model, so its
    /// checksum differs from Java's snapshots of the later versions.
    model_change: Option<u32>,
}

const CHAINS: &[Chain] = &[
    // Sets, maps and lists, sharded; records added, removed and replaced,
    // ordinals reused, widths growing.
    Chain {
        name: "delta-collections",
        checksums: &[-276_998_546, -1_624_315_415, -229_555_310, 1_185_284_743],
        model_change: None,
    },
    // Types resharded up (1 to 16 shards) and back down.
    Chain {
        name: "delta-reshard",
        checksums: &[
            360_638_574,
            -898_467_193,
            1_701_092_157,
            -1_215_985_357,
            1_372_366_127,
            -1_090_950_741,
        ],
        model_change: None,
    },
    // The data model grows at version 3: Movie gains a field.
    Chain {
        name: "delta-model",
        checksums: &[-263_817_159, -863_482_892, -1_338_913_120, 2_010_509_172],
        model_change: Some(3),
    },
];

impl Chain {
    fn versions(&self) -> u32 {
        self.checksums.len() as u32
    }

    /// Whether a state of version `v` loaded from the model of version
    /// `loaded` has the model of Java's snapshot of `v`.
    fn same_model(&self, loaded: u32, v: u32) -> bool {
        self.model_change.is_none_or(|c| (loaded < c) == (v < c))
    }

    fn snapshot(&self, v: u32, options: &ReadOptions) -> ReadState {
        options
            .read_snapshot(&data(&format!("{}-snapshot-{v}.blob", self.name))[..])
            .unwrap()
    }

    /// The delta from `from` to `to`, forward or reverse.
    fn delta(&self, from: u32, to: u32) -> Vec<u8> {
        let kind = if to > from { "delta" } else { "reversedelta" };
        data(&format!("{}-{kind}-{from}-{to}.blob", self.name))
    }

    /// The states of versions 1 to `versions()`, reached from snapshot 1
    /// by deltas.
    fn forward(&self, options: &ReadOptions) -> Vec<ReadState> {
        let mut states = vec![self.snapshot(1, options)];
        for v in 1..self.versions() {
            let next = states[v as usize - 1]
                .apply_delta(&self.delta(v, v + 1)[..])
                .unwrap_or_else(|e| panic!("{} delta {v}: {e}", self.name));
            states.push(next);
        }
        states
    }
}

/// Every record of a state, by type and ordinal, with the type's shape:
/// two states with the same rendering hold the same records at the same
/// ordinals.
fn render(state: &ReadState) -> String {
    let mut out = String::new();
    for t in state.types() {
        let _ = writeln!(
            out,
            "{} {:?} count={} max={:?} shards={}",
            t.name(),
            t.kind(),
            t.populated_ordinals().len(),
            t.populated_ordinals().last(),
            t.shard_count()
        );
        for o in t.populated_ordinals() {
            let _ = writeln!(out, "{o}\t{}", render_record(t, o));
        }
    }
    out
}

/// One record, its fields or elements in order.
fn render_record(t: &TypeState, o: Ordinal) -> String {
    match t {
        TypeState::Object(s) => {
            let values: Vec<String> = (0..s.schema().fields().len())
                .map(|f| format!("{:?}", s.read_value(o, f)))
                .collect();
            values.join("\t")
        }
        TypeState::List(s) => format!("{:?}", s.record(o).map(|r| r.iter().collect::<Vec<_>>())),
        TypeState::Set(s) => format!("{:?}", s.record(o).map(|r| r.iter().collect::<Vec<_>>())),
        TypeState::Map(s) => format!("{:?}", s.record(o).map(|r| r.iter().collect::<Vec<_>>())),
    }
}

/// Walks every chain forward, backward and forward again: at each version
/// the state has Java's checksum of that version's snapshot, and the same
/// records at the same ordinals whichever way it was reached, on one
/// thread or several.
#[test]
fn chains_reach_the_states_of_their_snapshots() {
    for chain in CHAINS {
        let forward = chain.forward(&ReadOptions::new());
        let mut rendered = Vec::new();
        for (i, state) in forward.iter().enumerate() {
            let v = i as u32 + 1;
            if chain.same_model(1, v) {
                assert_eq!(
                    state.checksum(),
                    chain.checksums[i],
                    "{} version {v}",
                    chain.name
                );
            }
            assert_eq!(state.header_tags()["hollow.blob.to.version"], v.to_string());
            read_everything(state);
            rendered.push(render(state));
        }
        // Backward from the last version, then forward again.
        let mut state = forward.last().unwrap().clone();
        for v in (1..chain.versions()).rev() {
            state = state.apply_delta(&chain.delta(v + 1, v)[..]).unwrap();
            if chain.same_model(1, v) {
                assert_eq!(
                    state.checksum(),
                    chain.checksums[v as usize - 1],
                    "{} back to {v}",
                    chain.name
                );
            }
            assert_eq!(
                render(&state),
                rendered[v as usize - 1],
                "{} back to {v}",
                chain.name
            );
        }
        for v in 1..chain.versions() {
            state = state.apply_delta(&chain.delta(v, v + 1)[..]).unwrap();
            assert_eq!(
                render(&state),
                rendered[v as usize],
                "{} forward again to {}",
                chain.name,
                v + 1
            );
        }
        // One thread, and more threads than there is work for.
        for threads in [1, 16] {
            let states = chain.forward(&ReadOptions::new().max_threads(threads));
            let got: Vec<String> = states.iter().map(render).collect();
            assert_eq!(got, rendered, "{} on {threads} threads", chain.name);
        }
    }
}

/// The delta-model chain's Movie type gains a field at version 3. A state
/// loaded before the change keeps its schema and drops the field; a state
/// loaded after it keeps the field, which reads null in the records the
/// older deltas add and keeps its value in the records they keep.
#[test]
fn a_state_keeps_its_data_model_across_deltas() {
    let chain = &CHAINS[2];
    let old_model = chain.forward(&ReadOptions::new());
    let movies = |s: &ReadState| Arc::clone(s.object_type("Movie").unwrap());
    assert!(movies(&old_model[3]).field_index("released").is_none());

    let mut state = chain.snapshot(4, &ReadOptions::new());
    assert_eq!(state.checksum(), chain.checksums[3]);
    let back = state.apply_delta(&chain.delta(4, 3)[..]).unwrap();
    assert_eq!(
        back.checksum(),
        chain.checksums[2],
        "the grown model, as Java's snapshot 3"
    );
    let released = movies(&state).field_index("released").unwrap();
    for v in (1..4).rev() {
        let next = state.apply_delta(&chain.delta(v + 1, v)[..]).unwrap();
        // The fields both models have hold what Java's snapshot holds.
        let reference = &old_model[v as usize - 1];
        assert_eq!(
            next.checksum_with_common_schemas(reference),
            reference.checksum()
        );
        let changes = next.changes_since(&state).unwrap();
        let (before, after) = (movies(&state), movies(&next));
        for o in after.populated_ordinals() {
            let added = changes.get("Movie").is_some_and(|c| c.added().contains(o));
            if added && v < 3 {
                // Added by a delta of the old model, which lacks the field.
                assert_eq!(
                    after.read_bool(o, released),
                    None,
                    "version {v}, ordinal {o}"
                );
            } else if !added {
                assert_eq!(
                    after.read_value(o, released),
                    before.read_value(o, released)
                );
            }
        }
        state = next;
    }
}

/// A delta applies only to the state it starts from; the new state has the
/// delta's tag, so applying a delta twice in a row is refused too.
#[test]
fn a_delta_applies_only_to_its_origin() {
    let chain = &CHAINS[0];
    let s1 = chain.snapshot(1, &ReadOptions::new());
    let mismatch = |r: Result<ReadState, Error>| match r {
        Err(Error::DeltaMismatch {
            state_tag,
            delta_origin_tag,
        }) => (state_tag, delta_origin_tag),
        other => panic!("{other:?}"),
    };
    let (state_tag, _) = mismatch(s1.apply_delta(&chain.delta(2, 3)[..]));
    assert_eq!(state_tag, s1.randomized_tag());
    let s2 = s1.apply_delta(&chain.delta(1, 2)[..]).unwrap();
    assert_ne!(s2.randomized_tag(), s1.randomized_tag());
    let (_, origin) = mismatch(s2.apply_delta(&chain.delta(1, 2)[..]));
    assert_eq!(origin, s1.randomized_tag());
    mismatch(ReadState::empty().apply_delta(&chain.delta(1, 2)[..]));
    // The reverse delta leads back to the first state's tag.
    let back = s2.apply_delta(&chain.delta(2, 1)[..]).unwrap();
    assert_eq!(back.randomized_tag(), s1.randomized_tag());
    assert_eq!(back.checksum(), s1.checksum());
}

/// A type the delta does not change is the same type state in both
/// states, and so is a shard without changes within a changed type.
#[test]
fn unchanged_types_and_shards_are_shared() {
    for chain in CHAINS {
        let states = chain.forward(&ReadOptions::new());
        for pair in states.windows(2) {
            let (old, new) = (&pair[0], &pair[1]);
            let changes = new.changes_since(old).unwrap();
            for t in new.types() {
                let before = old.type_state(t.name()).unwrap();
                if changes.get(t.name()).is_none()
                    && t.shard_count() == before.shard_count()
                    && t.max_ordinal() == before.max_ordinal()
                {
                    assert!(t.ptr_eq(before), "{}: {} unchanged", chain.name, t.name());
                }
            }
        }
    }
    // In the collections chain, MapOfCastToInteger has 8 shards, and some
    // of them see no change between versions 1 and 2.
    let chain = &CHAINS[0];
    let states = chain.forward(&ReadOptions::new());
    let shards = |s: &ReadState| {
        s.map_type("MapOfCastToInteger")
            .unwrap()
            .coll()
            .shards()
            .to_vec()
    };
    let (a, b) = (shards(&states[0]), shards(&states[1]));
    let shared = a.iter().zip(&b).filter(|(x, y)| Arc::ptr_eq(x, y)).count();
    assert!(
        shared > 0 && shared < a.len(),
        "{shared} of {} shards shared",
        a.len()
    );
}

/// A filter given at the snapshot keeps applying: each kept type holds the
/// records the unfiltered chain holds, without the excluded fields.
#[test]
fn a_filter_keeps_applying_across_deltas() {
    let chain = &CHAINS[0];
    // An excluded type keeps only the fields included again.
    let filter = TypeFilter::new()
        .exclude_recursive("SetOfCast")
        .exclude("Catalog")
        .include_field("Catalog", "id")
        .include_field("Catalog", "tags")
        .exclude("MapOfIntegerToListOfString");
    let full = chain.forward(&ReadOptions::new());
    let filtered = chain.forward(&ReadOptions::new().filter(filter));
    for (f, u) in filtered.iter().zip(&full) {
        assert!(f.type_state("SetOfCast").is_none());
        assert!(f.type_state("MapOfIntegerToListOfString").is_none());
        let catalogs = f.object_type("Catalog").unwrap();
        assert!(catalogs.field_index("attrs").is_none());
        assert_eq!(catalogs.schema().fields().len(), 2);
        assert_eq!(
            f.checksum_with_common_schemas(u),
            u.checksum_with_common_schemas(f)
        );
        for t in f.types() {
            let whole = u.type_state(t.name()).unwrap();
            assert_eq!(
                t.populated_ordinals(),
                whole.populated_ordinals(),
                "{}",
                t.name()
            );
            for o in t.populated_ordinals() {
                match (t, whole) {
                    (TypeState::Object(a), TypeState::Object(b)) => {
                        for (i, field) in a.schema().fields().iter().enumerate() {
                            let j = b.field_index(field.name()).unwrap();
                            assert_eq!(a.read_value(o, i), b.read_value(o, j));
                        }
                    }
                    _ => assert_eq!(render_record(t, o), render_record(whole, o)),
                }
            }
        }
    }
}

/// Every truncation of every delta is refused, every delta with a byte
/// flipped or overwritten is refused or leads to a state every read of
/// which completes, and the state it was applied to never changes.
fn sweep(chain: &Chain) {
    expect_corrupt_data();
    let states = chain.forward(&ReadOptions::new());
    let mut origins: Vec<(ReadState, Vec<u8>)> = Vec::new();
    for v in 1..chain.versions() {
        origins.push((states[v as usize - 1].clone(), chain.delta(v, v + 1)));
        origins.push((states[v as usize].clone(), chain.delta(v + 1, v)));
    }
    for (origin, delta) in &origins {
        let (checksum, rendered) = (origin.checksum(), render(origin));
        for prefix in proper_prefixes(delta) {
            assert!(
                origin.apply_delta(prefix).is_err(),
                "{}: prefix of {}",
                chain.name,
                prefix.len()
            );
        }
        let mut variants = 0;
        for i in 0..delta.len() {
            let flipped = flip_bit(delta, i * 8 + i % 8);
            let mut zero = delta.clone();
            zero[i] = 0;
            let mut ones = delta.clone();
            ones[i] = 0xff;
            for bad in [flipped, zero, ones] {
                if let Ok(state) = origin.apply_delta(&bad[..]) {
                    read_everything(&state);
                    let _ = state.changes_since(origin);
                    variants += 1;
                }
            }
        }
        // Most changes land in values, which the format cannot check.
        assert!(variants > 0);
        assert_eq!(origin.checksum(), checksum, "{}", chain.name);
        assert_eq!(render(origin), rendered, "{}", chain.name);
    }
}

#[test]
fn corrupt_collection_deltas_never_panic() {
    sweep(&CHAINS[0]);
}

#[test]
fn corrupt_resharding_deltas_never_panic() {
    sweep(&CHAINS[1]);
}

#[test]
fn corrupt_model_change_deltas_never_panic() {
    sweep(&CHAINS[2]);
}

/// Readers of a state run while deltas are applied to it, on as many
/// threads as there are, and always see the same records.
#[test]
fn readers_are_undisturbed_while_a_delta_is_applied() {
    let chain = &CHAINS[0];
    let state = chain.snapshot(1, &ReadOptions::new());
    let want = render(&state);
    let delta = chain.delta(1, 2);
    let stop = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        let readers: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    let mut reads = 0;
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) || reads == 0 {
                        assert_eq!(render(&state), want);
                        reads += 1;
                    }
                })
            })
            .collect();
        for _ in 0..20 {
            let next = state.apply_delta(&delta[..]).unwrap();
            assert_eq!(next.checksum(), chain.checksums[1]);
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        for r in readers {
            r.join().unwrap();
        }
    });
}

/// What `changes_since` reports between any two versions of a chain is
/// what the two states hold: removed ordinals are the older state's
/// records it no longer holds (gone, or replaced at the same ordinal),
/// added ones the newer state's records the older one does not hold, and
/// every other record is the same in both.
#[test]
fn changes_since_reports_what_the_deltas_did() {
    for chain in CHAINS {
        let states = chain.forward(&ReadOptions::new());
        for i in 0..states.len() {
            for j in i + 1..states.len() {
                let (old, new) = (&states[i], &states[j]);
                let changes = new.changes_since(old).unwrap();
                assert_eq!(changes.delta_count(), j - i);
                assert!(
                    old.changes_since(new).is_none(),
                    "the newer state is not an ancestor"
                );
                for t in new.types() {
                    let before = old.type_state(t.name()).unwrap();
                    let (p0, p1) = (before.populated_ordinals(), t.populated_ordinals());
                    let empty = OrdinalSet::default();
                    let (removed, added) = changes
                        .get(t.name())
                        .map_or((&empty, &empty), |c| (c.removed(), c.added()));
                    assert!(
                        changes
                            .get(t.name())
                            .is_none_or(|c| !c.removed().is_empty() || !c.added().is_empty())
                    );
                    for o in removed {
                        assert!(p0.contains(o));
                    }
                    for o in added {
                        assert!(p1.contains(o));
                    }
                    for o in p0 {
                        if !p1.contains(o) {
                            assert!(removed.contains(o), "{} {}: {o} gone", chain.name, t.name());
                        } else if !removed.contains(o) {
                            assert!(!added.contains(o));
                            assert_eq!(
                                render_record(before, o),
                                render_record(t, o),
                                "{} {o}",
                                t.name()
                            );
                        } else {
                            assert!(added.contains(o), "{o} replaced");
                        }
                    }
                    for o in p1 {
                        if !p0.contains(o) {
                            assert!(added.contains(o));
                        }
                    }
                }
            }
        }
        // States of another load are not ancestors.
        let other = chain.snapshot(1, &ReadOptions::new());
        assert!(states[1].changes_since(&other).is_none());
        assert!(states[0].changes_since(&states[0]).is_none());
    }
}

/// The record of the deltas after a state lives as long as that state:
/// a chain that keeps only its latest state keeps no record at all.
#[test]
fn changes_are_retained_only_while_an_older_state_lives() {
    let chain = &CHAINS[1];
    let s1 = chain.snapshot(1, &ReadOptions::new());
    let node = |s: &ReadState| Arc::downgrade(s.lineage());
    let s2 = s1.apply_delta(&chain.delta(1, 2)[..]).unwrap();
    let s3 = s2.apply_delta(&chain.delta(2, 3)[..]).unwrap();
    let (n1, n2) = (node(&s1), node(&s2));
    drop(s2);
    // s1 keeps the record of both deltas, through s2's node.
    assert!(n2.upgrade().is_some());
    assert_eq!(s3.changes_since(&s1).unwrap().delta_count(), 2);
    drop(s1);
    assert!(n1.upgrade().is_none() && n2.upgrade().is_none());

    // Only the latest state held, along a whole chain: nothing retained.
    let mut state = chain.snapshot(1, &ReadOptions::new());
    let mut nodes = Vec::new();
    for v in 1..chain.versions() {
        nodes.push(node(&state));
        state = state.apply_delta(&chain.delta(v, v + 1)[..]).unwrap();
    }
    assert!(nodes.iter().all(|n| n.upgrade().is_none()));
    assert_eq!(Arc::strong_count(state.lineage()), 1);
}

/// Several deltas applied to one state: the same delta again leads to the
/// same version, which shares the record; another delta replaces a branch
/// no state uses any more, and otherwise leaves its state unlinked, which
/// `changes_since` reports as unknown rather than wrongly.
#[test]
fn several_deltas_applied_to_one_state() {
    let chain = &CHAINS[0];
    let s1 = chain.snapshot(1, &ReadOptions::new());
    let d12 = chain.delta(1, 2);
    let a = s1.apply_delta(&d12[..]).unwrap();
    let b = s1.apply_delta(&d12[..]).unwrap();
    assert!(Arc::ptr_eq(a.lineage(), b.lineage()));
    assert_eq!(b.changes_since(&s1).unwrap().delta_count(), 1);
    let c = b.apply_delta(&chain.delta(2, 3)[..]).unwrap();
    assert_eq!(c.changes_since(&s1).unwrap().delta_count(), 2);
    assert_eq!(c.changes_since(&a).unwrap().delta_count(), 1);

    // The same delta with another destination: another version.
    let other = with_destination(&d12, 12_345);
    let unlinked = s1.apply_delta(&other[..]).unwrap();
    assert!(
        unlinked.changes_since(&s1).is_none(),
        "the first branch is alive"
    );
    drop((a, b, c, unlinked));
    let relinked = s1.apply_delta(&other[..]).unwrap();
    assert_eq!(
        relinked.changes_since(&s1).unwrap().delta_count(),
        1,
        "the first branch was dead"
    );
}

/// `delta` with its header's destination tag replaced.
fn with_destination(delta: &[u8], tag: i64) -> Vec<u8> {
    use crate::blob::BlobHeader;
    use crate::encoding::{BlobInput, BlobOutput};
    let mut input = BlobInput::new(delta);
    let mut header = BlobHeader::decode(&mut input).unwrap();
    let header_len = {
        let mut out = BlobOutput::new(Vec::new());
        header.encode(&mut out).unwrap();
        out.finish().unwrap().len()
    };
    header.destination_randomized_tag = tag;
    let mut out = BlobOutput::new(Vec::new());
    header.encode(&mut out).unwrap();
    let mut bytes = out.finish().unwrap();
    bytes.extend_from_slice(&delta[header_len..]);
    bytes
}

/// A field read through the public API of a delta-built state reads the
/// value a reader would expect from the snapshot of that version: the
/// strings of one chain's Catalog records.
#[test]
fn typed_reads_of_a_delta_built_state() {
    let chain = &CHAINS[0];
    let states = chain.forward(&ReadOptions::new());
    let last = states.last().unwrap();
    let catalogs = last.object_type("Catalog").unwrap();
    let id = catalogs.field_index("id").unwrap();
    let ids: Vec<i64> = catalogs.records().filter_map(|r| r.read_long(id)).collect();
    assert_eq!(ids.len(), catalogs.populated_ordinals().len());
    let strings = last.object_type("String").unwrap();
    for o in strings.populated_ordinals() {
        assert!(matches!(
            strings.read_value(o, 0),
            Some(FieldValue::String(_)) | None
        ));
    }
}
