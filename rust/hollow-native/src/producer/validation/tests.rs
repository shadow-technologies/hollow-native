// SPDX-License-Identifier: Apache-2.0

//! The shipped validators against Java's: `testdata/probe-script.txt` is a
//! list of scenarios, `testdata/ValidatorProbe.java.txt` runs them with
//! Java's validators, and `testdata/java-probe.golden` is its output
//! (recorded for Go's `producer/validation` tests, whose harness this
//! ports). Every line must match, except for two deliberate differences
//! (see [`allowed_difference`]). Set `VALIDATION_PROBE_OUT` to a file to
//! write the Rust output there.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use super::shipped::modifications;
use super::*;
use crate::blob::Blob;
use crate::producer::{InMemoryBlobStager, InMemoryPublisher, ProducedState, Producer};
use crate::read::ReadState as State;
use crate::read::ReadState;
use crate::schema::{self, Schema};
use crate::write::{WriteState, Writer};

/// Fails when told to: the second validator of every scenario.
#[derive(Default)]
struct Toggle(AtomicBool);

impl Validator for Toggle {
    fn name(&self) -> &str {
        "ToggleValidator"
    }

    fn validate(&self, _: &ProducedState<'_>) -> ValidationResult {
        if self.0.load(Ordering::Relaxed) {
            ValidationResult::builder("ToggleValidator").failed("forced failure")
        } else {
            ValidationResult::builder("ToggleValidator").passed()
        }
    }
}

/// Records the results of every validation.
#[derive(Default)]
struct Recorder(Mutex<Vec<ValidationResult>>);

impl Listener for Recorder {
    fn validation_completed(&self, status: &ValidationStatus, _: i64, _: std::time::Duration) {
        self.0
            .lock()
            .unwrap()
            .extend(status.results().iter().cloned());
    }
}

/// The modification validator over a string field read by name: what the
/// typed validator does through a model.
struct Modification {
    name: String,
    type_name: &'static str,
    field: &'static str,
    filter: fn(&str, &str) -> bool,
}

impl Validator for Modification {
    fn name(&self) -> &str {
        &self.name
    }

    fn validate(&self, produced: &ProducedState<'_>) -> ValidationResult {
        let read = |state: &State, o| -> String {
            state
                .object_type(self.type_name)
                .and_then(|t| t.read_str(o, t.field_index(self.field)?))
                .map(|s| s.to_string())
                .unwrap_or_default()
        };
        modifications(
            &self.name,
            self.type_name,
            produced,
            &mut |old, from, new, to| Ok((self.filter)(&read(old, from), &read(new, to))),
        )
    }
}

/// The data model of a kind.
fn model(kind: &str) -> &'static str {
    match kind {
        "ddd-null-ref" => {
            "RefKey @PrimaryKey(id) { Integer id; String name; }\nInteger { int value; }\nString { string value; }"
        }
        "nullpk-multi" => "NullableMultiKey @PrimaryKey(id, name) { int id; string name; }",
        "nullpk-nested" | "nullpk-nokey" | "percent-nokey" => {
            "NestedKey @PrimaryKey(nested.id) { NestedValue nested; }\nNestedValue { Integer id; }\nInteger { int value; }"
        }
        k if k.starts_with("ddd-null")
            || k.starts_with("nullpk")
            || k == "percent-null"
            || k == "modification-null" =>
        {
            "NullableKey @PrimaryKey(id) { int id; string name; }"
        }
        k if k.starts_with("ddd") || k.starts_with("min") => {
            "TypeWithPrimaryKey @PrimaryKey(id) { int id; string name; }"
        }
        k if k == "variance" || k.starts_with("percent") => {
            "VarianceRecord @PrimaryKey(id, name) { int id; string name; string desc; }"
        }
        _ => "TypeA @PrimaryKey(id, code) { int id; string code; string data; }",
    }
}

/// Whether the kind's data model is declared up front (the kinds with
/// nullable keys), rather than registered by the first add as an object
/// mapper does.
fn declared(kind: &str) -> bool {
    model(kind).contains("Nullable")
        || model(kind).contains("NestedKey")
        || model(kind).contains("RefKey")
}

/// Adds one record of the script: `id:name`, `id:name:desc`, `~` for a
/// null, or a nested id (`~` a null id, `-` a null nested record).
fn add(
    state: &WriteState,
    w: &mut Writer<'_>,
    schemas: &[Schema],
    parts: &[&str],
) -> Result<(), crate::write::Error> {
    let top = schemas[0].name();
    let int_ref = |w: &mut Writer<'_>, s: &str| -> Result<u32, crate::write::Error> {
        let t = state.object_type("Integer")?;
        w.object(&t).set_int(0, s.parse().unwrap_or(0)).add()
    };
    let t = state.object_type(top)?;
    match top {
        "NestedKey" => {
            let mut nested = None;
            if parts[0] != "-" {
                let nv = state.object_type("NestedValue")?;
                let id = if parts[0] == "~" {
                    None
                } else {
                    Some(int_ref(w, parts[0])?)
                };
                let mut r = w.object(&nv);
                if let Some(id) = id {
                    r.set_ref(0, id);
                }
                nested = Some(r.add()?);
            }
            let mut r = w.object(&t);
            if let Some(n) = nested {
                r.set_ref(0, n);
            }
            r.add()?;
        }
        "RefKey" => {
            let id = if parts[0] == "~" {
                None
            } else {
                Some(int_ref(w, parts[0])?)
            };
            let name = if parts[1] == "~" {
                None
            } else {
                let st = state.object_type("String")?;
                Some(w.object(&st).set_str(0, parts[1]).add()?)
            };
            let mut r = w.object(&t);
            if let Some(id) = id {
                r.set_ref(0, id);
            }
            if let Some(name) = name {
                r.set_ref(1, name);
            }
            r.add()?;
        }
        _ => {
            let mut r = w.object(&t);
            if parts[0] != "~" {
                r.set_int(0, parts[0].parse().unwrap_or(0));
            }
            for (i, p) in parts
                .iter()
                .enumerate()
                .skip(1)
                .take(t.schema().fields().len() - 1)
            {
                if *p != "~" {
                    r.set_str(i, p);
                }
            }
            r.add()?;
        }
    }
    Ok(())
}

fn run_script(script: &str) -> String {
    let mut out = String::new();
    let mut kind = String::new();
    let incremental = Arc::new(AtomicBool::new(true));
    let threshold: Arc<Mutex<Option<f32>>> = Arc::default();
    let minimum: Arc<Mutex<Option<i64>>> = Arc::default();
    let toggle = Arc::new(Toggle::default());
    let recorder = Arc::new(Recorder::default());
    let mut validator: Option<Arc<dyn Validator>> = None;
    let mut store = InMemoryPublisher::new();
    let mut producer: Option<Producer> = None;
    let new_producer =
        |kind: &str, validator: &Arc<dyn Validator>, store: &mut InMemoryPublisher| {
            *store = InMemoryPublisher::new();
            let next = AtomicI64::new(0);
            let mut p = Producer::builder(store.clone())
                .blob_stager(InMemoryBlobStager)
                .version_minter(move || next.fetch_add(1, Ordering::Relaxed) + 1)
                .listener(recorder.clone())
                .validator(validator.clone())
                .validator(toggle.clone())
                .build()
                .unwrap();
            if declared(kind) {
                p.initialize_data_model(&schema::parse_all(model(kind)).unwrap())
                    .unwrap();
            }
            p
        };
    for line in script.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        out.push_str(&format!("> {line}\n"));
        let f: Vec<&str> = line.split(' ').collect();
        match f[0] {
            "#" => {}
            "new" => {
                kind = f[1].to_owned();
                incremental.store(true, Ordering::Relaxed);
                toggle.0.store(false, Ordering::Relaxed);
                let inc = incremental.clone();
                let on = move || inc.load(Ordering::Relaxed);
                let v: Arc<dyn Validator> = match f[1] {
                    "ddd" => Arc::new(DuplicateDataDetectionValidator::new("TypeWithPrimaryKey")),
                    "ddd-inc" => Arc::new(
                        DuplicateDataDetectionValidator::new("TypeWithPrimaryKey").incremental(on),
                    ),
                    "ddd-name" => Arc::new(
                        DuplicateDataDetectionValidator::new("TypeWithPrimaryKey")
                            .field_paths(["name"]),
                    ),
                    "ddd-missing" => Arc::new(DuplicateDataDetectionValidator::new("Missing")),
                    "ddd-null" => Arc::new(
                        DuplicateDataDetectionValidator::new("NullableKey").incremental(on),
                    ),
                    "ddd-null-name" => Arc::new(
                        DuplicateDataDetectionValidator::new("NullableKey")
                            .field_paths(["name"])
                            .incremental(on),
                    ),
                    "ddd-null-ref" => {
                        Arc::new(DuplicateDataDetectionValidator::new("RefKey").incremental(on))
                    }
                    "variance" => {
                        *threshold.lock().unwrap() = f[2].parse().ok();
                        let t = threshold.clone();
                        Arc::new(
                            RecordCountVarianceValidator::dynamic("VarianceRecord", move || {
                                *t.lock().unwrap()
                            })
                            .unwrap(),
                        )
                    }
                    "min" => {
                        *minimum.lock().unwrap() = f[2].parse().ok();
                        let m = minimum.clone();
                        Arc::new(MinimumRecordCountValidator::dynamic(
                            "TypeWithPrimaryKey",
                            move || *m.lock().unwrap(),
                        ))
                    }
                    "min-missing" => Arc::new(MinimumRecordCountValidator::new("Missing", 0)),
                    "nullpk-single" => Arc::new(NullPrimaryKeyFieldValidator::new("NullableKey")),
                    "nullpk-multi" => {
                        Arc::new(NullPrimaryKeyFieldValidator::new("NullableMultiKey"))
                    }
                    "nullpk-nested" => Arc::new(NullPrimaryKeyFieldValidator::new("NestedKey")),
                    "nullpk-nokey" => Arc::new(NullPrimaryKeyFieldValidator::new("NestedValue")),
                    "nullpk-missing" => Arc::new(NullPrimaryKeyFieldValidator::new("Missing")),
                    k @ ("percent" | "percent-null" | "percent-nokey" | "percent-missing") => {
                        let value = |s: &str| -> Option<f32> {
                            if s == "-" { None } else { s.parse().ok() }
                        };
                        let mut t = PercentChangeThreshold::new();
                        let set =
                            |t: PercentChangeThreshold, v: Option<f32>, which: u8| match (v, which)
                            {
                                (None, _) => t,
                                (Some(v), 0) => t.removed(move || v),
                                (Some(v), 1) => t.added(move || v),
                                (Some(v), _) => t.updated(move || v),
                            };
                        let type_name = match k {
                            "percent" => {
                                t = set(t, value(f[2]), 0);
                                t = set(t, value(f[3]), 1);
                                t = set(t, value(f[4]), 2);
                                "VarianceRecord"
                            }
                            other => {
                                t = t.added(|| 0.5);
                                match other {
                                    "percent-null" => "NullableKey",
                                    "percent-nokey" => "NestedValue",
                                    _ => "Missing",
                                }
                            }
                        };
                        Arc::new(RecordCountPercentChangeValidator::new(type_name, t).unwrap())
                    }
                    "modification-null" => Arc::new(Modification {
                        name: "ObjectModificationValidator_NullableKey".into(),
                        type_name: "NullableKey",
                        field: "name",
                        filter: |_, _| true,
                    }),
                    "modification" => Arc::new(Modification {
                        name: "ObjectModificationValidator_TypeA".into(),
                        type_name: "TypeA",
                        field: "data",
                        filter: |old, new| old.len() <= new.len(),
                    }),
                    other => panic!("unknown kind {other}"),
                };
                producer = Some(new_producer(&kind, &v, &mut store));
                validator = Some(v);
            }
            "reuse" => {
                producer = Some(new_producer(&kind, validator.as_ref().unwrap(), &mut store));
            }
            "init" => {
                let p = producer.as_mut().unwrap();
                p.initialize_data_model(&schema::parse_all(model(&kind)).unwrap())
                    .unwrap();
            }
            "incremental" => incremental.store(f[1] == "on", Ordering::Relaxed),
            "other" => toggle.0.store(f[1] == "fail", Ordering::Relaxed),
            "threshold" => {
                if kind == "min" {
                    *minimum.lock().unwrap() = f[1].parse().ok();
                } else {
                    *threshold.lock().unwrap() = f[1].parse().ok();
                }
            }
            "restore" => {
                let version: i64 = f[1].parse().unwrap();
                let data = store.get(&Blob::Snapshot { version }).expect("snapshot");
                let state = ReadState::read_snapshot(&data[..]).unwrap();
                producer
                    .as_mut()
                    .unwrap()
                    .restore_from_state(version, &state)
                    .unwrap();
            }
            "range" | "nulls" | "cycle" => {
                let records: Vec<String> = match f[0] {
                    "range" => {
                        let (from, to): (i64, i64) = (f[1].parse().unwrap(), f[2].parse().unwrap());
                        (from..=to).map(|i| format!("{i}:r{i}:")).collect()
                    }
                    "nulls" => (0..f[1].parse::<usize>().unwrap())
                        .map(|i| format!("~:n{i}"))
                        .collect(),
                    _ => f[1..]
                        .iter()
                        .filter(|r| !r.is_empty())
                        .map(|r| (*r).to_owned())
                        .collect(),
                };
                recorder.0.lock().unwrap().clear();
                let p = producer.as_mut().unwrap();
                let schemas = schema::parse_all(model(&kind)).unwrap();
                if !records.is_empty() && !declared(&kind) {
                    // As the object mapper registers a type on its first add.
                    p.initialize_data_model(&schemas).unwrap();
                }
                let result = p.run_cycle(|c| {
                    let mut w = c.writer();
                    for r in &records {
                        let parts: Vec<&str> = r.split(':').collect();
                        add(c.state(), &mut w, &schemas, &parts)?;
                    }
                    Ok::<(), crate::write::Error>(())
                });
                match result {
                    Err(_) => out.push_str("failed\n"),
                    Ok(v) => out.push_str(&format!("ok {}\n", v.unwrap_or(i64::MIN))),
                }
                for r in recorder.0.lock().unwrap().iter() {
                    let details: Vec<String> = r
                        .details()
                        .iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect();
                    out.push_str(&format!(
                        "  {} {} | {} | {{{}}}\n",
                        r.outcome(),
                        r.name(),
                        r.message().filter(|m| !m.is_empty()).unwrap_or("null"),
                        details.join(", ")
                    ));
                }
            }
            other => panic!("unknown command {other}"),
        }
    }
    out
}

/// Two deliberate differences, as in Go's comparison:
///
/// - Java's duplicate scan can report a key twice with partial counts,
///   where Rust's index reports it once with its full count: the two agree
///   on the keys and the largest count of each.
/// - Where a Java validator fails by accident of the JVM (a
///   `NullPointerException` without a message, or reading ordinal -1
///   behind a null reference), Rust's errs with a message that says what is
///   wrong: the two agree on the result type, the name and the details.
fn allowed_difference(java: &str, ours: &str) -> bool {
    if java.starts_with("  ERROR ") && ours.starts_with("  ERROR ") {
        let (j, o): (Vec<&str>, Vec<&str>) =
            (java.split(" | ").collect(), ours.split(" | ").collect());
        return j.len() == 3
            && o.len() == 3
            && j[0] == o[0]
            && j[2] == o[2]
            && (j[1] == "null" || j[1].starts_with("Index -1 out of bounds"));
    }
    const PREFIX: &str = "Duplicate IDs are: ";
    let (Some(ji), Some(oi)) = (java.find(PREFIX), ours.find(PREFIX)) else {
        return false;
    };
    if java[..ji] != ours[..oi] {
        return false;
    }
    let keys = |s: &str| -> HashMap<String, u32> {
        let list = s.split(" ... (").next().unwrap_or("");
        let mut out = HashMap::new();
        for k in list.split("), ") {
            let (key, c) = k
                .trim_end_matches(')')
                .split_once(" (count=")
                .unwrap_or((k, "0"));
            let n: u32 = c.parse().unwrap_or(0);
            let e = out.entry(key.to_owned()).or_insert(0);
            *e = (*e).max(n);
        }
        out
    };
    keys(&java[ji + PREFIX.len()..]) == keys(&ours[oi + PREFIX.len()..])
}

#[test]
fn validators_match_java() {
    let script = include_str!("testdata/probe-script.txt");
    let golden = include_str!("testdata/java-probe.golden");
    let got = run_script(script);
    if let Some(path) = std::env::var_os("VALIDATION_PROBE_OUT") {
        std::fs::write(path, &got).unwrap();
    }
    let want: Vec<&str> = golden.trim_end().lines().collect();
    let lines: Vec<&str> = got.trim_end().lines().collect();
    let mut failures = Vec::new();
    for (n, (w, g)) in want.iter().zip(&lines).enumerate() {
        if w != g && !allowed_difference(w, g) {
            failures.push(format!("line {}:\n Java {w}\n Rust {g}", n + 1));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert_eq!(lines.len(), want.len(), "lines printed");
}

#[test]
fn results_print_as_javas() {
    let r = ValidationResult::builder("v")
        .detail("b", 2)
        .detail("a", JavaFloatForTest(1.5))
        .failed("bad");
    assert_eq!(
        r.to_string(),
        "ValidationResult[name=\"v\" result=FAILED message=\"bad\" details={a=1.5, b=2} throwable=null ]"
    );
    let status = ValidationStatus::new(vec![r, ValidationResult::builder("ok").passed()]);
    assert!(!status.passed());
    assert_eq!(status.to_string().lines().count(), 2);
}

struct JavaFloatForTest(f32);

impl std::fmt::Display for JavaFloatForTest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", super::javafmt::JavaFloat(self.0))
    }
}

#[test]
fn shipped_validators_are_send_and_sync() {
    fn check<T: Send + Sync>() {}
    check::<DuplicateDataDetectionValidator>();
    check::<NullPrimaryKeyFieldValidator>();
    check::<MinimumRecordCountValidator>();
    check::<RecordCountVarianceValidator>();
    check::<RecordCountPercentChangeValidator>();
    let _: Option<&WriteState> = None;
}

/// Java's `List.hashCode` of boxed key values, which orders the keys an
/// incremental duplicate check lists: values from Java's specification.
#[test]
fn java_list_hashes() {
    use super::shipped::java_list_hash;
    use crate::read::FieldValue;
    let one = |v: FieldValue<'_>| java_list_hash(&[Some(v)]);
    assert_eq!(one(FieldValue::Int(1)), 32);
    assert_eq!(one(FieldValue::Long(1 << 32)), 31 + 1);
    assert_eq!(one(FieldValue::Long(-1)), 31);
    assert_eq!(one(FieldValue::Bool(true)), 31 + 1231);
    assert_eq!(one(FieldValue::Float(1.0)), 31 + 1_065_353_216);
    assert_eq!(one(FieldValue::Double(1.0)), 31 + 1_072_693_248);
    let hello = crate::read::HollowStr::from_stored(b"hello");
    assert_eq!(one(FieldValue::String(hello)), 31 + 99_162_322);
    assert_eq!(
        java_list_hash(&[None, Some(FieldValue::Int(3))]),
        31 * 31 + 3
    );
}

/// The variance validator refuses a negative or missing allowance when it
/// is built, with Java's message; a negative one read later fails the
/// validation (see the probe's scenarios).
#[test]
fn a_variance_allowance_must_not_be_negative() {
    let err = RecordCountVarianceValidator::new("T", -1.0).unwrap_err();
    assert_eq!(
        err,
        "RecordCountVarianceValidator for type T: cannot have allowableVariancePercent be null or less than 0. Value provided: -1.0"
    );
    let err = RecordCountVarianceValidator::dynamic("T", || None).unwrap_err();
    assert!(err.ends_with("Value provided: null"), "{err}");
    RecordCountVarianceValidator::new("T", 0.0).unwrap();
    RecordCountVarianceValidator::new("T", f32::NAN).unwrap();
}
