// SPDX-License-Identifier: Apache-2.0

//! The indexes against Java's answers on edge cases: nulls, the values
//! Hollow reads nulls as, NaN and -0, duplicates, references that expand,
//! empty paths, select paths, and matches across lists, sets and maps.
//!
//! `tests/data/index-edge-snapshot.blob` is the edge fixture of Go's index
//! tests (`go/index/edge_fixture_test.go`), `index-edge-probe.txt` the
//! query script Go's `probe_java_test.go` writes for it, and
//! `index-edge-probe.golden` the answers of Java's `HollowPrimaryKeyIndex`
//! and `HollowHashIndex` to that script (`go/index/testdata`); see
//! `tests/data/README.md`.

use std::fmt::Write as _;

mod perf;
mod updates;

use super::*;
use crate::read::tests::data;
use crate::read::{FieldValue, KeyValue, Ordinal};
use crate::schema::FieldType;

/// A probe value, owned: `int:1`, `long:-1`, `float:<bits>`,
/// `double:<bits>`, `bool:true`, `string:<query-escaped>`, `bytes:<hex>`,
/// or `null`.
#[derive(Debug)]
enum Probe {
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Bool(bool),
    String(String),
    Bytes(Vec<u8>),
    Null,
}

impl Probe {
    fn parse(text: &str) -> Probe {
        if text == "null" {
            return Probe::Null;
        }
        let (kind, v) = text.split_once(':').expect("kind:value");
        match kind {
            "int" => Probe::Int(v.parse().unwrap()),
            "long" => Probe::Long(v.parse().unwrap()),
            "float" => Probe::Float(f32::from_bits(u32::from_str_radix(v, 16).unwrap())),
            "double" => Probe::Double(f64::from_bits(u64::from_str_radix(v, 16).unwrap())),
            "bool" => Probe::Bool(v == "true"),
            "string" => Probe::String(query_unescape(v)),
            "bytes" => Probe::Bytes(
                (0..v.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&v[i..i + 2], 16).unwrap())
                    .collect(),
            ),
            _ => panic!("bad probe value {text}"),
        }
    }

    fn key_value(&self) -> KeyValue<'_> {
        match self {
            Probe::Int(v) => KeyValue::Int(*v),
            Probe::Long(v) => KeyValue::Long(*v),
            Probe::Float(v) => KeyValue::Float(*v),
            Probe::Double(v) => KeyValue::Double(*v),
            Probe::Bool(v) => KeyValue::Bool(*v),
            Probe::String(v) => KeyValue::String(v),
            Probe::Bytes(v) => KeyValue::Bytes(v),
            Probe::Null => KeyValue::Null,
        }
    }
}

/// Go's `url.QueryUnescape`.
fn query_unescape(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap()
}

/// Go's `url.QueryEscape`.
fn query_escape(s: &str) -> String {
    let mut out = String::new();
    for &b in s.as_bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(b));
            }
            b' ' => out.push('+'),
            _ => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

/// A key value as the Java probe prints it.
fn format_value(value: Option<FieldValue<'_>>) -> String {
    match value {
        None => "null".to_owned(),
        Some(FieldValue::Int(v)) => format!("int:{v}"),
        Some(FieldValue::Ref(v)) => format!("int:{v}"),
        Some(FieldValue::Long(v)) => format!("long:{v}"),
        Some(FieldValue::Float(v)) => format!("float:{:08x}", v.to_bits()),
        Some(FieldValue::Double(v)) => format!("double:{:016x}", v.to_bits()),
        Some(FieldValue::Bool(v)) => format!("bool:{v}"),
        Some(FieldValue::String(v)) => format!("string:{}", query_escape(&v.to_string())),
        Some(FieldValue::Bytes(v)) => {
            let mut s = "bytes:".to_owned();
            for b in v {
                let _ = write!(s, "{b:02x}");
            }
            s
        }
    }
}

fn format_key(key: Vec<Option<FieldValue<'_>>>) -> String {
    key.into_iter()
        .map(format_value)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Answers the probe script as Go's `runProbe` does.
fn run_probe(state: &ReadState, script: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut unique: Option<UniqueKeyIndex> = None;
    let mut hash: Option<HashIndex> = None;
    let paths = |list: &str| -> Vec<String> {
        list.replace("<empty>", "")
            .split(',')
            .map(str::to_owned)
            .collect()
    };
    for line in script.trim().lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let line = parts.join(" ");
        match parts[0] {
            "pk" | "pkrk" => {
                unique = None;
                hash = None;
                let index = UniqueKeyIndex::new(state, parts[1], paths(parts[2]));
                if parts[0] == "pkrk" {
                    let ordinal: Ordinal = parts[3].parse().unwrap();
                    let answer = match &index {
                        Err(_) => "index error".to_owned(),
                        Ok(index) => index
                            .record_key(ordinal)
                            .map_or_else(|| "none".to_owned(), format_key),
                    };
                    out.push(format!("{line} -> {answer}"));
                    continue;
                }
                match index {
                    Ok(index) => {
                        unique = Some(index);
                        out.push(format!("{line} -> index ok"));
                    }
                    Err(_) => out.push(format!("{line} -> index error")),
                }
            }
            "hash" => {
                unique = None;
                hash = None;
                let select = if parts[2] == "<root>" { "" } else { parts[2] };
                let matches = parts
                    .get(3)
                    .map_or_else(|| vec![String::new()], |m| paths(m));
                match HashIndex::with_select(state, parts[1], select, matches) {
                    Ok(index) => {
                        hash = Some(index);
                        out.push(format!("{line} -> index ok"));
                    }
                    Err(_) => out.push(format!("{line} -> index error")),
                }
            }
            "key" => {
                let probes: Vec<Probe> = parts[1..].iter().map(|p| Probe::parse(p)).collect();
                let key: Vec<KeyValue<'_>> = probes.iter().map(Probe::key_value).collect();
                let answer = if let Some(index) = &unique {
                    index.find(&key[..]).map_or(-1, i64::from).to_string()
                } else if let Some(index) = &hash {
                    let found: Vec<String> = index
                        .find_matches(&key[..])
                        .iter()
                        .map(|o| o.to_string())
                        .collect();
                    format!("[{}]", found.join(","))
                } else {
                    "no index".to_owned()
                };
                out.push(format!("{line} -> {answer}"));
            }
            "dups" => {
                let Some(index) = &unique else {
                    out.push("dups -> no index".to_owned());
                    continue;
                };
                let mut lines: Vec<String> = index
                    .duplicate_keys()
                    .map(|d| format!("dup {} {}", d.count, format_key(d.key)))
                    .collect();
                lines.sort();
                out.push(format!(
                    "dups -> {} {}",
                    index.contains_duplicates(),
                    lines.join(" | ")
                ));
            }
            other => panic!("bad probe line {other}"),
        }
    }
    out
}

/// The differences from Java that are deliberate, as Go's
/// `allowedDifference` lists them: where Java throws on a lookup (a null it
/// cannot hash, a key of the wrong boxed type), the index finds nothing or
/// converts the key; where Java fails to build an index, building returns
/// an error; and Java's duplicate scan can report a key twice, with
/// different counts, where each key is reported once with its count.
fn allowed_difference(java: &str, got: &str) -> bool {
    let (jq, ja) = java.split_once(" -> ").unwrap();
    let (gq, ga) = got.split_once(" -> ").unwrap();
    if jq != gq {
        return false;
    }
    match ja {
        "error NullPointerException" | "error IllegalArgumentException" => ga == "-1" || ga == "[]",
        "error ClassCastException" => true,
        _ if ja.starts_with("index error") => ga == "index error",
        _ if jq == "dups" => same_duplicates(ja, ga),
        _ => false,
    }
}

/// Compares duplicate reports, folding a key Java reports more than once
/// into one with the highest count.
fn same_duplicates(java: &str, got: &str) -> bool {
    fn parse(s: &str) -> (&str, std::collections::BTreeMap<&str, usize>) {
        let (flag, rest) = s.split_once(' ').unwrap_or((s, ""));
        let mut keys = std::collections::BTreeMap::new();
        for d in rest.split(" | ").map(str::trim).filter(|d| !d.is_empty()) {
            let mut parts = d.splitn(3, ' ');
            let (_, count, key) = (parts.next(), parts.next().unwrap(), parts.next().unwrap());
            let count: usize = count.parse().unwrap();
            let c = keys.entry(key).or_insert(0);
            *c = count.max(*c);
        }
        (flag, keys)
    }
    parse(java) == parse(got)
}

/// Every answer is Java's, but for the deliberate differences.
#[test]
fn indexes_match_java_on_edge_cases() {
    let state = ReadState::read_snapshot(&data("index-edge-snapshot.blob")[..]).unwrap();
    let script = String::from_utf8(data("index-edge-probe.txt")).unwrap();
    let golden = String::from_utf8(data("index-edge-probe.golden")).unwrap();
    let want: Vec<&str> = golden.trim().lines().collect();
    let got = run_probe(&state, &script);
    assert_eq!(got.len(), want.len());
    let mut wrong = Vec::new();
    for (n, (java, got)) in want.iter().zip(&got).enumerate() {
        if java != got && !allowed_difference(java, got) {
            wrong.push(format!("line {}:\n Java {java}\n Rust {got}", n + 1));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The edge fixture's state.
fn edge_state() -> ReadState {
    ReadState::read_snapshot(&data("index-edge-snapshot.blob")[..]).unwrap()
}

/// A key read from a record is found again, except where Java's
/// `getMatchingOrdinal` rejects it: a null of a field other than `boolean`
/// and `string`, which `check_key` reports. The values Hollow reads nulls as
/// find the null records.
#[test]
fn record_keys_round_trip_through_find_as_in_java() {
    let state = edge_state();
    let recs = state.object_type("Rec").unwrap();
    for field in ["id", "i", "l", "b", "f", "d", "s", "by", "name!"] {
        let index = UniqueKeyIndex::new(&state, "Rec", [field]).unwrap();
        for ordinal in recs.populated_ordinals() {
            let key = index.record_key(ordinal).unwrap();
            // Strings are looked up by their text.
            let texts: Vec<Option<String>> = key
                .iter()
                .map(|v| match v {
                    Some(FieldValue::String(s)) => Some(s.to_string()),
                    _ => None,
                })
                .collect();
            let values: Vec<KeyValue<'_>> = key
                .iter()
                .zip(&texts)
                .map(|(v, text)| match (v, text) {
                    (_, Some(text)) => KeyValue::String(text),
                    (None, _) => KeyValue::Null,
                    (Some(FieldValue::Int(v)), _) => KeyValue::Int(*v),
                    (Some(FieldValue::Long(v)), _) => KeyValue::Long(*v),
                    (Some(FieldValue::Float(v)), _) => KeyValue::Float(*v),
                    (Some(FieldValue::Double(v)), _) => KeyValue::Double(*v),
                    (Some(FieldValue::Bool(v)), _) => KeyValue::Bool(*v),
                    (Some(FieldValue::Bytes(v)), _) => KeyValue::Bytes(v),
                    (Some(FieldValue::Ref(v)), _) => KeyValue::Ref(*v),
                    (Some(FieldValue::String(_)), None) => unreachable!("strings have a text"),
                })
                .collect();
            let text = format!("{key:?}");
            let null_looked_up = matches!(field, "b" | "s");
            if key[0].is_some() || null_looked_up {
                assert_eq!(index.check_key(&values[..]), Ok(()), "{field} {text:?}");
                let found = index
                    .find(&values[..])
                    .unwrap_or_else(|| panic!("{field} {text:?}"));
                assert_eq!(index.record_key(found), Some(key.clone()), "{field}");
            } else {
                assert_eq!(
                    index.check_key(&values[..]),
                    Err(Error::NullKeyValue { position: 0 }),
                    "{field}"
                );
                assert_eq!(index.find(&values[..]), None, "{field}");
            }
        }
    }
    // Record 2 has every field null.
    let null_record = 2;
    for (field, null) in [
        ("i", KeyValue::Int(i32::MIN)),
        ("l", KeyValue::Long(i64::MIN)),
        ("name!", KeyValue::Int(-1)),
    ] {
        let index = UniqueKeyIndex::new(&state, "Rec", [field]).unwrap();
        assert_eq!(index.check_key(null), Ok(()), "{field}");
        assert_eq!(index.find(null), Some(null_record), "{field}");
    }
    let index = UniqueKeyIndex::new(&state, "Rec", ["i", "s"]).unwrap();
    assert_eq!(
        index.check_key(1),
        Err(Error::KeyLength {
            expected: 2,
            found: 1
        })
    );
    assert_eq!(
        index.check_key(("x", "x")),
        Err(Error::KeyValueType {
            position: 0,
            field_type: FieldType::Int
        })
    );
    assert_eq!(index.check_key((1i64, "x")), Ok(()));
    assert_eq!(index.find((1i64, "héllo")), Some(1));
    let floats = UniqueKeyIndex::new(&state, "Rec", ["f"]).unwrap();
    assert_eq!(
        floats.check_key(f64::NAN),
        Ok(()),
        "NaN is a key that matches nothing"
    );
    assert_eq!(floats.find(f64::NAN), None);
}

/// A key path through a null reference cannot be indexed, as Java's
/// `HollowPrimaryKeyIndex` cannot (it throws a `NullPointerException`).
#[test]
fn a_key_path_through_a_null_reference_fails_the_build() {
    let state = edge_state();
    for path in ["name", "name.value"] {
        let err = UniqueKeyIndex::new(&state, "Rec", [path]).unwrap_err();
        assert_eq!(
            err,
            Error::NullKeyField {
                type_name: "Rec".to_owned(),
                path: path.to_owned(),
                ordinal: 2,
            }
        );
    }
}

/// Keys of more fields than a lookup keeps at hand, by tuple and by slice.
#[test]
fn keys_of_six_fields() {
    let state = edge_state();
    let fields = ["i", "s", "b", "l", "id", "f"];
    let unique = UniqueKeyIndex::new(&state, "Rec", fields).unwrap();
    assert_eq!(unique.find((1, "a", true, 10i64, 0i64, 1.5f32)), Some(0));
    assert_eq!(unique.find((1, "a", true, 10i64, 0i64, 2.5f32)), None);
    let key = [
        KeyValue::Int(1),
        KeyValue::String("a"),
        KeyValue::Bool(true),
        KeyValue::Long(10),
        KeyValue::Long(0),
        KeyValue::Double(1.5),
    ];
    assert_eq!(unique.find(&key[..]), Some(0));
    let hash = HashIndex::new(&state, "Rec", fields).unwrap();
    let found: Vec<Ordinal> = hash.find_matches(&key[..]).iter().collect();
    assert_eq!(found, [0]);
}

/// Types that are empty, missing, not object types; no paths; a path that
/// names no field.
#[test]
fn empty_and_missing_types() {
    let state = edge_state();
    let empty = UniqueKeyIndex::new(&state, "Empty", ["x"]).unwrap();
    assert_eq!(empty.find(0), None);
    assert!(!empty.contains_duplicates());
    assert_eq!(empty.record_key(0), None);
    assert!(
        HashIndex::new(&state, "Empty", ["x"])
            .unwrap()
            .find_matches(0)
            .is_empty()
    );
    assert_eq!(
        UniqueKeyIndex::new(&state, "Nope", ["x"]).unwrap_err(),
        Error::NoSuchType {
            type_name: "Nope".to_owned()
        }
    );
    assert!(matches!(
        HashIndex::new(&state, "ListOfTag", ["x"]),
        Err(Error::NotAnObjectType { .. })
    ));
    assert!(matches!(
        UniqueKeyIndex::primary_key(&state, "Tag"),
        Err(Error::NoPrimaryKey { .. })
    ));
    assert_eq!(
        UniqueKeyIndex::new(&state, "Rec", [""; 0]).unwrap_err(),
        Error::NoFieldPaths
    );
    assert_eq!(
        HashIndex::new(&state, "Rec", [""; 0]).unwrap_err(),
        Error::NoFieldPaths
    );
    assert!(matches!(
        UniqueKeyIndex::new(&state, "Rec", ["!"]),
        Err(Error::InvalidFieldPath { .. })
    ));
    // The primary key, declared or given, is the same index.
    let by_pk = UniqueKeyIndex::primary_key(&state, "Rec").unwrap();
    assert_eq!(by_pk.field_paths(), ["id"]);
    assert_eq!(by_pk.field_types(), [FieldType::Long]);
    assert_eq!(by_pk.find(-1i64), Some(6));
}

/// A key whose type a filter removed cannot be bound; an index that does
/// not cross it can.
#[test]
fn indexes_over_a_filtered_state() {
    let state = crate::read::ReadOptions::new()
        .filter(crate::read::TypeFilter::new().exclude("String"))
        .read_snapshot(&data("index-edge-snapshot.blob")[..])
        .unwrap();
    assert!(matches!(
        UniqueKeyIndex::new(&state, "Holder", ["name"]),
        Err(Error::InvalidFieldPath { .. })
    ));
    assert!(matches!(
        HashIndex::new(&state, "Rec", ["name.value"]),
        Err(Error::InvalidFieldPath { .. })
    ));
    let by_box = UniqueKeyIndex::new(&state, "Holder", ["box"]).unwrap();
    assert_eq!(by_box.find(2), Some(1));
}

/// A type in several shards: every record is found, and a hash index
/// returns each group's ordinals ascending.
#[test]
fn sharded_types() {
    let state = ReadState::read_snapshot(&data("collections-snapshot-1.blob")[..]).unwrap();
    let books = state.object_type("Book").unwrap();
    assert_eq!(books.shard_count(), 2);
    let by_n = UniqueKeyIndex::new(&state, "Book", ["n"]).unwrap();
    let n = books.field_index("n").unwrap();
    let by_parity = HashIndex::new(&state, "Book", ["title.value"]).unwrap();
    for ordinal in books.populated_ordinals() {
        let value = books.read_int(ordinal, n).unwrap();
        assert_eq!(by_n.find(value), Some(ordinal));
        let title = format!("book {value}");
        let found: Vec<Ordinal> = by_parity.find_matches(title.as_str()).iter().collect();
        assert!(found.contains(&ordinal), "{title}");
        assert!(found.is_sorted());
    }
}

/// An index follows a state: over a state that shares its type states it
/// shares its tables, over another it is rebuilt, and either way it answers
/// in the state it holds.
#[test]
fn updated_shares_or_rebuilds() {
    let state = edge_state();
    let unique = UniqueKeyIndex::new(&state, "Rec", ["id"]).unwrap();
    let hash = HashIndex::new(&state, "Rec", ["tags.element.label.value"]).unwrap();
    let same = state.clone();
    let shared = unique.updated(&same).unwrap();
    assert!(shared.shares_table_with(&unique));
    let shared_hash = hash.updated(&same).unwrap();
    assert!(shared_hash.shares_table_with(&hash));
    let other = edge_state();
    let rebuilt = unique.updated(&other).unwrap();
    assert!(!rebuilt.shares_table_with(&unique));
    assert!(std::ptr::eq(
        rebuilt.state().types().as_ptr(),
        other.types().as_ptr()
    ));
    assert_eq!(rebuilt.find(3i64), unique.find(3i64));
    let rebuilt_hash = hash.updated(&other).unwrap();
    assert!(!rebuilt_hash.shares_table_with(&hash));
    assert_eq!(
        rebuilt_hash
            .find_matches("alice")
            .iter()
            .collect::<Vec<_>>(),
        hash.find_matches("alice").iter().collect::<Vec<_>>()
    );
    // A state without the type cannot be indexed.
    assert!(matches!(
        unique.updated(&ReadState::empty()),
        Err(Error::NoSuchType { .. })
    ));
}

/// The view of a lookup's result: by index, from both ends, membership.
#[test]
fn matches_read_the_index_in_place() {
    let state = edge_state();
    let hash = HashIndex::new(&state, "Rec", ["i"]).unwrap();
    let m = hash.find_matches(1);
    assert_eq!(m.len(), 3);
    assert_eq!(m.iter().collect::<Vec<_>>(), [0, 1, 6]);
    assert_eq!(m.iter().rev().collect::<Vec<_>>(), [6, 1, 0]);
    assert_eq!((m.get(2), m.get(3)), (Some(6), None));
    assert!(m.contains(1) && !m.contains(2) && !m.contains(7));
    assert_eq!(format!("{m:?}"), "[0, 1, 6]");
    let mut it = m.iter();
    assert_eq!((it.next(), it.next_back(), it.len()), (Some(0), Some(6), 1));
    assert_eq!(it.fold(10, |a, b| a * 10 + b), 101);
    let none = Matches::default();
    assert!(none.is_empty() && none.get(0).is_none() && !none.contains(0));
    assert_eq!(none.iter().count(), 0);
    assert_eq!(none.iter().fold(10, |a, b| a * 10 + b), 10);
    assert!(hash.approx_heap_size() > 0);
    assert_eq!(hash.match_field_types(), [FieldType::Int]);
    assert_eq!(
        HashIndex::new(&state, "Rec", ["tags.element"])
            .unwrap()
            .match_field_types(),
        [FieldType::Reference("Tag".to_owned())]
    );
    let _ = format!("{hash:?}");
}

/// Indexes and lookup results can be shared between threads.
#[test]
fn types_are_send_and_sync() {
    fn check<T: Send + Sync>() {}
    check::<UniqueKeyIndex>();
    check::<HashIndex>();
    check::<Matches<'static>>();
    check::<Error>();
}
