// SPDX-License-Identifier: Apache-2.0

//! Loading snapshots Java wrote (`tests/data`), and loading them truncated
//! and corrupted.

use std::collections::BTreeSet;

use super::*;
use crate::test_util::{flip_bit, proper_prefixes};

pub(crate) fn data(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

/// The Java-written snapshots the tests load.
const SNAPSHOTS: &[&str] = &["edge-dedup-snapshot-1.blob", "spike-mixed-snapshot-1.blob"];

fn object<'a>(state: &'a ReadState, name: &str) -> &'a ObjectState {
    match state.type_state(name) {
        Some(TypeState::Object(o)) => o,
        other => panic!("{name}: {other:?}"),
    }
}

fn list<'a>(state: &'a ReadState, name: &str) -> &'a ListState {
    match state.type_state(name) {
        Some(TypeState::List(l)) => l,
        other => panic!("{name}: {other:?}"),
    }
}

/// Reads every value of every record through each access path, checking
/// that the paths agree; returns the number of values read.
fn read_everything(state: &ReadState) -> usize {
    let mut n = 0;
    for t in state.types() {
        match t {
            TypeState::Object(o) => {
                for ordinal in o.populated() {
                    let r = o.record(ordinal).expect("populated");
                    for f in 0..o.schema().fields().len() {
                        assert_eq!(o.read_int(ordinal, f), r.read_int(f));
                        assert_eq!(o.read_long(ordinal, f), r.read_long(f));
                        assert_eq!(o.read_boolean(ordinal, f), r.read_boolean(f));
                        assert_eq!(
                            o.read_float(ordinal, f).map(f32::to_bits),
                            r.read_float(f).map(f32::to_bits)
                        );
                        assert_eq!(
                            o.read_double(ordinal, f).map(f64::to_bits),
                            r.read_double(f).map(f64::to_bits)
                        );
                        assert_eq!(o.read_reference(ordinal, f), r.read_reference(f));
                        assert_eq!(o.read_bytes(ordinal, f), r.read_bytes(f));
                        if let Some(s) = o.read_string(ordinal, f) {
                            n += s.code_point_count() + s.to_owned_string().len();
                        }
                        n += 1;
                    }
                }
            }
            TypeState::List(l) => {
                for ordinal in l.populated() {
                    let list = l.record(ordinal).expect("populated");
                    let indexed: Vec<u32> = (0..list.len()).map(|i| list.get(i).unwrap()).collect();
                    assert_eq!(list.iter().collect::<Vec<_>>(), indexed);
                    assert_eq!(list.iter().len(), list.len());
                    assert_eq!(list.get(list.len()), None);
                    n += list.len() + 1;
                }
            }
            TypeState::Set(s) => {
                for ordinal in s.populated() {
                    let set = s.record(ordinal).expect("populated");
                    let indexed: Vec<u32> = (0..set.bucket_count())
                        .filter_map(|i| set.bucket(i))
                        .collect();
                    assert_eq!(set.iter().collect::<Vec<_>>(), indexed);
                    assert_eq!(set.bucket(set.bucket_count()), None);
                    n += indexed.len() + 1;
                }
            }
            TypeState::Map(m) => {
                for ordinal in m.populated() {
                    let map = m.record(ordinal).expect("populated");
                    let indexed: Vec<(u32, u32)> = (0..map.bucket_count())
                        .filter_map(|i| map.bucket(i))
                        .collect();
                    assert_eq!(map.iter().collect::<Vec<_>>(), indexed);
                    assert_eq!(map.bucket(map.bucket_count()), None);
                    n += indexed.len() + 1;
                }
            }
        }
    }
    n
}

#[test]
fn reads_the_records_java_wrote() {
    let state = ReadState::read_snapshot(&data("edge-dedup-snapshot-1.blob")[..]).unwrap();
    assert_eq!(state.header().tags["hollow.blob.to.version"], "1");
    let names: Vec<&str> = state.types().iter().map(TypeState::name).collect();
    assert_eq!(names, ["String", "ListOfString", "Movie"]);
    let kinds: Vec<SchemaKind> = state.types().iter().map(TypeState::kind).collect();
    assert_eq!(
        kinds,
        [SchemaKind::Object, SchemaKind::List, SchemaKind::Object]
    );

    let strings = object(&state, "String");
    let lists = list(&state, "ListOfString");
    let movies = object(&state, "Movie");
    assert_eq!(strings.populated().count(), 4);
    assert_eq!(lists.populated().count(), 2);
    assert_eq!(movies.populated().count(), 4);
    assert!(state.types().iter().all(|t| t.shard_count() == 1));

    let text = |ordinal: Option<u32>| {
        ordinal.map(|o| {
            strings
                .read_string(o, 0)
                .expect("non-null")
                .to_owned_string()
        })
    };
    let mut seen = BTreeSet::new();
    for ordinal in movies.populated() {
        let r = movies.record(ordinal).unwrap();
        let id = r.read_long(0).unwrap();
        let title = text(r.read_reference(1));
        let tags: Vec<String> = lists
            .record(r.read_reference(2).unwrap())
            .unwrap()
            .iter()
            .map(|e| text(Some(e)).unwrap())
            .collect();
        seen.insert((id, title, tags));

        // Reads of another type, of a field the type does not have, and of
        // an ordinal that is not populated find nothing.
        assert_eq!(r.read_int(0), None);
        assert_eq!(r.read_string(1), None);
        assert_eq!(r.read_long(3), None);
        assert_eq!(movies.read_long(ordinal + 100, 0), None);
    }
    let s = |v: &str| v.to_owned();
    let expected = BTreeSet::from([
        (1, Some(s("same")), vec![s("a"), s("a"), s("b")]),
        (2, Some(s("same")), vec![s("a"), s("a"), s("b")]),
        (3, Some(s("other")), vec![]),
        (4, None, vec![]),
    ]);
    assert_eq!(seen, expected);
    for ordinal in strings.populated() {
        let value = strings.read_string(ordinal, 0).unwrap();
        assert!(value == "same" || value == "other" || value == "a" || value == "b");
    }
}

#[test]
fn reads_every_value_of_every_snapshot() {
    for name in SNAPSHOTS {
        let state = ReadState::read_snapshot(&data(name)[..]).unwrap();
        assert!(read_everything(&state) > 0, "{name}");
    }
}

/// Every truncation of a snapshot is an error.
#[test]
fn truncated_snapshots_are_refused() {
    for name in SNAPSHOTS {
        let blob = data(name);
        for prefix in proper_prefixes(&blob) {
            let result = ReadState::read_snapshot(prefix);
            assert!(result.is_err(), "{name}: prefix of {} bytes", prefix.len());
        }
    }
}

/// A snapshot with any one bit flipped loads to an error or to a state
/// every value of which can be read: never a panic.
#[test]
fn corrupt_snapshots_never_panic() {
    for name in SNAPSHOTS {
        let blob = data(name);
        let mut loaded = 0;
        for bit in 0..blob.len() * 8 {
            if let Ok(state) = ReadState::read_snapshot(&flip_bit(&blob, bit)[..]) {
                read_everything(&state);
                digest::read_all(&state);
                loaded += 1;
            }
        }
        // Most flips land in data the format cannot check (values, tags).
        assert!(loaded > 0, "{name}");
    }
}
