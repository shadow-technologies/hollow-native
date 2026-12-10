// SPDX-License-Identifier: Apache-2.0

//! A producer for a data model known only at run time: the schemas come as
//! text, records as dynamically typed values (the parsed JSON records of
//! the parity driver's `produce` command), and every record is built with
//! the low-level writer, by field position, from positions resolved once.
//!
//! ```text
//! cargo run --example produce_dynamic -- OUT
//! ```

use std::collections::HashMap;
use std::error::Error;
use std::sync::atomic::{AtomicUsize, Ordering};

use hollow_native::consumer::FilesystemRetriever;
use hollow_native::producer::{FilesystemPublisher, Producer};
use hollow_native::read::Ordinal;
use hollow_native::schema::{self, FieldType, Schema};
use hollow_native::write::{self, ListType, MapType, ObjectType, SetType, WriteState, Writer};

/// A record as the input format gives it, typed by the schema it is added
/// as: what a JSON parser hands the driver.
#[derive(Clone, Debug)]
#[allow(
    dead_code,
    reason = "a parser of the input format builds every variant; this example builds a few"
)]
enum Value {
    Null,
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    Bytes(Vec<u8>),
    /// A list or set's elements.
    Array(Vec<Value>),
    /// A map's entries.
    Entries(Vec<(Value, Value)>),
    /// An object's fields by name.
    Object(Vec<(String, Value)>),
}

/// A type of the data model, resolved once: its write handle and, for an
/// object, each field's position and type, with the index of the type it
/// references. Adding a record then looks nothing up by type name.
enum Resolved {
    Object {
        ty: ObjectType,
        fields: HashMap<String, (usize, FieldType, Option<usize>)>,
    },
    List(ListType, usize),
    Set(SetType, usize),
    Map(MapType, usize, usize),
}

/// The resolved types, by index, and the index of each type name.
struct Plan {
    types: Vec<Resolved>,
    by_name: HashMap<String, usize>,
}

impl Plan {
    /// Resolves every registered type of `state`.
    fn new(state: &WriteState) -> Result<Plan, write::Error> {
        let schemas = state.schemas();
        let by_name: HashMap<String, usize> = schemas
            .iter()
            .enumerate()
            .map(|(i, s)| (s.name().to_owned(), i))
            .collect();
        let index = |name: &str| {
            by_name
                .get(name)
                .copied()
                .ok_or_else(|| write::Error::UnknownType {
                    type_name: name.to_owned(),
                })
        };
        let mut types = Vec::with_capacity(schemas.len());
        for s in &schemas {
            types.push(match s {
                Schema::Object(o) => {
                    let mut fields = HashMap::new();
                    for (position, field) in o.fields().iter().enumerate() {
                        let target = match field.field_type().referenced_type() {
                            Some(name) => Some(index(name)?),
                            None => None,
                        };
                        fields.insert(
                            field.name().to_owned(),
                            (position, field.field_type().clone(), target),
                        );
                    }
                    Resolved::Object {
                        ty: state.object_type(o.name())?,
                        fields,
                    }
                }
                Schema::List(l) => {
                    Resolved::List(state.list_type(l.name())?, index(l.element_type())?)
                }
                Schema::Set(st) => {
                    Resolved::Set(state.set_type(st.name())?, index(st.element_type())?)
                }
                Schema::Map(m) => Resolved::Map(
                    state.map_type(m.name())?,
                    index(m.key_type())?,
                    index(m.value_type())?,
                ),
            });
        }
        Ok(Plan { types, by_name })
    }

    /// Adds `value` as a record of the type at `index`, after the records it
    /// references, and returns its ordinal.
    fn add(
        &self,
        writer: &mut Writer<'_>,
        index: usize,
        value: &Value,
    ) -> Result<Ordinal, Box<dyn Error>> {
        match (&self.types[index], value) {
            (Resolved::Object { ty, fields }, Value::Object(members)) => {
                // References first: their ordinals go into the record.
                let mut references = Vec::new();
                for (name, member) in members {
                    let &(position, _, target) = fields.get(name).ok_or("unknown field")?;
                    if let (Some(target), false) = (target, matches!(member, Value::Null)) {
                        references.push((position, self.add(writer, target, member)?));
                    }
                }
                let mut record = writer.object(ty);
                for (name, member) in members {
                    let (position, field_type, _) = &fields[name];
                    match (field_type, member) {
                        (_, Value::Null) => record.set_null(*position),
                        (FieldType::Int, Value::Int(v)) => {
                            record.set_int(*position, i32::try_from(*v)?)
                        }
                        (FieldType::Long, Value::Int(v)) => record.set_long(*position, *v),
                        (FieldType::Float, Value::Float(v)) => {
                            record.set_float(*position, *v as f32)
                        }
                        (FieldType::Double, Value::Float(v)) => record.set_double(*position, *v),
                        (FieldType::Boolean, Value::Bool(v)) => record.set_bool(*position, *v),
                        (FieldType::String, Value::Str(v)) => record.set_str(*position, v),
                        (FieldType::Bytes, Value::Bytes(v)) => record.set_bytes(*position, v),
                        (FieldType::Reference(_), _) => &mut record,
                        _ => {
                            return Err(
                                format!("field {name}: value does not fit {field_type}").into()
                            );
                        }
                    };
                }
                for (position, ordinal) in references {
                    record.set_ref(position, ordinal);
                }
                Ok(record.add()?)
            }
            (Resolved::List(ty, element), Value::Array(elements)) => {
                let ordinals = self.add_all(writer, *element, elements)?;
                Ok(writer.add_list(ty, &ordinals)?)
            }
            (Resolved::Set(ty, element), Value::Array(elements)) => {
                let ordinals = self.add_all(writer, *element, elements)?;
                Ok(writer.add_set(ty, &ordinals)?)
            }
            (Resolved::Map(ty, key, value), Value::Entries(entries)) => {
                let mut ordinals = Vec::with_capacity(entries.len());
                for (k, v) in entries {
                    ordinals.push((self.add(writer, *key, k)?, self.add(writer, *value, v)?));
                }
                Ok(writer.add_map(ty, &ordinals)?)
            }
            _ => Err("a value does not fit its type".into()),
        }
    }

    fn add_all(
        &self,
        writer: &mut Writer<'_>,
        index: usize,
        values: &[Value],
    ) -> Result<Vec<Ordinal>, Box<dyn Error>> {
        values.iter().map(|v| self.add(writer, index, v)).collect()
    }
}

/// The movie model, as schema text: what a scenario's `schema` holds.
const SCHEMA: &str = "
    Movie @PrimaryKey(id) { long id; string title; int releaseYear; SetOfActor actors; }
    SetOfActor Set<Actor> @HashKey(actorId);
    Actor @PrimaryKey(actorId) { long actorId; string actorName; }
";

/// One cycle of a scenario: its version and its top-level records, as
/// `(type, record)`.
fn cycles() -> Vec<(i64, Vec<(String, Value)>)> {
    let actor = |id: i64, name: &str| {
        Value::Object(vec![
            ("actorId".into(), Value::Int(id)),
            ("actorName".into(), Value::Str(name.into())),
        ])
    };
    let movie = |id: i64, title: &str, year: i64, actors: Vec<Value>| {
        Value::Object(vec![
            ("id".into(), Value::Int(id)),
            ("title".into(), Value::Str(title.into())),
            ("releaseYear".into(), Value::Int(year)),
            ("actors".into(), Value::Array(actors)),
        ])
    };
    vec![
        (
            1,
            vec![(
                "Movie".into(),
                movie(1, "The Matrix", 1999, vec![actor(101, "Keanu Reeves")]),
            )],
        ),
        (
            2,
            vec![
                (
                    "Movie".into(),
                    movie(1, "The Matrix", 1999, vec![actor(101, "Keanu Reeves")]),
                ),
                (
                    "Movie".into(),
                    movie(2, "Beasts of No Nation", 2015, vec![]),
                ),
            ],
        ),
    ]
}

fn main() -> Result<(), Box<dyn Error>> {
    let out = std::env::args()
        .nth(1)
        .ok_or("usage: produce_dynamic OUT [RESTORE_VERSION]")?;
    let restore_version: Option<i64> = std::env::args().nth(2).map(|v| v.parse()).transpose()?;
    let cycles = cycles();

    // The scenario's versions, minted in order.
    let versions: Vec<i64> = cycles.iter().map(|(v, _)| *v).collect();
    let next = AtomicUsize::new(0);
    let mut producer = Producer::builder(FilesystemPublisher::new(&out))
        .version_minter(move || versions[next.fetch_add(1, Ordering::Relaxed)])
        .build()?;

    // `numShards` pins types before the data model is initialized.
    let schemas = schema::parse_all(SCHEMA)?;
    let pinned: HashMap<&str, u32> = HashMap::from([("Movie", 4)]);
    for s in &schemas {
        if let Some(&shards) = pinned.get(s.name()) {
            producer
                .write_state()
                .add_type_with_shards(s.clone(), shards)?;
        }
    }
    producer.initialize_data_model(&schemas)?;

    if let Some(version) = restore_version {
        producer.restore(version, &FilesystemRetriever::new(&out))?;
    }

    // Positions are resolved once, for every cycle.
    let plan = Plan::new(producer.write_state())?;
    for (_, records) in &cycles {
        let version = producer.run_cycle(|cycle| -> Result<(), Box<dyn Error + Send + Sync>> {
            let mut writer = cycle.writer();
            for (type_name, record) in records {
                let index = plan.by_name[type_name];
                plan.add(&mut writer, index, record)
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        })?;
        println!("published {version:?}");
    }
    Ok(())
}
