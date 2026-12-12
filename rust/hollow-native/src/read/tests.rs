// SPDX-License-Identifier: Apache-2.0

//! Loading snapshots Java wrote (`tests/data`), and loading them truncated
//! and corrupted: an error, or a state on which every read completes.

use std::collections::BTreeSet;

use std::sync::Arc;

use super::path::find_type;
use super::*;
use crate::blob::{BlobHeader, DecodeError};
use crate::encoding::BlobOutput;
use crate::schema::{FieldType, Schema, SchemaKind};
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
                    // Lookups by key complete on any data, whatever the key.
                    let _ = set.find(0i64);
                    let _ = set.find("a");
                    let _ = set.find((1, "b", 2.5));
                    let _ = set.find(&[KeyValue::Null][..]);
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
                    let _ = map.find(0i64);
                    let _ = map.find("a");
                    let _ = map.find((1, "b", 2.5));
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

/// Tells [`read_everything`], on this thread, that the states it reads may
/// come from corrupt data.
pub(crate) fn expect_corrupt_data() {
    CORRUPT.with(|c| c.set(true));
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

/// A set or map type with a hash key places each element (entry) in the
/// bucket of its key fields' hash, as Java's producer computed it:
/// `String.hashCode` over UTF-16 code units for a string key, `rosé`
/// included. Every element is found by its key, and by its ordinal through
/// the same hash; keys of the wrong shape find nothing.
#[test]
fn sets_and_maps_find_elements_by_hash_key() {
    let state = load("collections-snapshot-1.blob");
    let tags = state.object_type("Tag").unwrap();
    let name = tags.field_index("name").unwrap();
    let name_of = |tag: Ordinal| tags.read_str(tag, name).unwrap().to_string();
    let sets = state.set_type("SetOfTag").unwrap();
    let maps = state.map_type("MapOfTagToBook").unwrap();
    assert_eq!(sets.hash_key_types(), Some(&[FieldType::String][..]));
    assert_eq!(maps.hash_key_types(), Some(&[FieldType::String][..]));
    assert_eq!(state.set_type("SetOfBook").unwrap().hash_key_types(), None);

    let mut names = BTreeSet::new();
    for set in sets.records() {
        for tag in set.iter() {
            let key = name_of(tag);
            assert_eq!(set.find(key.as_str()), Some(tag), "{key}");
            assert_eq!(set.find(&key), Some(tag));
            assert_eq!(set.find(KeyValue::String(&key)), Some(tag));
            assert_eq!(set.find(&[KeyValue::String(&key)][..]), Some(tag));
            assert!(set.contains(tag));
            // The wrong number of values, or of the wrong type.
            assert_eq!(set.find((key.as_str(), 1)), None);
            assert_eq!(set.find(&[] as &[KeyValue<'_>]), None);
            assert_eq!(set.find(1i32), None);
            names.insert(key);
        }
        assert_eq!(set.find("no such tag"), None);
        assert_eq!(set.find("ros\u{e8}"), None);
        assert_eq!(set.find(KeyValue::Null), None);
        assert!(!set.contains(u32::MAX));
    }
    assert!(names.contains("rosé"), "{names:?}");

    let mut entries = 0;
    for map in maps.records() {
        for (tag, book) in map.iter() {
            let key = name_of(tag);
            assert_eq!(map.find(key.as_str()), Some((tag, book)), "{key}");
            assert_eq!(map.get(tag), Some(book));
            assert_eq!(map.find(2i64), None);
            entries += 1;
        }
        assert_eq!(map.find("no such tag"), None);
    }
    assert!(entries > 0);
}

/// A hash key whose types a filter removed cannot be bound, as Java has no
/// key deriver then: lookups by key find nothing, and lookups by ordinal
/// scan.
#[test]
fn hash_keys_over_filtered_types_are_unbound() {
    let blob = data("collections-snapshot-1.blob");
    let full = load("collections-snapshot-1.blob");
    let state = ReadOptions::new()
        .filter(TypeFilter::new().exclude("Tag"))
        .read_snapshot(&blob[..])
        .unwrap();
    assert!(state.object_type("Tag").is_none());
    for (filtered, full) in [(
        state.set_type("SetOfTag").unwrap(),
        full.set_type("SetOfTag").unwrap(),
    )] {
        assert_eq!(filtered.hash_key_types(), None);
        for (set, full_set) in filtered.records().zip(full.records()) {
            for tag in full_set.iter() {
                assert!(set.contains(tag));
                assert_eq!(set.find("red"), None);
            }
        }
    }
    let maps = state.map_type("MapOfTagToBook").unwrap();
    assert_eq!(maps.hash_key_types(), None);
    let full_maps = full.map_type("MapOfTagToBook").unwrap();
    for (map, full_map) in maps.records().zip(full_maps.records()) {
        for (tag, book) in full_map.iter() {
            assert_eq!(map.get(tag), Some(book));
        }
        assert_eq!(map.find("red"), None);
    }
}

/// Binding is idempotent and shares what it can: binding a state's types
/// again changes nothing, and a set whose element type was replaced is
/// bound again, as a copy that shares its shards.
#[test]
fn binding_hash_keys_again_changes_only_stale_sets() {
    let state = load("collections-snapshot-1.blob");
    let mut types = state.types().to_vec();
    bind_hash_keys(&mut types);
    for (a, b) in types.iter().zip(state.types()) {
        assert!(a.ptr_eq(b), "{}", a.name());
    }
    // Another state's Tag type: SetOfTag and MapOfTagToBook read it.
    let other = load("collections-snapshot-1.blob");
    let tag = types.iter().position(|t| t.name() == "Tag").unwrap();
    types[tag] = other.type_state("Tag").unwrap().clone();
    bind_hash_keys(&mut types);
    for (a, b) in types.iter().zip(state.types()) {
        let rebound = matches!(a.name(), "Tag" | "SetOfTag" | "MapOfTagToBook");
        assert_eq!(a.ptr_eq(b), !rebound, "{}", a.name());
    }
    let (TypeState::Set(new), TypeState::Set(old)) = (
        find_type(&types, "SetOfTag").unwrap(),
        state.type_state("SetOfTag").unwrap(),
    ) else {
        panic!("SetOfTag is a set type");
    };
    for (a, b) in new.coll().shards().iter().zip(old.coll().shards()) {
        assert!(Arc::ptr_eq(a, b), "the copy shares its shards");
    }
    for set in new.records() {
        for tag in set.iter() {
            assert!(set.contains(tag));
        }
    }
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

/// A snapshot of the schemas in `text`, with no records.
fn schemas_only(text: &str) -> ReadState {
    let write = crate::write::WriteState::new();
    for schema in crate::schema::parse_all(text).unwrap() {
        write.add_type(schema).unwrap();
    }
    let mut write = write;
    let mut blob = Vec::new();
    write.write_snapshot(&mut blob).unwrap();
    ReadState::read_snapshot(&blob[..]).unwrap()
}

/// The checksum over the common schemas covers a list, set or map type
/// only when both states declare it alike (element type, key and value
/// types, hash key), and an object type's field only when both declare it
/// with the same type (for a reference, to the same type): Java throws for
/// the rest (`HollowListTypeReadState.applyToChecksum`, the set's and the
/// map's, `HollowObjectSchema.findCommonSchema`), and here they are left
/// out, as Go's integrity check does. Each case checks against the other
/// state without the type (or field): the result must be the same.
#[test]
fn the_checksum_leaves_out_what_java_refuses_to_compare() {
    const TYPES: [(&str, &str); 6] = [
        ("A", "A { int v; }"),
        ("B", "B { int v; }"),
        ("L", "L List<A>;"),
        ("S", "S Set<A> @HashKey(v);"),
        ("M", "M Map<A,A> @HashKey(v);"),
        ("O", "O { A r; int n; }"),
    ];
    let text = |replace: &str, with: &str| -> String {
        TYPES
            .iter()
            .map(|&(name, decl)| if name == replace { with } else { decl })
            .collect::<Vec<_>>()
            .join(" ")
    };
    // The state checked, with a few records of each type.
    let ours = {
        let write = crate::write::WriteState::new();
        for schema in crate::schema::parse_all(&text("", "")).unwrap() {
            write.add_type(schema).unwrap();
        }
        let a_type = write.object_type("A").unwrap();
        let o_type = write.object_type("O").unwrap();
        let (l_type, s_type) = (write.list_type("L").unwrap(), write.set_type("S").unwrap());
        let m_type = write.map_type("M").unwrap();
        let mut w = write.writer();
        let a: Vec<_> = (0..5)
            .map(|v| w.object(&a_type).set_int(0, v).add().unwrap())
            .collect();
        w.object(&write.object_type("B").unwrap())
            .set_int(0, 9)
            .add()
            .unwrap();
        w.add_list(&l_type, &[a[2], a[0], a[2]]).unwrap();
        w.add_set(&s_type, &a[1..4]).unwrap();
        w.add_map(&m_type, &[(a[0], a[4]), (a[3], a[1])]).unwrap();
        w.object(&o_type)
            .set_ref(0, a[1])
            .set_int(1, 7)
            .add()
            .unwrap();
        drop(w);
        let mut write = write;
        let mut blob = Vec::new();
        write.write_snapshot(&mut blob).unwrap();
        ReadState::read_snapshot(&blob[..]).unwrap()
    };
    let all = ours.checksum_with_common_schemas(&schemas_only(&text("", "")));
    assert_eq!(all, ours.checksum());
    for (name, theirs, without) in [
        ("L", "L List<B>;", ""),
        ("S", "S Set<B> @HashKey(v);", ""),
        ("S", "S Set<A>;", ""),
        ("M", "M Map<B,A> @HashKey(v);", ""),
        ("M", "M Map<A,B> @HashKey(v);", ""),
        ("M", "M Map<A,A>;", ""),
        // An object type of another kind.
        ("L", "L { int v; }", ""),
        ("B", "B List<A>;", ""),
        // An object field of another type, or referring to another type.
        ("O", "O { B r; int n; }", "O { int n; }"),
        ("O", "O { long r; int n; }", "O { int n; }"),
    ] {
        let got = ours.checksum_with_common_schemas(&schemas_only(&text(name, theirs)));
        let want = ours.checksum_with_common_schemas(&schemas_only(&text(name, without)));
        assert_ne!(want, all, "{theirs}: the case must leave something out");
        assert_eq!(got, want, "{theirs}");
    }
}

/// A set whose hash key reads a field a filter left out loads, its key
/// unbound: `hash_key_types` is `None`, `find` finds nothing, and
/// `contains` scans. Java's reader throws there: the key's path is not
/// found (`FieldPaths` NOT_FOUND), and `HollowSetTypeReadState.
/// buildKeyDeriver` tolerates only NOT_BINDABLE (a type left out), as
/// `HollowMapTypeReadState`'s does.
#[test]
fn a_hash_key_on_a_filtered_out_field_is_left_unbound() {
    let write = crate::write::WriteState::new();
    let text =
        "A @PrimaryKey(id) { int id; int x; } S Set<A> @HashKey(id); M Map<A,A> @HashKey(id);";
    for schema in crate::schema::parse_all(text).unwrap() {
        write.add_type(schema).unwrap();
    }
    let a_type = write.object_type("A").unwrap();
    let (s_type, m_type) = (write.set_type("S").unwrap(), write.map_type("M").unwrap());
    let mut w = write.writer();
    let a: Vec<_> = (0..4)
        .map(|v| {
            w.object(&a_type)
                .set_int(0, v)
                .set_int(1, -v)
                .add()
                .unwrap()
        })
        .collect();
    w.add_set(&s_type, &a[1..]).unwrap();
    w.add_map(&m_type, &[(a[2], a[0])]).unwrap();
    drop(w);
    let mut write = write;
    let mut blob = Vec::new();
    write.write_snapshot(&mut blob).unwrap();

    let full = ReadState::read_snapshot(&blob[..]).unwrap();
    let sets = full.set_type("S").unwrap();
    assert_eq!(sets.hash_key_types(), Some(&[FieldType::Int][..]));
    assert_eq!(sets.record(0).unwrap().find(2), Some(a[2]));

    let filter = TypeFilter::new().exclude("A").include_field("A", "x");
    let state = ReadOptions::new()
        .filter(filter)
        .read_snapshot(&blob[..])
        .unwrap();
    let (sets, maps) = (state.set_type("S").unwrap(), state.map_type("M").unwrap());
    assert_eq!(sets.hash_key_types(), None);
    assert_eq!(maps.hash_key_types(), None);
    let set = sets.record(0).unwrap();
    assert_eq!(set.find(2), None);
    assert!(set.contains(a[2]) && !set.contains(a[0]));
    let map = maps.record(0).unwrap();
    assert_eq!(map.find(2), None);
    assert_eq!(map.get(a[2]), Some(a[0]));
    read_everything(&state);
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

/// A snapshot of one type written by hand: the header, the type's schema
/// and one shard, then what `body` writes (the shard's data and the
/// populated ordinals).
fn hand_written(
    schema: &str,
    shard_count: i32,
    body: impl FnOnce(&mut BlobOutput<&mut Vec<u8>>),
) -> Vec<u8> {
    hand_written_with(BlobHeader::default(), schema, shard_count, body)
}

/// [`hand_written`] with `header` (its schemas replaced by the type's): a
/// delta when its tags say so and `body` writes a delta's shard.
fn hand_written_with(
    header: BlobHeader,
    schema: &str,
    shard_count: i32,
    body: impl FnOnce(&mut BlobOutput<&mut Vec<u8>>),
) -> Vec<u8> {
    let schema = Schema::parse(schema).unwrap();
    let mut blob = Vec::new();
    let mut out = BlobOutput::new(&mut blob);
    let header = BlobHeader {
        schemas: vec![schema.clone()],
        ..header
    };
    header.encode(&mut out).unwrap();
    out.write_vint(1).unwrap();
    schema.encode(&mut out).unwrap();
    if shard_count == 1 {
        out.write_vint(0).unwrap();
    } else {
        // Sharded: a forward-compatibility byte count, then the count.
        out.write_vint(1).unwrap();
        out.write_vint(0).unwrap();
        out.write_vint(shard_count).unwrap();
    }
    body(&mut out);
    out.finish().unwrap();
    blob
}

/// Records of 0 bits cost no data, so their max ordinal is not bounded by
/// the blob's size: a few dozen bytes can claim 2^31 records. Loading,
/// reading and the checksum must cost what the data holds, not what the
/// max ordinal claims (each used to loop over every claimed record). The
/// default limit on max ordinals refuses such a state; a reader that
/// raises it still pays nothing per claimed record.
#[test]
fn records_of_zero_bits_cost_nothing_per_claimed_record() {
    let options = ReadOptions::new().max_ordinal(i32::MAX as u32);
    let blob = hand_written("T { int x; string s; }", 1, |out| {
        out.write_vint(i32::MAX - 1).unwrap(); // max ordinal
        out.write_vint(0).unwrap(); // x: 0 bits
        out.write_vint(0).unwrap(); // s: 0 bits
        out.write_vlong(0).unwrap(); // no fixed-length words
        out.write_vlong(0).unwrap(); // no bytes for x
        out.write_vlong(0).unwrap(); // no bytes for s
        out.write_i32(1).unwrap(); // populated: one word
        out.write_words(&[0b10_0001]).unwrap();
    });
    assert!(ReadState::read_snapshot(&blob[..]).is_err());
    let state = options.read_snapshot(&blob[..]).unwrap();
    let t = state.object_type("T").unwrap();
    assert_eq!(t.max_ordinal(), Some(i32::MAX as u32 - 1));
    assert_eq!(t.populated_ordinals().iter().collect::<Vec<_>>(), [0, 5]);
    // An int of 0 bits is all ones of its width: null. A string of 0 bits
    // ends at 0: empty.
    assert_eq!(t.read_int(5, 0), None);
    assert_eq!(t.read_str(5, 1).map(|s| s.is_empty()), Some(true));
    let _ = state.checksum();
    read_everything(&state);

    // The same for collection headers of 0 bits.
    let blob = hand_written("L List<T>;", 1, |out| {
        out.write_vint(i32::MAX - 1).unwrap(); // max ordinal
        out.write_vint(0).unwrap(); // pointer bits
        out.write_vint(0).unwrap(); // element bits
        out.write_vlong(0).unwrap(); // total elements
        out.write_vlong(0).unwrap(); // header words
        out.write_vlong(0).unwrap(); // element words
        out.write_i32(1).unwrap();
        out.write_words(&[0b11]).unwrap();
    });
    let state = options.read_snapshot(&blob[..]).unwrap();
    let lists = state.list_type("L").unwrap();
    assert_eq!(lists.record(1).map(|l| l.len()), Some(0));
    let _ = state.checksum();
}

/// A snapshot of one set or map type (`schema`) whose shard has one record
/// of two empty buckets, its elements (set) or keys (map) `key_bits` wide.
fn one_empty_record_snapshot(schema: &str, key_bits: i32) -> Vec<u8> {
    hand_written(schema, 1, |out| {
        out.write_vint(0).unwrap(); // max ordinal
        out.write_vint(2).unwrap(); // pointer bits
        out.write_vint(1).unwrap(); // size bits
        out.write_vint(key_bits).unwrap(); // element (key) bits
        if schema.contains("Map") {
            out.write_vint(1).unwrap(); // value bits
        }
        out.write_vlong(2).unwrap(); // total buckets
        out.write_vlong(1).unwrap(); // header words
        out.write_words(&[0b0_10]).unwrap(); // ends at 2, size 0
        out.write_vlong(1).unwrap(); // bucket words
        out.write_words(&[0b1111]).unwrap(); // all ones: empty buckets
        out.write_i32(1).unwrap();
        out.write_words(&[0b1]).unwrap();
    })
}

/// A set element or map key width of 0 is refused, in a snapshot and in a
/// delta. Java never writes it (its writers' widths are
/// `64 - numberOfLeadingZeros(maxOrdinal + 1)`, at least 1, even without
/// records: `HollowSetTypeWriteState` line 128, `HollowMapTypeWriteState`
/// line 140), and an empty bucket's all-ones marker of 0 bits cannot be
/// told apart: the delta path took such a shard for a list's, so when a
/// delta widened the keys, the empty buckets of a map record became
/// entries (its values read as keys: `get` found them).
#[test]
fn a_set_element_or_map_key_width_of_zero_is_refused() {
    let refused = |result: Result<ReadState, Error>, what: &str| match result {
        Err(Error::Decode(err)) => assert!(
            matches!(
                err.root(),
                DecodeError::Corrupt("a set element or map key width of 0")
            ),
            "{what}: {err:?}"
        ),
        other => panic!("{what}: {other:?}"),
    };
    for schema in ["M Map<A,A>;", "S Set<A>;"] {
        let snapshot = one_empty_record_snapshot(schema, 0);
        refused(ReadState::read_snapshot(&snapshot[..]), schema);

        let state = ReadState::read_snapshot(&one_empty_record_snapshot(schema, 1)[..]).unwrap();
        let header = BlobHeader {
            origin_randomized_tag: 0,
            destination_randomized_tag: 1,
            ..BlobHeader::default()
        };
        let delta = hand_written_with(header, schema, 1, |out| {
            out.write_vint(0).unwrap(); // max ordinal
            out.write_vlong(0).unwrap(); // removes nothing
            out.write_vlong(0).unwrap(); // adds nothing
            out.write_vint(2).unwrap(); // pointer bits
            out.write_vint(1).unwrap(); // size bits
            out.write_vint(0).unwrap(); // element (key) bits
            if schema.contains("Map") {
                out.write_vint(1).unwrap(); // value bits
            }
            out.write_vlong(2).unwrap(); // total buckets
            out.write_vlong(0).unwrap(); // header words
            out.write_vlong(0).unwrap(); // bucket words
        });
        refused(state.apply_delta(&delta[..]), schema);
    }
}

/// The loader checks that a collection header (pointer and size) fits in
/// 64 bits, but a delta widens the pointers to hold the shard's units: a
/// set of sizes 62 bits wide and pointers 2 bits wide gets headers of 65
/// bits when the delta brings its units to 5. Nothing reads a header as one
/// value, so the records and the checksum read right.
#[test]
fn collection_headers_may_widen_past_64_bits() {
    let snapshot = hand_written("S Set<A>;", 1, |out| {
        out.write_vint(0).unwrap(); // max ordinal
        out.write_vint(2).unwrap(); // pointer bits
        out.write_vint(62).unwrap(); // size bits
        out.write_vint(2).unwrap(); // element bits
        out.write_vlong(2).unwrap(); // total buckets
        out.write_vlong(1).unwrap();
        out.write_words(&[2 | 1 << 2]).unwrap(); // ends at 2, size 1
        out.write_vlong(1).unwrap();
        out.write_words(&[1 | 3 << 2]).unwrap(); // 1, empty
        out.write_i32(1).unwrap();
        out.write_words(&[0b1]).unwrap();
    });
    let state = ReadState::read_snapshot(&snapshot[..]).unwrap();
    let header = BlobHeader {
        origin_randomized_tag: 0,
        destination_randomized_tag: 1,
        ..BlobHeader::default()
    };
    let delta = hand_written_with(header, "S Set<A>;", 1, |out| {
        out.write_vint(1).unwrap(); // max ordinal
        out.write_vlong(0).unwrap(); // removes nothing
        out.write_vlong(1).unwrap(); // adds ordinal 1
        out.write_bytes(&[1]).unwrap();
        out.write_vint(2).unwrap(); // pointer bits
        out.write_vint(62).unwrap(); // size bits
        out.write_vint(2).unwrap(); // element bits
        out.write_vlong(5).unwrap(); // total buckets after the delta
        out.write_vlong(1).unwrap();
        out.write_words(&[3 | 1 << 2]).unwrap(); // ends at 3, size 1
        out.write_vlong(1).unwrap();
        out.write_words(&[2 | 3 << 2 | 3 << 4]).unwrap(); // 2, empty, empty
    });
    let next = state.apply_delta(&delta[..]).unwrap();
    let sets = next.set_type("S").unwrap();
    let shard = &sets.coll().shards()[0];
    assert_eq!(shard.ptr_bits + shard.size_bits, 65);
    let elements: Vec<Vec<Ordinal>> = sets.records().map(|r| r.iter().collect()).collect();
    assert_eq!(elements, [vec![1], vec![2]]);
    assert_eq!(sets.record(1).map(|r| r.len()), Some(1));
    let _ = next.checksum();
    read_everything(&next);
}

/// Ordinal `o` of a type of `n` shards is record `o / n` of shard `o % n`:
/// a populated ordinal beyond its shard's records is refused, whatever the
/// type's max ordinal says (Go's `checkShardBounds`).
#[test]
fn a_populated_ordinal_needs_a_record_in_its_shard() {
    let snapshot = |populated: u64| {
        hand_written("T { int x; }", 2, |out| {
            out.write_vint(5).unwrap(); // the type's max ordinal
            for max in [2, 0] {
                // Shard 0 holds ordinals 0, 2 and 4; shard 1 only 1.
                out.write_vint(max).unwrap();
                out.write_vint(8).unwrap();
                out.write_vlong(1).unwrap();
                out.write_words(&[0x0003_0201]).unwrap();
                out.write_vlong(0).unwrap();
            }
            out.write_i32(1).unwrap();
            out.write_words(&[populated]).unwrap();
        })
    };
    let state = ReadState::read_snapshot(&snapshot(0b1_0111)[..]).unwrap();
    let t = state.object_type("T").unwrap();
    // Ordinal 4 is record 2 of shard 0; ordinal 1 record 0 of shard 1.
    let values: Vec<_> = t
        .populated_ordinals()
        .iter()
        .map(|o| t.read_int(o, 0))
        .collect();
    // Each shard's records hold 1, 2 and 3: zig-zag -1, 1 and -2.
    assert_eq!(values, [Some(-1), Some(-1), Some(1), Some(-2)]);
    // Ordinal 3 would be record 1 of shard 1, which has one record.
    match ReadState::read_snapshot(&snapshot(0b1001)[..]) {
        Err(Error::Decode(err)) => {
            // The error names the type it is in.
            assert_eq!(err.to_string(), "in type T");
            assert!(
                matches!(
                    err.root(),
                    DecodeError::Corrupt("a populated ordinal has no record")
                ),
                "{err:?}"
            );
        }
        other => panic!("{other:?}"),
    }
}

/// A snapshot may declare a chain of single-field primary keys as long as
/// it likes; binding a hash key that expands through all of them is
/// iterative (it recursed once per key: 100,000 types overflowed the
/// stack, aborting the process). The deep input loads on a small stack.
#[test]
fn hash_keys_through_long_key_chains_bind_on_a_small_stack() {
    const N: usize = 100_001;
    let test = concat!(
        module_path!(),
        "::hash_keys_through_long_key_chains_bind_on_a_small_stack"
    );
    crate::test_util::on_small_stack(test, || {
        let mut write = crate::write::WriteState::new();
        for i in 0..=N {
            let text = if i < N {
                format!("T{i} @PrimaryKey(r) {{ T{} r; int x; }}", i + 1)
            } else {
                format!("T{i} @PrimaryKey(v) {{ int v; int x; }}")
            };
            write.add_type(Schema::parse(&text).unwrap()).unwrap();
        }
        write
            .add_type(Schema::parse("S Set<T0> @HashKey(r);").unwrap())
            .unwrap();
        let mut blob = Vec::new();
        write.write_snapshot(&mut blob).unwrap();
        let state = ReadState::read_snapshot(&blob[..]).unwrap();
        let key_types = state.set_type("S").unwrap().hash_key_types();
        assert_eq!(key_types, Some(&[FieldType::Int][..]));
    });
}

/// A one-shard delta of `T { int x; string s; }`, from the state of tag
/// `from` to the state of tag `to`, that adds one record at each of `added`
/// (ascending), whose string is `s`: a few dozen bytes whatever the
/// ordinals.
fn sparse_delta(tags: &[(&str, &str)], from: i64, to: i64, added: &[(u32, &str)]) -> Vec<u8> {
    let header = BlobHeader {
        origin_randomized_tag: from,
        destination_randomized_tag: to,
        tags: tags
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        ..BlobHeader::default()
    };
    hand_written_with(header, "T { int x; string s; }", 1, |out| {
        let max = added.last().map_or(-1, |&(o, _)| o as i32);
        out.write_vint(max).unwrap(); // the shard's max ordinal
        out.write_vlong(0).unwrap(); // removes nothing
        // The added ordinals, gap-encoded: 7-bit groups, high bit set on
        // all but the last.
        let mut gaps = Vec::new();
        let mut previous = 0;
        for &(o, _) in added {
            let gap = o - previous;
            previous = o;
            let mut groups = vec![(gap & 0x7f) as u8];
            let mut rest = gap >> 7;
            while rest > 0 {
                groups.push((rest & 0x7f) as u8 | 0x80);
                rest >>= 7;
            }
            gaps.extend(groups.iter().rev());
        }
        out.write_vlong(gaps.len() as i64).unwrap();
        out.write_bytes(&gaps).unwrap();
        // x: 8 bits; s: an end offset of 8 bits (and its null bit).
        out.write_vint(8).unwrap();
        out.write_vint(9).unwrap();
        let mut fixed = crate::packed::PackedArrayMut::new(17 * added.len() as u64);
        let mut bytes = Vec::new();
        for (k, &(_, s)) in added.iter().enumerate() {
            bytes.extend_from_slice(s.as_bytes());
            fixed.set(17 * k as u64, 8, 2); // x = 1, zig-zag encoded
            fixed.set(17 * k as u64 + 8, 9, bytes.len() as u64);
        }
        let fixed = fixed.freeze();
        let words: Vec<u64> = (0..fixed.bit_len() / 64)
            .map(|w| fixed.get(w * 64, 64))
            .collect();
        out.write_vlong(words.len() as i64).unwrap();
        out.write_words(&words).unwrap();
        out.write_vlong(0).unwrap(); // x has no bytes
        out.write_vlong(bytes.len() as i64).unwrap();
        out.write_bytes(&bytes).unwrap();
    })
}

/// The empty state of `T { int x; string s; }`, of tag 0, read with
/// `options`.
fn empty_t(options: &ReadOptions) -> ReadState {
    let snapshot = hand_written("T { int x; string s; }", 1, |out| {
        out.write_vint(-1).unwrap(); // no records
        out.write_vint(0).unwrap();
        out.write_vint(0).unwrap();
        out.write_vlong(0).unwrap();
        out.write_vlong(0).unwrap();
        out.write_vlong(0).unwrap();
        out.write_i32(0).unwrap(); // no populated ordinals
    });
    options.read_snapshot(&snapshot[..]).unwrap()
}

/// A delta of a few dozen bytes can add one record at any ordinal, which
/// makes the next state as large as its max ordinal says (one of 65 bytes
/// adding ordinal 2^31 - 1 to an empty type took 14 s and 527 MB). Above
/// Java's limit of 2^29 - 1 it is refused, unless the producer says it
/// used Java's partitioned ordinal map; `ReadOptions::max_ordinal` moves
/// the limit either way, for every state derived from the snapshot.
#[test]
fn max_ordinals_are_limited_as_java_limits_them() {
    use crate::blob::header_tags::PARTITIONED_ORDINAL_MAP;
    let top = i32::MAX as u32;
    let refused = |result: Result<ReadState, Error>, max: u32, limit: u32| match result {
        Err(Error::Decode(err)) => {
            assert!(
                matches!(&err, DecodeError::InType { type_name, .. } if type_name == "T"),
                "{err:?}"
            );
            assert!(
                matches!(err.root(), DecodeError::MaxOrdinalLimit { max_ordinal, limit: l }
                    if *max_ordinal == max && *l == limit),
                "{err:?}"
            );
        }
        other => panic!("{other:?}"),
    };
    // The limits: Java's, the partitioned ordinal map's, and a reader's
    // own, which replaces both. (Checked on the options: a delta that is
    // accepted at those limits builds a state of gigabytes of address
    // space, which a test must not.)
    let tags = |partitioned: Option<&str>| {
        partitioned
            .map(|v| (PARTITIONED_ORDINAL_MAP.to_owned(), v.to_owned()))
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let java = (1 << 29) - 1;
    assert_eq!(ReadOptions::new().ordinal_limit(&tags(None)), java);
    assert_eq!(ReadOptions::new().ordinal_limit(&tags(Some("false"))), java);
    assert_eq!(ReadOptions::new().ordinal_limit(&tags(Some("true"))), top);
    for v in [None, Some("true")] {
        let limit = |n| ReadOptions::new().max_ordinal(n).ordinal_limit(&tags(v));
        assert_eq!((limit(1000), limit(top)), (1000, top));
    }

    // Refused before anything is built: by Java's limit, ...
    let empty = empty_t(&ReadOptions::new());
    let at_top = sparse_delta(&[], 0, 1, &[(top, "a")]);
    refused(empty.apply_delta(&at_top[..]), top, java);
    refused(
        empty.apply_delta(&sparse_delta(&[], 0, 1, &[(java + 1, "a")])[..]),
        java + 1,
        java,
    );
    let not_partitioned = sparse_delta(&[(PARTITIONED_ORDINAL_MAP, "false")], 0, 1, &[(top, "a")]);
    refused(empty.apply_delta(&not_partitioned[..]), top, java);
    // ... and by a reader's own, whatever the blob's tags say.
    let partitioned = sparse_delta(&[(PARTITIONED_ORDINAL_MAP, "true")], 0, 1, &[(top, "a")]);
    let strict = empty_t(&ReadOptions::new().max_ordinal(1000));
    refused(strict.apply_delta(&partitioned[..]), top, 1000);
    refused(
        strict.apply_delta(&sparse_delta(&[], 0, 1, &[(1001, "a")])[..]),
        1001,
        1000,
    );
    // The limit itself is accepted, and the limit stays with every state
    // derived from the snapshot.
    let next = strict
        .apply_delta(&sparse_delta(&[], 0, 1, &[(1000, "a")])[..])
        .unwrap();
    assert_eq!(next.object_type("T").unwrap().max_ordinal(), Some(1000));
    refused(
        next.apply_delta(&sparse_delta(&[], 1, 2, &[(1001, "b")])[..]),
        1001,
        1000,
    );
    let relaxed = empty_t(&ReadOptions::new().max_ordinal(1001));
    let next = relaxed
        .apply_delta(&sparse_delta(&[], 0, 1, &[(1000, "a")])[..])
        .unwrap()
        .apply_delta(&sparse_delta(&[], 1, 2, &[(1001, "b")])[..])
        .unwrap();
    assert_eq!(next.object_type("T").unwrap().max_ordinal(), Some(1001));

    // Snapshots are limited alike.
    let snapshot = hand_written("T { int x; }", 1, |out| {
        out.write_vint(1 << 29).unwrap(); // one past the limit
        out.write_vint(0).unwrap();
        out.write_vlong(0).unwrap();
        out.write_vlong(0).unwrap();
        out.write_i32(0).unwrap();
    });
    refused(
        ReadState::read_snapshot(&snapshot[..]),
        1 << 29,
        (1 << 29) - 1,
    );
    assert!(
        ReadOptions::new()
            .max_ordinal(1 << 29)
            .read_snapshot(&snapshot[..])
            .is_ok()
    );
}

/// The holes of a sparse delta are written word-wise, and not at all while
/// they are all zeros: their end offsets keep the offsets of the records
/// after them right whichever way they are written.
#[test]
fn holes_before_and_after_variable_length_data() {
    let empty = empty_t(&ReadOptions::new());
    // Holes before the first bytes (all zeros), then holes after them.
    let added = [(1000, "ab"), (1001, ""), (5000, "cde"), (70_000, "f")];
    let state = empty
        .apply_delta(&sparse_delta(&[], 0, 1, &added)[..])
        .unwrap();
    let t = state.object_type("T").unwrap();
    for (o, s) in added {
        assert_eq!(t.read_str(o, 1).map(|v| v.to_string()), Some(s.to_owned()));
        assert_eq!(t.read_int(o, 0), Some(1));
    }
    assert_eq!(
        t.populated_ordinals().iter().collect::<Vec<_>>(),
        added.map(|(o, _)| o)
    );
    let _ = state.checksum();
}

/// A state produced with Java's partitioned ordinal map holds ordinals of
/// 2^29 and above, which a reader accepts; a write state holds ordinals
/// below 2^29 only (it ignored higher ones when a record was added again,
/// and the record vanished from the next version), so restoring such a
/// state is refused, saying why. Records of 0 bits keep the state small.
#[test]
fn restoring_ordinals_a_write_state_cannot_hold_is_refused() {
    use crate::blob::header_tags::PARTITIONED_ORDINAL_MAP;
    let schema = "T { int x; }";
    let empty = ReadState::read_snapshot(
        &hand_written(schema, 1, |out| {
            out.write_vint(-1).unwrap(); // no records
            out.write_vint(0).unwrap(); // x: 0 bits
            out.write_vlong(0).unwrap(); // no fixed-length words
            out.write_vlong(0).unwrap(); // no bytes for x
            out.write_i32(0).unwrap(); // no populated ordinals
        })[..],
    )
    .unwrap();
    let high = 1u32 << 29;
    let header = BlobHeader {
        origin_randomized_tag: 0,
        destination_randomized_tag: 1,
        tags: [(PARTITIONED_ORDINAL_MAP.to_owned(), "true".to_owned())].into(),
        ..BlobHeader::default()
    };
    let delta = hand_written_with(header, schema, 1, |out| {
        out.write_vint(high as i32).unwrap(); // the shard's max ordinal
        out.write_vlong(0).unwrap(); // removes nothing
        // Adds ordinal 2^29: one gap, in 7-bit groups, high bit on all but
        // the last.
        out.write_vlong(5).unwrap();
        out.write_bytes(&[0x82, 0x80, 0x80, 0x80, 0x00]).unwrap();
        out.write_vint(0).unwrap(); // x: 0 bits
        out.write_vlong(0).unwrap();
        out.write_vlong(0).unwrap();
    });
    let state = empty.apply_delta(&delta[..]).unwrap();
    assert_eq!(
        state.object_type("T").unwrap().populated_ordinals().last(),
        Some(high)
    );

    let mut write = crate::write::WriteState::new();
    write.add_type(Schema::parse(schema).unwrap()).unwrap();
    let err = write.restore_from(&state).unwrap_err();
    assert!(
        matches!(&err, crate::write::Error::PriorState { reason }
            if reason.contains("T") && reason.contains("536870912")),
        "{err}"
    );
}
