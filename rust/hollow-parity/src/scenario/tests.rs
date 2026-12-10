// SPDX-License-Identifier: Apache-2.0

//! The scenario model against inline documents, error cases, the
//! hand-written scenarios of `parity/scenarios/` and a scenario the Go
//! orchestrator generated (`tests/data/README.md`).

use std::fs;
use std::path::PathBuf;

use super::*;
use crate::json::{self, Number};

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn from_text(text: &str) -> Result<Scenario, InputError> {
    Scenario::from_value(
        json::parse(text).unwrap(),
        Path::new("/dir"),
        "scenario.json",
    )
}

fn records(cycle: &Cycle) -> Vec<Record> {
    cycle
        .records()
        .unwrap()
        .map(|r| r.unwrap().into_owned())
        .collect()
}

/// A scratch directory removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("hollow-parity-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn reads_every_member() {
    let s = from_text(
        r#"{
          "name": "n", "schema": "S { int a; }",
          "numShards": {"Movie": 4, "String": 1},
          "targetMaxTypeShardSize": 65536, "typeResharding": true,
          "somethingNew": [1, {"a": 2}],
          "cycles": [
            {"version": 1, "records": [{"type": "S", "data": {"a": 1}}, {"type": "S", "data": [1, 2]}]},
            {"version": 9223372036854775807, "schema": "T { int b; }", "recordsFile": "c.jsonl", "records": []},
            {"version": 3},
            {"version": 4, "schema": "", "recordsFile": "", "records": null, "extra": true}
          ]
        }"#,
    )
    .unwrap();
    assert_eq!(s.name, "n");
    assert_eq!(s.schema, "S { int a; }");
    assert_eq!(s.num_shards.get("Movie"), Some(&4));
    assert_eq!(s.num_shards.get("String"), Some(&1));
    assert_eq!(s.num_shards.len(), 2);
    assert_eq!(s.target_max_type_shard_size, Some(65536));
    assert!(s.type_resharding);
    let versions: Vec<i64> = s.cycles.iter().map(|c| c.version).collect();
    assert_eq!(versions, [1, i64::MAX, 3, 4]);
    let first = records(&s.cycles[0]);
    assert_eq!(first.len(), 2);
    assert_eq!(first[0].type_name, "S");
    assert_eq!(first[0].data.get("a").and_then(Value::as_i64), Some(1));
    assert_eq!(first[1].data.to_json(), "[1,2]");
    assert!(s.cycles[0].records_file().is_none());
    // A records file wins over inline records and is relative to the
    // scenario's directory.
    assert_eq!(s.cycles[1].records_file(), Some(Path::new("/dir/c.jsonl")));
    assert_eq!(s.cycles[1].schema.as_deref(), Some("T { int b; }"));
    // Neither: an empty state. An empty schema or file name is none.
    assert!(records(&s.cycles[2]).is_empty());
    assert!(records(&s.cycles[3]).is_empty());
    assert_eq!(s.cycles[3].schema, None);
    assert!(s.cycles[3].records_file().is_none());
}

#[test]
fn optional_settings_default() {
    let s = from_text(r#"{"name":"n","schema":"","cycles":[]}"#).unwrap();
    assert!(s.num_shards.is_empty());
    assert_eq!(s.target_max_type_shard_size, None);
    assert!(!s.type_resharding);
    assert!(s.cycles.is_empty());
    let s = from_text(
        r#"{"name":"n","schema":"x","numShards":null,"targetMaxTypeShardSize":0,"typeResharding":null,"cycles":[]}"#,
    )
    .unwrap();
    assert_eq!(s.target_max_type_shard_size, None);
}

#[test]
fn errors_name_the_member() {
    let cases: &[(&str, &str)] = &[
        ("[]", "scenario.json: expected an object, found array"),
        (
            r#"{"schema":"x","cycles":[]}"#,
            "scenario.json: name: missing required member",
        ),
        (
            r#"{"name":1,"schema":"x","cycles":[]}"#,
            "scenario.json: name: expected a string, found number",
        ),
        (
            r#"{"name":"n","cycles":[]}"#,
            "scenario.json: schema: missing required member",
        ),
        (
            r#"{"name":"n","schema":"x"}"#,
            "scenario.json: cycles: missing required member",
        ),
        (
            r#"{"name":"n","schema":"x","cycles":{}}"#,
            "scenario.json: cycles: expected an array, found object",
        ),
        (
            r#"{"name":"n","schema":"x","cycles":[],"numShards":[1]}"#,
            "scenario.json: numShards: expected an object, found array",
        ),
        (
            r#"{"name":"n","schema":"x","cycles":[],"numShards":{"A":"2"}}"#,
            "scenario.json: numShards: expected integer shard counts, found string",
        ),
        (
            r#"{"name":"n","schema":"x","cycles":[],"numShards":{"A":0}}"#,
            "scenario.json: numShards: A: shard count 0 is not positive",
        ),
        (
            r#"{"name":"n","schema":"x","cycles":[],"numShards":{"A":4294967297}}"#,
            "scenario.json: numShards: A: shard count 4294967297 is not positive",
        ),
        (
            r#"{"name":"n","schema":"x","cycles":[],"targetMaxTypeShardSize":-5}"#,
            "scenario.json: targetMaxTypeShardSize: must not be negative",
        ),
        (
            r#"{"name":"n","schema":"x","cycles":[],"targetMaxTypeShardSize":1.5}"#,
            "scenario.json: targetMaxTypeShardSize: expected an integer, found number",
        ),
        (
            r#"{"name":"n","schema":"x","cycles":[],"typeResharding":"yes"}"#,
            "scenario.json: typeResharding: expected a boolean, found string",
        ),
        (
            r#"{"name":"n","schema":"x","cycles":[1]}"#,
            "scenario.json: cycles[0]: expected an object, found number",
        ),
        (
            r#"{"name":"n","schema":"x","cycles":[{"version":1},{}]}"#,
            "scenario.json: cycles[1]: version: missing required member",
        ),
        (
            r#"{"name":"n","schema":"x","cycles":[{"version":"1"}]}"#,
            "scenario.json: cycles[0]: version: expected an integer, found string",
        ),
        (
            r#"{"name":"n","schema":"x","cycles":[{"version":1.0}]}"#,
            "scenario.json: cycles[0]: version: expected an integer, found number",
        ),
        (
            r#"{"name":"n","schema":"x","cycles":[{"version":1,"schema":3}]}"#,
            "scenario.json: cycles[0]: schema: expected a string, found number",
        ),
        (
            r#"{"name":"n","schema":"x","cycles":[{"version":1,"recordsFile":[]}]}"#,
            "scenario.json: cycles[0]: recordsFile: expected a string, found array",
        ),
        (
            r#"{"name":"n","schema":"x","cycles":[{"version":1,"records":{}}]}"#,
            "scenario.json: cycles[0]: records: expected an array, found object",
        ),
        (
            r#"{"name":"n","schema":"x","cycles":[{"version":1,"records":[{"type":"A","data":1},{"data":1}]}]}"#,
            "scenario.json: cycles[0]: records[1]: type: missing required member",
        ),
        (
            r#"{"name":"n","schema":"x","cycles":[{"version":1,"records":[{"type":"A"}]}]}"#,
            "scenario.json: cycles[0]: records[0]: data: missing required member",
        ),
        (
            r#"{"name":"n","schema":"x","cycles":[{"version":1,"records":[{"type":7,"data":{}}]}]}"#,
            "scenario.json: cycles[0]: records[0]: type: expected a string, found number",
        ),
        (
            r#"{"name":"n","schema":"x","cycles":[{"version":1,"records":["A"]}]}"#,
            "scenario.json: cycles[0]: records[0]: expected an object, found string",
        ),
    ];
    for (text, message) in cases {
        assert_eq!(from_text(text).unwrap_err().to_string(), *message, "{text}");
    }
}

#[test]
fn schema_in_effect() {
    let s = from_text(
        r#"{"name":"n","schema":"A","cycles":[
            {"version":1},{"version":2,"schema":"B"},{"version":3},{"version":4,"schema":"C"},{"version":5}]}"#,
    )
    .unwrap();
    let at: Vec<&str> = (0..6).map(|i| s.schema_at(i)).collect();
    assert_eq!(at, ["A", "B", "B", "C", "C", "C"]);
    assert_eq!(s.schema_at(usize::MAX), "C");
    // A range may start at a change, but not span one.
    assert_eq!(s.first_schema_change_in(0, 5), Some(1));
    assert_eq!(s.first_schema_change_in(0, 1), None);
    assert_eq!(s.first_schema_change_in(1, 3), None);
    assert_eq!(s.first_schema_change_in(1, 4), Some(3));
    assert_eq!(s.first_schema_change_in(3, 5), None);
    assert_eq!(s.first_schema_change_in(2, 100), Some(3));
    assert_eq!(s.first_schema_change_in(4, 2), None);
    assert_eq!(s.first_schema_change_in(usize::MAX, usize::MAX), None);
}

#[test]
fn records_file_is_streamed_and_errors_name_the_line() {
    let dir = TempDir::new("records");
    let text = "{\"type\":\"A\",\"data\":{\"x\":1}}\n\n  \n{\"type\":\"B\",\"data\":[1,2]}\r\n{\"type\":\"C\",\"data\":null}\n{\"type\":\"D\",\"data\":\"not\n{\"type\":\"E\",\"data\":{}}";
    fs::write(dir.0.join("c.jsonl"), text).unwrap();
    fs::write(
        dir.0.join("scenario.json"),
        r#"{"name":"n","schema":"x","cycles":[{"version":1,"recordsFile":"c.jsonl"},{"version":2,"recordsFile":"gone.jsonl"}]}"#,
    )
    .unwrap();
    let s = Scenario::load(&dir.0.join("scenario.json")).unwrap();
    let file = dir.0.join("c.jsonl");
    assert_eq!(s.cycles[0].records_file(), Some(file.as_path()));
    let items: Vec<Result<Cow<'_, Record>, InputError>> = s.cycles[0].records().unwrap().collect();
    assert_eq!(items.len(), 5);
    assert_eq!(items[0].as_ref().unwrap().type_name, "A");
    assert_eq!(items[1].as_ref().unwrap().data.to_json(), "[1,2]");
    let prefix = file.display().to_string();
    assert_eq!(
        items[2].as_ref().unwrap_err().to_string(),
        format!("{prefix}: line 5: data: missing required member")
    );
    let e = items[3].as_ref().unwrap_err().to_string();
    assert!(e.starts_with(&format!("{prefix}: line 6: json: ")), "{e}");
    assert_eq!(items[4].as_ref().unwrap().type_name, "E");
    // A records file that is not there fails when its records are asked for.
    let e = s.cycles[1].records().err().unwrap().to_string();
    assert!(e.contains("gone.jsonl"), "{e}");
    // A scenario file that is not valid JSON, or not there.
    fs::write(dir.0.join("bad.json"), "{\"name\": ").unwrap();
    let e = Scenario::load(&dir.0.join("bad.json"))
        .unwrap_err()
        .to_string();
    assert!(
        e.starts_with(&format!("{}: json: ", dir.0.join("bad.json").display())),
        "{e}"
    );
    assert!(Scenario::load(&dir.0.join("absent.json")).is_err());
}

#[test]
fn float_and_double_values_follow_the_protocol() {
    let value = |text: &str| json::parse(text).unwrap();
    assert!(double_value(&value(r#""NaN""#)).unwrap().is_nan());
    assert_eq!(double_value(&value(r#""Infinity""#)), Some(f64::INFINITY));
    assert_eq!(
        double_value(&value(r#""-Infinity""#)),
        Some(f64::NEG_INFINITY)
    );
    assert_eq!(double_value(&value("1.5")), Some(1.5));
    assert_eq!(double_value(&value("7")), Some(7.0));
    assert_eq!(
        double_value(&value("9007199254740993")),
        Some(9_007_199_254_740_992.0)
    );
    assert!(double_value(&value("-0")).unwrap().is_sign_negative());
    assert_eq!(double_value(&value("1e999")), None);
    for refused in [
        r#""nan""#,
        r#""inf""#,
        r#""+Infinity""#,
        r#""1.5""#,
        "true",
        "null",
        "[]",
    ] {
        assert_eq!(
            double_value(&value(refused)).map(f64::to_bits),
            None,
            "{refused}"
        );
        assert_eq!(
            float_value(&value(refused)).map(f32::to_bits),
            None,
            "{refused}"
        );
    }
    assert!(float_value(&value(r#""NaN""#)).unwrap().is_nan());
    assert_eq!(
        float_value(&value(r#""-Infinity""#)),
        Some(f32::NEG_INFINITY)
    );
    assert_eq!(float_value(&value("3.4028235e+38")), Some(f32::MAX));
    assert_eq!(float_value(&value("1e-45")), Some(f32::from_bits(1)));
    assert_eq!(float_value(&value("1e39")), None);
    assert_eq!(float_value(&value("16777217")), Some(16_777_216.0));
    assert_eq!(
        float_value(&value("1.0000000596046447753906250001")),
        Some(1.000_000_1)
    );
}

/// Every hand-written scenario of the suite loads, and its records read.
#[test]
fn parity_scenarios_load() {
    let dir = manifest_dir().join("../../parity/scenarios");
    let mut names = Vec::new();
    for entry in fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let s = Scenario::load(&path).unwrap_or_else(|e| panic!("{e}"));
        assert!(!s.name.is_empty() && !s.schema.is_empty(), "{path:?}");
        assert!(!s.cycles.is_empty(), "{path:?}");
        let versions: Vec<i64> = s.cycles.iter().map(|c| c.version).collect();
        assert!(
            versions.windows(2).all(|w| w[0] < w[1]),
            "{path:?}: {versions:?}"
        );
        for cycle in &s.cycles {
            for record in records(cycle) {
                assert!(!record.type_name.is_empty(), "{path:?}");
                assert!(record.data.as_object().is_some() || record.data.as_array().is_some());
            }
        }
        names.push(s.name);
    }
    names.sort();
    assert_eq!(
        names,
        ["edge-dedup", "edge-empty-types", "edge-null-sentinels"]
    );
}

#[test]
fn null_sentinel_scenario_values() {
    let path = manifest_dir().join("../../parity/scenarios/edge-null-sentinels.json");
    let s = Scenario::load(&path).unwrap();
    assert_eq!(s.cycles.len(), 2);
    let first = records(&s.cycles[0]);
    let second = records(&s.cycles[1]);
    assert_eq!((first.len(), second.len()), (5, 4));
    let field = |r: &Record, name: &str| r.data.get(name).cloned();
    // The extremes of int and long.
    assert_eq!(
        field(&first[0], "i").and_then(|v| v.as_i64()),
        Some(i64::from(i32::MIN))
    );
    assert_eq!(
        field(&first[0], "l").and_then(|v| v.as_i64()),
        Some(i64::MIN)
    );
    assert_eq!(
        field(&first[1], "l").and_then(|v| v.as_i64()),
        Some(i64::MIN + 1)
    );
    assert_eq!(
        field(&first[2], "l").and_then(|v| v.as_i64()),
        Some(i64::MAX)
    );
    // Floats: the extremes round as the Go and Java drivers' parsers do.
    let f = field(&first[2], "f").unwrap();
    assert_eq!(float_value(&f), Some(f32::MAX));
    assert_eq!(
        double_value(&field(&first[2], "d").unwrap()),
        Some(f64::MAX)
    );
    assert_eq!(
        float_value(&field(&first[4], "f").unwrap()),
        Some(f32::from_bits(1))
    );
    assert_eq!(
        double_value(&field(&first[4], "d").unwrap()),
        Some(f64::from_bits(1))
    );
    let negative_zero = double_value(&field(&first[1], "d").unwrap()).unwrap();
    assert!(negative_zero == 0.0 && negative_zero.is_sign_negative());
    assert_eq!(
        double_value(&field(&second[3], "f").unwrap()),
        Some(f64::INFINITY)
    );
    assert_eq!(
        double_value(&field(&second[3], "d").unwrap()),
        Some(f64::NEG_INFINITY)
    );
    // Strings, including NUL and a non-BMP character, and absent members.
    assert_eq!(field(&first[1], "s"), Some(Value::String("\0".into())));
    assert_eq!(field(&first[4], "s"), Some(Value::String("😀".into())));
    assert_eq!(field(&first[3], "s"), None);
    assert_eq!(field(&second[0], "i"), None);
    assert_eq!(field(&first[0], "y"), Some(Value::String(String::new())));
}

/// A scenario written by the Go orchestrator: records in files, a model
/// change, NaN, and a `long` beyond 2^53.
#[test]
fn generated_scenario_loads() {
    let path = manifest_dir().join("tests/data/scenario.json");
    let s = Scenario::load(&path).unwrap();
    assert_eq!(s.name, "generated-primitives");
    assert!(
        s.num_shards.is_empty() && s.target_max_type_shard_size.is_none() && !s.type_resharding
    );
    assert_eq!(s.cycles.len(), 4);
    let versions: Vec<i64> = s.cycles.iter().map(|c| c.version).collect();
    assert_eq!(versions, [1, 2, 3, 4]);
    let counts: Vec<usize> = s.cycles.iter().map(|c| records(c).len()).collect();
    assert_eq!(counts, [12, 13, 14, 15]);
    for (i, cycle) in s.cycles.iter().enumerate() {
        let expected = path.with_file_name(format!("cycle-{}.jsonl", i + 1));
        assert_eq!(cycle.records_file(), Some(expected.as_path()));
        assert!(records(cycle).iter().all(|r| r.type_name == "Primitive"));
    }
    // The data model grows at cycle index 2.
    assert!(!s.schema.contains("bytes y"));
    assert_eq!(s.schema_at(0), s.schema);
    assert_eq!(s.schema_at(1), s.schema);
    assert!(s.schema_at(2).contains("bytes y"));
    assert_eq!(s.schema_at(3), s.schema_at(2));
    assert_eq!(s.cycles[2].schema.as_deref(), Some(s.schema_at(2)));
    assert_eq!(s.first_schema_change_in(0, 4), Some(2));
    assert_eq!(s.first_schema_change_in(0, 2), None);
    assert_eq!(s.first_schema_change_in(2, 4), None);

    // Spot values, in file order.
    let c1 = records(&s.cycles[0]);
    let long = c1[0].data.get("l").unwrap();
    assert_eq!(long.as_i64(), Some(i64::MAX));
    assert!(long.as_i64().unwrap() > 1 << 53, "beyond what an f64 holds");
    assert_eq!(c1[0].data.get("id").and_then(Value::as_i64), Some(7));
    // Go writes a double as its shortest text, with an exponent sign.
    assert_eq!(
        double_value(c1[0].data.get("d").unwrap()),
        Some(-1.712_606_483_593_744_2e6)
    );
    assert_eq!(float_value(c1[0].data.get("f").unwrap()), Some(-1070.7639));
    // A float given as "NaN", next to a negative zero.
    let nan = &c1[8].data;
    assert_eq!(nan.get("d"), Some(&Value::String("NaN".into())));
    assert!(double_value(nan.get("d").unwrap()).unwrap().is_nan());
    assert!(
        float_value(nan.get("f").unwrap())
            .unwrap()
            .is_sign_negative()
    );
    assert_eq!(nan.get("i").and_then(Value::as_i64), Some(-2_147_483_647));
    // Cycle 3 has the new field and the smallest float.
    let c3 = records(&s.cycles[2]);
    assert_eq!(c3[1].data.get("l").and_then(Value::as_i64), Some(i64::MAX));
    assert_eq!(c3[1].data.get("y").and_then(Value::as_str), Some("ff"));
    assert_eq!(
        float_value(c3[1].data.get("f").unwrap()),
        Some(f32::from_bits(1))
    );
    assert_eq!(
        double_value(c3[1].data.get("d").unwrap()),
        Some(279_312.668_339_814_23)
    );
    let c4 = records(&s.cycles[3]);
    let sentinel = &c4[5].data;
    assert_eq!(
        sentinel.get("l").and_then(Value::as_i64),
        Some(i64::MIN + 1)
    );
    assert_eq!(sentinel.get("s").and_then(Value::as_str), Some("\0"));
    assert!(float_value(sentinel.get("f").unwrap()).unwrap().is_nan());
    // Whole-file totals the generator promises: both non-finite kinds.
    let all: String = s
        .cycles
        .iter()
        .flat_map(records)
        .map(|r| r.data.to_json())
        .collect();
    assert!(
        all.contains(r#""NaN""#) && all.contains(r#""Infinity""#) && all.contains(r#""-Infinity""#)
    );
    assert!(matches!(
        c1[0].data.get("l").and_then(Value::as_number),
        Some(Number::Int(v)) if *v == i64::MAX
    ));
}
