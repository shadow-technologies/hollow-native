// SPDX-License-Identifier: Apache-2.0

//! `produce --incremental true`: the cycles of a scenario through the
//! incremental producer, as `parity/README.md` defines it and the Java
//! (`Incremental.java`) and Go (`produceIncremental`) drivers implement it.
//! Each cycle deletes by primary key every top-level record of the
//! previous cycle that is gone, and adds or modifies every record that is
//! new or changed: two records are the same when their JSON is equal
//! ignoring key order and null members, and where several records share a
//! key the last one wins.

use std::collections::HashMap;
use std::error::Error;
use std::path::Path;

use hollow_native::consumer::FilesystemRetriever;
use hollow_native::producer::ProducerBuilder;
use hollow_native::read::KeyValue;
use hollow_native::schema::{FieldType, Schema};
use hollow_native::write;

use crate::ingest::{Ingest, IngestError, Scratch, unhex};
use crate::json::{Value, write_quoted};
use crate::produce::register;
use crate::scenario::{Cycle, Record, Scenario, double_value, float_value};

pub(crate) fn run(
    builder: ProducerBuilder,
    scenario: &Scenario,
    schemas: &[Schema],
    out: &Path,
    restore: Option<i64>,
    from: usize,
    to: usize,
) -> Result<(), Box<dyn Error>> {
    let mut producer = builder.build_incremental()?;
    register(producer.write_state(), scenario, schemas)?;
    producer.initialize_data_model(schemas)?;
    if let Some(version) = restore {
        producer
            .restore(version, &FilesystemRetriever::new(out))
            .map_err(|e| format!("restore {version}: {}", crate::chain(&e)))?;
    }
    let ingest = Ingest::new(producer.write_state(), schemas)?;
    let by_name: HashMap<&str, &Schema> = schemas.iter().map(|s| (s.name(), s)).collect();
    let mut previous: Vec<Record> = match from {
        0 => Vec::new(),
        _ => records(&scenario.cycles[from - 1])?,
    };
    for cycle in &scenario.cycles[from..to] {
        let current = records(cycle)?;
        let before = Keyed::index(&by_name, &previous)?;
        let after = Keyed::index(&by_name, &current)?;
        producer
            .run_cycle(|c| {
                let changes = c.changes();
                for key in &before.order {
                    if after.by_key.contains_key(key) {
                        continue;
                    }
                    let was = &before.by_key[key];
                    let schema = by_name[was.record.type_name.as_str()];
                    let mut bytes = Vec::new();
                    let values = key_values(schema, &was.record.data, &mut bytes)?;
                    changes
                        .delete_key(&was.record.type_name, &values[..])
                        .map_err(|e| {
                            format!("delete {}: {}", was.record.type_name, crate::chain(&e))
                        })?;
                }
                let mut scratch = Scratch::default();
                for key in &after.order {
                    let now = &after.by_key[key];
                    if before
                        .by_key
                        .get(key)
                        .is_some_and(|was| was.canonical == now.canonical)
                    {
                        continue;
                    }
                    let mut failed = None;
                    let added = changes.add_or_modify_with(|w| {
                        ingest
                            .add_record(w, &mut scratch, &now.record.type_name, &now.record.data)
                            .map_err(|err| match err {
                                IngestError::Write(err) => err,
                                err => {
                                    failed = Some(err.to_string());
                                    write::Error::KeyMismatch {
                                        type_name: now.record.type_name.clone(),
                                        reason: "the record does not fit its type".to_owned(),
                                    }
                                }
                            })
                    });
                    if let Some(why) = failed {
                        return Err(format!("add {}: {why}", now.record.type_name));
                    }
                    added.map_err(|e| {
                        format!("add {}: {}", now.record.type_name, crate::chain(&e))
                    })?;
                }
                Ok(())
            })
            .map_err(|e| format!("cycle {}: {}", cycle.version, crate::chain(&e)))?;
        previous = current;
    }
    Ok(())
}

/// A top-level record with its key and canonical JSON.
struct KeyedRecord<'a> {
    record: &'a Record,
    canonical: String,
}

/// A cycle's top-level records by type and primary key, in the order their
/// keys first appear; a later record with the same key replaces an earlier
/// one.
struct Keyed<'a> {
    order: Vec<String>,
    by_key: HashMap<String, KeyedRecord<'a>>,
}

impl<'a> Keyed<'a> {
    fn index(schemas: &HashMap<&str, &Schema>, records: &'a [Record]) -> Result<Keyed<'a>, String> {
        let mut keyed = Keyed {
            order: Vec::new(),
            by_key: HashMap::new(),
        };
        for record in records {
            let object = match schemas.get(record.type_name.as_str()) {
                Some(Schema::Object(o)) if o.primary_key().is_some_and(|k| !k.is_empty()) => o,
                _ => {
                    return Err(format!(
                        "incremental produce needs a primary key on top-level type {}",
                        record.type_name
                    ));
                }
            };
            let mut key = record.type_name.clone();
            key.push('|');
            for path in object.primary_key().unwrap_or_default() {
                let scalar = object
                    .fields()
                    .iter()
                    .find(|f| f.name() == path)
                    .is_some_and(|f| f.field_type().referenced_type().is_none());
                if !scalar {
                    return Err(format!(
                        "incremental produce needs top-level scalar primary key fields; {} has {path}",
                        record.type_name
                    ));
                }
                match record.data.get(path) {
                    Some(v) if !v.is_null() => canonical(v, &mut key),
                    _ => key.push_str("null"),
                }
                key.push(',');
            }
            let mut text = String::new();
            canonical(&record.data, &mut text);
            if !keyed.by_key.contains_key(&key) {
                keyed.order.push(key.clone());
            }
            keyed.by_key.insert(
                key,
                KeyedRecord {
                    record,
                    canonical: text,
                },
            );
        }
        Ok(keyed)
    }
}

/// Writes a JSON value with object keys sorted and null members dropped,
/// recursively: equal values write equal text.
fn canonical(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => n.write(out),
        Value::String(s) => write_quoted(out, s),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical(item, out);
            }
            out.push(']');
        }
        Value::Object(object) => {
            let mut members: Vec<(&str, &Value)> =
                object.iter().filter(|(_, v)| !v.is_null()).collect();
            members.sort_by(|a, b| a.0.cmp(b.0));
            out.push('{');
            for (i, (k, v)) in members.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_quoted(out, k);
                out.push(':');
                canonical(v, out);
            }
            out.push('}');
        }
    }
}

/// The primary key of a top-level record as values of its key fields'
/// types; `bytes` holds the decoded `bytes` fields the values borrow.
fn key_values<'v>(
    schema: &Schema,
    data: &'v Value,
    bytes: &'v mut Vec<u8>,
) -> Result<Vec<KeyValue<'v>>, String> {
    let Schema::Object(object) = schema else {
        return Err(format!("{} is not an object type", schema.name()));
    };
    let key = object.primary_key().unwrap_or_default();
    let mut spans = Vec::new();
    for path in key {
        if let (Some(FieldType::Bytes), Some(Value::String(hex))) = (
            object
                .fields()
                .iter()
                .find(|f| f.name() == path)
                .map(|f| f.field_type()),
            data.get(path),
        ) {
            let start = bytes.len();
            unhex(hex, bytes).ok_or_else(|| format!("{}.{path}: not hex", schema.name()))?;
            spans.push((start, bytes.len()));
        }
    }
    let bytes: &'v [u8] = bytes;
    let mut spans = spans.into_iter();
    let mut values = Vec::with_capacity(key.len());
    for path in key {
        let field = object
            .fields()
            .iter()
            .find(|f| f.name() == path)
            .ok_or_else(|| format!("{} has no field {path}", schema.name()))?;
        let value = match data.get(path) {
            None | Some(Value::Null) => KeyValue::Null,
            Some(v) => scalar(field.field_type(), v, &mut || {
                spans.next().map(|(a, b)| &bytes[a..b])
            })
            .ok_or_else(|| format!("{}.{path}: does not fit its type", schema.name()))?,
        };
        values.push(value);
    }
    Ok(values)
}

/// A scenario JSON value as a key value of a field type.
fn scalar<'v>(
    field_type: &FieldType,
    value: &'v Value,
    bytes: &mut dyn FnMut() -> Option<&'v [u8]>,
) -> Option<KeyValue<'v>> {
    Some(match field_type {
        FieldType::Int => KeyValue::Int(i32::try_from(value.as_i64()?).ok()?),
        FieldType::Long => KeyValue::Long(value.as_i64()?),
        FieldType::Float => KeyValue::Float(float_value(value)?),
        FieldType::Double => KeyValue::Double(double_value(value)?),
        FieldType::Boolean => KeyValue::Bool(value.as_bool()?),
        FieldType::String => KeyValue::String(value.as_str()?),
        FieldType::Bytes => KeyValue::Bytes(bytes()?),
        FieldType::Reference(_) => return None,
    })
}

/// The top-level records of a cycle.
fn records(cycle: &Cycle) -> Result<Vec<Record>, Box<dyn Error>> {
    let mut out = Vec::new();
    for record in cycle.records()? {
        out.push(record?.into_owned());
    }
    Ok(out)
}
