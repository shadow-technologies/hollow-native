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

use super::*;
use crate::read::tests::data;
use crate::read::{FieldValue, KeyValue, Ordinal};

/// A probe value, owned: `int:1`, `long:-1`, `float:<bits>`,
/// `double:<bits>`, `bool:true`, `string:<query-escaped>`, `bytes:<hex>`,
/// or `null`.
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
    key.into_iter().map(format_value).collect::<Vec<_>>().join(" ")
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
                let matches = parts.get(3).map_or_else(|| vec![String::new()], |m| paths(m));
                match HashIndex::new(state, parts[1], select, matches) {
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
        "error NullPointerException" | "error IllegalArgumentException" => {
            ga == "-1" || ga == "[]"
        }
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
