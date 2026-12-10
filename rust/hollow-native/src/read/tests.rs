// SPDX-License-Identifier: Apache-2.0

//! Loading snapshots Java wrote (`tests/data`), and loading them truncated
//! and corrupted: an error, or a state on which every read completes.

use std::collections::BTreeSet;

use super::*;
use crate::schema::SchemaKind;
use crate::test_util::{flip_bit, proper_prefixes};

pub(crate) fn data(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

/// The Java-written snapshots the tests load.
const SNAPSHOTS: &[&str] = &[
    "edge-dedup-snapshot-1.blob",
    "spike-mixed-snapshot-1.blob",
    "collections-snapshot-1.blob",
];

fn load(name: &str) -> ReadState {
    ReadState::read_snapshot(&data(name)[..]).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// Reads every value of every record through every public access path,
/// checking that the paths agree, and probes ordinals and positions beyond
/// the records; returns the number of values read. On a state loaded from
/// corrupt data it must complete without panicking.
pub(crate) fn read_everything(state: &ReadState) -> usize {
    let mut n = 0;
    let _ = format!("{state:?}");
    for t in state.types() {
        let max = t.max_ordinal().map_or(0, |m| m + 1);
        let populated = t.populated_ordinals();
        assert!(populated.last() <= t.max_ordinal());
        assert_eq!(populated.iter().len(), populated.len());
        assert!(t.shard_count().is_power_of_two());
        assert_eq!(state.type_state(t.name()).map(|s| s.kind()), Some(t.kind()));
        // Every ordinal up to the max (at most a few thousand: a corrupt
        // max may be huge), a few beyond, populated or not.
        let probes = (0..(max + 3).min(4096)).chain([max, u32::MAX, i32::MAX as u32]);
        match t {
            TypeState::Object(o) => {
                let fields = o.schema().fields().len();
                for ordinal in probes {
                    assert_eq!(o.record(ordinal).is_some(), populated.contains(ordinal));
                    for f in 0..fields + 2 {
                        n += read_field(o, ordinal, f);
                    }
                }
                for name in o.schema().fields().iter().map(|f| f.name()) {
                    let f = o.field_index(name).unwrap();
                    let _ = Column::<i32>::new(o, name).map(|c| c.get(0));
                    let _ = Column::<i64>::new(o, name).map(|c| c.get(1));
                    let _ = Column::<str>::new(o, name).map(|c| c.get(2).map(|s| s.to_string()));
                    let _ = Column::<[u8]>::new(o, name).map(|c| c.get(3).map(<[u8]>::len));
                    let _ = Column::<Ordinal>::new(o, name).map(|c| c.get(f as u32));
                    let _ = Column::<bool>::new(o, name).map(|c| format!("{c:?}"));
                    let _ = Column::<f32>::new(o, name).map(|c| c.get(0));
                    let _ = Column::<f64>::new(o, name).map(|c| c.get(0));
                }
                assert_eq!(o.records().len(), populated.len());
                for r in o.records() {
                    let _ = format!("{r:?}");
                }
            }
            TypeState::List(l) => {
                for ordinal in probes {
                    let Some(list) = l.record(ordinal) else {
                        assert!(!populated.contains(ordinal));
                        continue;
                    };
                    let indexed: Vec<u32> = (0..list.len()).map(|i| list.get(i).unwrap()).collect();
                    assert_eq!(list.iter().collect::<Vec<_>>(), indexed);
                    let mut reversed: Vec<u32> = list.iter().rev().collect();
                    reversed.reverse();
                    assert_eq!(reversed, indexed);
                    assert_eq!(list.iter().len(), list.len());
                    assert_eq!(list.get(list.len()), None);
                    let _ = format!("{list:?}");
                    n += list.len() + 1;
                }
                assert_eq!(l.records().count(), populated.len());
            }
            TypeState::Set(s) => {
                for ordinal in probes {
                    let Some(set) = s.record(ordinal) else {
                        assert!(!populated.contains(ordinal));
                        continue;
                    };
                    let elements: Vec<u32> = set.iter().collect();
                    assert!(elements.len() <= set.len());
                    for &e in elements.iter().take(20) {
                        assert!(
                            set.contains(e) || state_is_corrupt(),
                            "{e} in set {ordinal}"
                        );
                    }
                    let _ = set.contains(u32::MAX);
                    let _ = format!("{set:?}");
                    n += elements.len() + 1;
                }
                assert_eq!(s.records().count(), populated.len());
            }
            TypeState::Map(m) => {
                for ordinal in probes {
                    let Some(map) = m.record(ordinal) else {
                        assert!(!populated.contains(ordinal));
                        continue;
                    };
                    let entries: Vec<(u32, u32)> = map.iter().collect();
                    assert!(entries.len() <= map.len());
                    for &(k, _) in entries.iter().take(20) {
                        assert!(map.get(k).is_some() || state_is_corrupt());
                    }
                    let _ = map.get(u32::MAX);
                    let _ = format!("{map:?}");
                    n += entries.len() + 1;
                }
                assert_eq!(m.records().count(), populated.len());
            }
        }
    }
    let _ = state.checksum();
    let _ = state.checksum_with_common_schemas(&ReadState::empty());
    n
}

/// Whether the state under test may be corrupt: then a lookup may miss an
/// element its iteration finds (the element is not where its hash says).
fn state_is_corrupt() -> bool {
    CORRUPT.with(|c| c.get())
}

thread_local! {
    static CORRUPT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Reads field `f` of `ordinal` every way there is; the ways agree.
fn read_field(o: &ObjectState, ordinal: Ordinal, f: usize) -> usize {
    let value = o.read_value(ordinal, f);
    let null = o.is_null(ordinal, f);
    assert_eq!(value.is_none(), null, "ordinal {ordinal} field {f}");
    let record = o.record(ordinal);
    let typed = [
        o.read_int(ordinal, f).map(FieldValue::Int),
        o.read_long(ordinal, f).map(FieldValue::Long),
        o.read_bool(ordinal, f).map(FieldValue::Bool),
        o.read_float(ordinal, f).map(FieldValue::Float),
        o.read_double(ordinal, f).map(FieldValue::Double),
        o.read_str(ordinal, f).map(FieldValue::String),
        o.read_bytes(ordinal, f).map(FieldValue::Bytes),
        o.read_ref(ordinal, f).map(FieldValue::Ref),
    ];
    let found: Vec<FieldValue<'_>> = typed.into_iter().flatten().collect();
    assert!(found.len() <= 1);
    assert_eq!(
        found.first().map(|v| format!("{v:?}")),
        value.map(|v| format!("{v:?}"))
    );
    if let Some(r) = record {
        assert_eq!(r.ordinal(), ordinal);
        assert_eq!(r.is_null(f), null);
        assert_eq!(
            r.read_value(f).map(|v| format!("{v:?}")),
            value.map(|v| format!("{v:?}"))
        );
    }
    match value {
        Some(FieldValue::String(s)) => {
            let text = s.to_string();
            assert_eq!(s.code_point_count(), text.chars().count());
            assert!(s.code_units().count() >= s.code_point_count());
            text.len() + 1
        }
        Some(_) => 1,
        None => 0,
    }
}

#[test]
fn reads_the_records_java_wrote() {
    let state = load("edge-dedup-snapshot-1.blob");
    assert_eq!(state.header_tags()["hollow.blob.to.version"], "1");
    let names: Vec<&str> = state.types().iter().map(TypeState::name).collect();
    assert_eq!(names, ["ListOfString", "Movie", "String"], "sorted by name");
    let kinds: Vec<SchemaKind> = state.types().iter().map(TypeState::kind).collect();
    assert_eq!(
        kinds,
        [SchemaKind::List, SchemaKind::Object, SchemaKind::Object]
    );
    assert_ne!(state.randomized_tag(), 0);

    let strings = state.object_type("String").unwrap();
    let lists = state.list_type("ListOfString").unwrap();
    let movies = state.object_type("Movie").unwrap();
    assert!(state.set_type("Movie").is_none(), "Movie is an object type");
    assert_eq!(strings.populated_ordinals().len(), 4);
    assert_eq!(lists.populated_ordinals().len(), 2);
    assert_eq!(movies.populated_ordinals().len(), 4);
    assert!(state.types().iter().all(|t| t.shard_count() == 1));
    let (id, title, tags) = (
        movies.field_index("id").unwrap(),
        movies.field_index("title").unwrap(),
        movies.field_index("tags").unwrap(),
    );
    assert_eq!((id, title, tags), (0, 1, 2));
    assert_eq!(movies.field_index("nope"), None);

    let text = |ordinal: Option<u32>| ordinal.map(|o| strings.read_str(o, 0).unwrap().to_string());
    let mut seen = BTreeSet::new();
    for movie in movies.records() {
        let ordinal = movie.ordinal();
        let id_value = movie.read_long(id).unwrap();
        let title_text = text(movie.read_ref(title));
        let tag_texts: Vec<String> = lists
            .record(movie.read_ref(tags).unwrap())
            .unwrap()
            .iter()
            .map(|e| text(Some(e)).unwrap())
            .collect();
        seen.insert((id_value, title_text, tag_texts));

        // Reads of another type, of a field the type does not have, and of
        // an ordinal that is not populated find nothing.
        assert_eq!(movie.read_int(id), None);
        assert_eq!(movie.read_str(title), None);
        assert_eq!(movie.read_long(3), None);
        assert!(movie.is_null(3));
        assert_eq!(movies.read_long(ordinal + 100, id), None);
        assert!(movies.is_null(ordinal + 100, id));
    }
    let s = |v: &str| v.to_owned();
    let expected = BTreeSet::from([
        (1, Some(s("same")), vec![s("a"), s("a"), s("b")]),
        (2, Some(s("same")), vec![s("a"), s("a"), s("b")]),
        (3, Some(s("other")), vec![]),
        (4, None, vec![]),
    ]);
    assert_eq!(seen, expected);
}

#[test]
fn reads_every_value_of_every_snapshot() {
    for name in SNAPSHOTS {
        assert!(read_everything(&load(name)) > 0, "{name}");
    }
}

/// A set or map type without a hash key is probed by the hash of the
/// ordinal: every element is found where Java put it, and nothing else.
#[test]
fn sets_and_maps_find_their_elements_by_ordinal() {
    let state = load("collections-snapshot-1.blob");
    let mut probed = 0;
    for t in state.types() {
        match t {
            TypeState::Set(s) if s.schema().hash_key().is_none() => {
                for set in s.records() {
                    let elements: BTreeSet<u32> = set.iter().collect();
                    for e in 0..64 {
                        assert_eq!(set.contains(e), elements.contains(&e));
                        probed += 1;
                    }
                }
            }
            TypeState::Map(m) if m.schema().hash_key().is_none() => {
                for map in m.records() {
                    let entries: Vec<(u32, u32)> = map.iter().collect();
                    for k in 0..64 {
                        let value = entries.iter().find(|e| e.0 == k).map(|e| e.1);
                        assert_eq!(map.get(k), value);
                        probed += 1;
                    }
                }
            }
            _ => {}
        }
    }
    assert!(probed > 0);
}

/// Hollow's checksum of each snapshot is what Java's `HollowChecksum`
/// computes (the Java driver's checksum dump of the same files). The
/// mixed snapshot has several shards per type, and the collections one
/// sets and maps: their shard order and bucket positions are folded.
#[test]
fn checksums_match_java() {
    for (name, java) in [
        ("edge-dedup-snapshot-1.blob", -1_941_499_162),
        ("spike-mixed-snapshot-1.blob", -3_291_364),
        ("collections-snapshot-1.blob", 1_168_523_904),
    ] {
        let state = load(name);
        assert_eq!(state.checksum(), java, "{name}");
        assert_eq!(state.checksum_with_common_schemas(&state), java, "{name}");
    }
}

/// The filter Java's driver applies for the checksum below: `Book` keeps
/// only `n` (its second field, `title`, is dropped from two shards of
/// records), and `SetOfTag` goes with `Tag`, which only it refers to.
fn collections_filter() -> TypeFilter {
    TypeFilter::new()
        .exclude("Book")
        .include_field("Book", "n")
        .exclude_recursive("SetOfTag")
}

#[test]
fn filters_types_and_fields_as_java_does() {
    let blob = data("collections-snapshot-1.blob");
    let state = ReadOptions::new()
        .filter(collections_filter())
        .read_snapshot(&blob[..])
        .unwrap();
    let names: Vec<&str> = state.types().iter().map(TypeState::name).collect();
    assert_eq!(
        names,
        [
            "Book",
            "Count",
            "ListOfSetOfBook",
            "MapOfBookToCount",
            "MapOfTagToBook",
            "SetOfBook",
            "Shelf",
            "String"
        ]
    );
    let books = state.object_type("Book").unwrap();
    assert_eq!(books.schema().to_string(), "Book {\n\tint n;\n}");
    assert_eq!(books.shard_count(), 2);
    for ordinal in 0..18 {
        // Java assigned the books' ordinals in the order of their numbers.
        assert_eq!(books.read_int(ordinal, 0), Some(ordinal as i32));
        assert_eq!(books.read_ref(ordinal, 1), None, "title is gone");
    }
    // A kept type keeps its reference to a type the filter removed.
    let shelves = state.object_type("Shelf").unwrap();
    let tags = shelves.field_index("tags").unwrap();
    assert_eq!(shelves.read_ref(0, tags), Some(0));
    // Java's HollowChecksum of the state Java's reader filtered alike.
    assert_eq!(state.checksum(), -902_660_182);
    read_everything(&state);

    // The checksum over the fields two states share ignores the rest.
    let full = load("collections-snapshot-1.blob");
    assert_eq!(full.checksum_with_common_schemas(&state), state.checksum());
    assert_eq!(state.checksum_with_common_schemas(&full), state.checksum());
}

/// An empty state has no types, and its tag is Java's initial one.
#[test]
fn the_empty_state() {
    let state = ReadState::empty();
    assert!(state.types().is_empty());
    assert!(state.header_tags().is_empty());
    assert_eq!(state.randomized_tag(), 0);
    assert!(state.type_state("Movie").is_none());
    assert_eq!(state.checksum(), 0);
    assert_eq!(ReadState::default().types().len(), 0);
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
    CORRUPT.with(|c| c.set(true));
    for name in SNAPSHOTS {
        let blob = data(name);
        let mut loaded = 0;
        // One bit per byte, a different one from byte to byte.
        for byte in 0..blob.len() {
            let bit = byte * 8 + byte % 8;
            if let Ok(state) = ReadState::read_snapshot(&flip_bit(&blob, bit)[..]) {
                read_everything(&state);
                loaded += 1;
            }
        }
        // Most flips land in data the format cannot check (values, tags).
        assert!(loaded > 0, "{name}");
    }
}

/// A byte overwritten with each of a few values, at every position: the
/// flips above change one bit, these make larger lengths and counts.
#[test]
fn overwritten_bytes_never_panic() {
    CORRUPT.with(|c| c.set(true));
    for name in SNAPSHOTS {
        let blob = data(name);
        for i in 0..blob.len() {
            for value in [0x00, 0xff] {
                let mut bad = blob.clone();
                bad[i] = value;
                if let Ok(state) = ReadState::read_snapshot(&bad[..]) {
                    read_everything(&state);
                }
            }
        }
    }
}
