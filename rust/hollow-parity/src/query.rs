// SPDX-License-Identifier: Apache-2.0

//! `query --blobs DIR --queries FILE --out FILE [--filter FILE] STEP...`:
//! applies the steps to one consumer-side session, then answers the
//! queries of `FILE` against the final state (`parity/README.md`), byte for
//! byte as the Java (`Main.query`) and Go (`godriver/query.go`) drivers
//! answer them: primary key and hash indexes, and lookups by the hash key
//! of a set or map type in every record of it.

use std::error::Error;
use std::fmt::Write as _;
use std::path::Path;

use hollow_native::index::{HashIndex, UniqueKeyIndex};
use hollow_native::read::{KeyValue, ReadOptions, ReadState, TypeState};
use hollow_native::schema::FieldType;

use crate::args::Args;
use crate::dump::{Session, load_filter};
use crate::json::{self, Value};
use crate::queries::{Queries, Query, QueryKind};

pub(crate) fn run(args: &Args) -> Result<(), Box<dyn Error>> {
    args.allow_only(&["blobs", "queries", "out", "filter"])?;
    let blobs = Path::new(args.require("blobs")?);
    let queries = args.require("queries")?;
    let out = args.require("out")?;
    let options = match args.get("filter") {
        None => ReadOptions::new(),
        Some(path) => ReadOptions::new().filter(load_filter(Path::new(path))?),
    };
    let mut session = Session {
        blobs,
        options,
        state: None,
    };
    let mut state = ReadState::empty();
    for step in args.positional() {
        state = session
            .apply(step)
            .map_err(|e| format!("step {step}: {e}"))?;
    }
    let queries = Queries::load(Path::new(queries))?;
    let mut text = String::from("#hollow-parity-query v1\n");
    for (n, query) in queries.queries.iter().enumerate() {
        answer(&mut text, &state, n, query)?;
    }
    std::fs::write(out, text)?;
    Ok(())
}

/// Appends the answers to query `n`.
fn answer(out: &mut String, state: &ReadState, n: usize, q: &Query) -> Result<(), Box<dyn Error>> {
    let kind = q.kind.name();
    if matches!(q.kind, QueryKind::SetFind | QueryKind::MapFind) {
        let _ = writeln!(out, "query {n} {kind} {}", q.type_name);
        return find_by_hash_key(out, state, q);
    }
    let types = q
        .fields
        .iter()
        .map(|path| field_path_type(state, &q.type_name, path))
        .collect::<Result<Vec<_>, _>>()?;
    let _ = writeln!(
        out,
        "query {n} {kind} {} {}",
        q.type_name,
        q.fields.join(",")
    );
    match q.kind {
        QueryKind::PrimaryKey => {
            let index = UniqueKeyIndex::new(state, &q.type_name, &q.fields)?;
            let _ = writeln!(out, "duplicates {}", index.contains_duplicates());
            for key in &q.keys {
                let ordinal = with_key(key, &types, |key| index.find(key))?;
                write_key(out, key);
                let _ = writeln!(out, " -> {}", ordinal.map_or(-1, i64::from));
            }
        }
        QueryKind::Hash => {
            let index = HashIndex::new(state, &q.type_name, &q.select, &q.fields)?;
            for key in &q.keys {
                let ordinals = with_key(key, &types, |key| {
                    let found: Vec<String> = index
                        .find_matches(key)
                        .iter()
                        .map(|o| o.to_string())
                        .collect();
                    found.join(",")
                })?;
                write_key(out, key);
                let _ = writeln!(out, " -> [{ordinals}]");
            }
        }
        QueryKind::SetFind | QueryKind::MapFind => unreachable!("answered above"),
    }
    Ok(())
}

/// Looks each key up, by the type's hash key, in every set (map) of the
/// type, and lists the records it was found in: `<set>:<element>` or
/// `<map>:<key>=<value>`. A type whose hash key cannot be bound finds
/// nothing.
fn find_by_hash_key(out: &mut String, state: &ReadState, q: &Query) -> Result<(), Box<dyn Error>> {
    let t = state
        .type_state(&q.type_name)
        .ok_or_else(|| format!("type {} not found", q.type_name))?;
    let key_types = match (q.kind, t) {
        (QueryKind::SetFind, TypeState::Set(set)) => set.hash_key_types(),
        (QueryKind::MapFind, TypeState::Map(map)) => map.hash_key_types(),
        _ => {
            return Err(
                format!("{}: {} is a {} type", q.kind.name(), q.type_name, t.kind()).into(),
            );
        }
    };
    for key in &q.keys {
        let mut found = Vec::new();
        if let Some(types) = key_types {
            with_key(key, types, |key| match t {
                TypeState::Set(sets) => {
                    for set in sets.records() {
                        if let Some(element) = set.find(key) {
                            found.push(format!("{}:{element}", set.ordinal()));
                        }
                    }
                }
                TypeState::Map(maps) => {
                    for map in maps.records() {
                        if let Some((k, v)) = map.find(key) {
                            found.push(format!("{}:{k}={v}", map.ordinal()));
                        }
                    }
                }
                TypeState::Object(_) | TypeState::List(_) => {}
            })?;
        }
        write_key(out, key);
        let _ = writeln!(out, " -> [{}]", found.join(","));
    }
    Ok(())
}

/// Appends a key tuple as the drivers print it.
fn write_key(out: &mut String, key: &[Value]) {
    json::write_key_tuple(out, key);
}

/// The type of the field `path` ends at, from `type_name`: as the Go
/// driver's `fieldPathType` (and Java's `PrimaryKey.getFieldType`) resolve
/// it, a path that ends at a reference to a type with a single field
/// continues into that field.
fn field_path_type(state: &ReadState, type_name: &str, path: &str) -> Result<FieldType, String> {
    let parts: Vec<&str> = path.split('.').collect();
    let mut type_name = type_name;
    // A path through single-field types that refer to themselves would
    // never end.
    for i in 0..parts.len() + state.types().len() + 1 {
        let Some(objects) = state.object_type(type_name) else {
            return Err(format!(
                "field path {path}: {type_name} is not an object type"
            ));
        };
        let fields = objects.schema().fields();
        let field = if let Some(part) = parts.get(i) {
            fields
                .iter()
                .rev()
                .find(|f| f.name() == *part)
                .ok_or_else(|| format!("field path {path}: no field {part} in {type_name}"))?
        } else if let [field] = fields {
            field
        } else {
            return Err(format!(
                "field path {path} ends at multi-field type {type_name}"
            ));
        };
        match field.field_type() {
            FieldType::Reference(target) => type_name = target,
            scalar => return Ok(scalar.clone()),
        }
    }
    Err(format!("field path {path} never ends"))
}

/// Converts a key tuple to the fields' types as the Go driver's
/// `keyValues` and `scalarValue` do, and calls `f` with it.
fn with_key<T>(
    key: &[Value],
    types: &[FieldType],
    f: impl FnOnce(&[KeyValue<'_>]) -> T,
) -> Result<T, String> {
    if key.len() != types.len() {
        return Err(format!(
            "key has {} values, index has {} fields",
            key.len(),
            types.len()
        ));
    }
    // Bytes are given in hex: decoded first, so that the values can borrow
    // them.
    let decoded = key
        .iter()
        .zip(types)
        .map(|(value, t)| match (t, value) {
            (FieldType::Bytes, Value::String(hex)) => unhex(hex).map(Some),
            (FieldType::Bytes, _) => Err("expected hex string".to_owned()),
            _ => Ok(None),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let values = key
        .iter()
        .zip(types)
        .zip(&decoded)
        .map(|((value, t), bytes)| key_value(value, t, bytes.as_deref()))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(f(&values))
}

/// One key value converted to a field type.
fn key_value<'a>(
    value: &'a Value,
    t: &FieldType,
    bytes: Option<&'a [u8]>,
) -> Result<KeyValue<'a>, String> {
    let number = || match value {
        Value::Number(n) => Ok(n),
        other => Err(format!("expected a number, found {}", other.kind())),
    };
    let integer = |bits: u32| -> Result<i64, String> {
        let n = number()?;
        n.as_i64()
            .filter(|v| bits == 64 || i32::try_from(*v).is_ok())
            .ok_or_else(|| format!("{} is not an integer of {bits} bits", n_text(value)))
    };
    Ok(match t {
        FieldType::Int | FieldType::Reference(_) => KeyValue::Int(integer(32)? as i32),
        FieldType::Long => KeyValue::Long(integer(64)?),
        FieldType::Float => KeyValue::Float(number()?.as_f32()),
        FieldType::Double => KeyValue::Double(number()?.as_f64()),
        FieldType::Boolean => KeyValue::Bool(value.as_bool().ok_or("expected boolean")?),
        FieldType::String => KeyValue::String(value.as_str().ok_or("expected string")?),
        FieldType::Bytes => KeyValue::Bytes(bytes.unwrap_or_default()),
    })
}

/// A value's JSON text, for an error message.
fn n_text(value: &Value) -> String {
    value.to_json()
}

/// Decodes hex digits.
fn unhex(hex: &str) -> Result<Vec<u8>, String> {
    if hex.len() % 2 != 0 {
        return Err(format!("odd length hex string {hex:?}"));
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| {
            hex.get(i..i + 2)
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .ok_or_else(|| format!("invalid hex string {hex:?}"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(name: &str) -> ReadState {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../hollow-native/tests/data")
            .join(name);
        ReadState::read_snapshot(std::fs::File::open(path).unwrap()).unwrap()
    }

    /// Field types resolve as the other drivers resolve them: through
    /// references, and into a single-field type at the end.
    #[test]
    fn field_path_types() {
        let state = state("edge-dedup-snapshot-1.blob");
        assert_eq!(field_path_type(&state, "Movie", "id"), Ok(FieldType::Long));
        assert_eq!(
            field_path_type(&state, "Movie", "title"),
            Ok(FieldType::String)
        );
        assert_eq!(
            field_path_type(&state, "Movie", "title.value"),
            Ok(FieldType::String)
        );
        assert!(field_path_type(&state, "Movie", "tags").is_err());
        assert!(field_path_type(&state, "Movie", "nope").is_err());
    }

    /// Keys convert as Go's `scalarValue` converts them, and refuse what it
    /// refuses.
    #[test]
    fn keys_convert_as_go_converts_them() {
        let key = json::parse(r#"[1, 2, 1.5, "a", true, "0aff"]"#).unwrap();
        let key = key.as_array().unwrap();
        let types = [
            FieldType::Int,
            FieldType::Long,
            FieldType::Float,
            FieldType::String,
            FieldType::Boolean,
            FieldType::Bytes,
        ];
        let values = with_key(key, &types, |k| format!("{k:?}")).unwrap();
        assert_eq!(
            values,
            "[Int(1), Long(2), Float(1.5), String(\"a\"), Bool(true), Bytes([10, 255])]"
        );
        let too_big = json::parse("[3000000000]").unwrap();
        assert!(with_key(too_big.as_array().unwrap(), &[FieldType::Int], |_| ()).is_err());
        let fraction = json::parse("[1.5]").unwrap();
        assert!(with_key(fraction.as_array().unwrap(), &[FieldType::Long], |_| ()).is_err());
        assert!(with_key(key, &types[..1], |_| ()).is_err(), "wrong length");
    }

    /// Lookups allocate nothing: by hash key in sets and maps, and in both
    /// indexes, for typed and dynamic keys, non-ASCII text included.
    #[test]
    fn lookups_allocate_nothing() {
        use crate::alloc::thread_allocations;
        use hollow_native::read::Key;

        let shelves = state("collections-snapshot-1.blob");
        let edge = state("index-edge-snapshot.blob");
        let sets = shelves.set_type("SetOfTag").unwrap();
        let maps = shelves.map_type("MapOfTagToBook").unwrap();
        let by_id = UniqueKeyIndex::new(&edge, "Rec", ["id"]).unwrap();
        let by_text = UniqueKeyIndex::new(&edge, "Rec", ["i", "s"]).unwrap();
        let by_tag = HashIndex::new(&edge, "Rec", "", ["tags.element.label.value"]).unwrap();
        let by_pair = HashIndex::new(&edge, "Rec", "", ["i", "s"]).unwrap();
        let dynamic = [KeyValue::Int(1), KeyValue::String("h\u{e9}llo")];
        let mut found = 0u64;
        let mut count = |hit: bool| found += u64::from(hit);
        let before = thread_allocations();
        for _ in 0..10 {
            for set in sets.records() {
                count(set.find("ros\u{e9}").is_some());
                count(set.find("red").is_some());
                count(set.find(&dynamic[1..]).is_some());
                count(set.contains(0));
            }
            for map in maps.records() {
                count(map.find("red").is_some());
                count(map.get(0).is_some());
            }
            count(by_id.find(4i64).is_some());
            count(by_text.find((1, "h\u{e9}llo")).is_some());
            count(by_text.find(&dynamic[..]).is_some());
            count(by_tag.find_matches("alice").iter().count() == 2);
            count(by_tag.find_matches("\u{65e5}\u{672c}").is_empty());
            count(by_pair.find_matches(&dynamic[..]).len() == 1);
            count(dynamic[..].field_count() == 2);
        }
        assert_eq!(thread_allocations() - before, 0, "lookups allocated");
        assert!(found > 0);
        // The counter counts.
        let boxed = std::hint::black_box(Box::new(found));
        assert_eq!(thread_allocations() - before, 1, "{boxed}");
    }
}
