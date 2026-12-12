// SPDX-License-Identifier: Apache-2.0

//! Random data models and records, for round trips: every kind of type and
//! field, references and collections of the types before each type, hash
//! keys, and values from small domains so that records repeat.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::thread;

use super::super::{ObjectType, WriteState, Writer};
use crate::read::Ordinal;
use crate::schema::{self, Schema};
use crate::test_util::Rng;

#[derive(Clone, Copy, Debug)]
enum Scalar {
    Int,
    Long,
    Float,
    Double,
    Boolean,
    String,
    Bytes,
}

#[derive(Clone, Debug)]
enum Ty {
    /// Fields: a scalar, or a reference to an earlier type.
    Object(Vec<Result<Scalar, usize>>),
    List(usize),
    Set(usize),
    Map(usize, usize),
}

/// A value of a type of the model.
#[derive(Clone, Debug)]
pub(crate) enum Value {
    Null,
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Bool(bool),
    Str(String),
    Bytes(Vec<u8>),
    Object(Vec<Value>),
    Elements(Vec<Value>),
    Entries(Vec<(Value, Value)>),
}

/// A random data model: type `i` refers only to types before it.
pub(crate) struct Model {
    types: Vec<Ty>,
    pub(crate) schemas: Vec<Schema>,
}

const STRINGS: &[&str] = &[
    "",
    "a",
    "b",
    "Keanu Reeves",
    "日本語",
    "😀 emoji",
    "x\u{0}y",
];

impl Model {
    pub(crate) fn generate(rng: &mut Rng, n: usize) -> Model {
        let mut types = Vec::new();
        let mut text = String::new();
        for i in 0..n {
            let ty = if i == 0 || rng.below(2) == 0 {
                let fields = (0..1 + rng.index(5))
                    .map(|_| {
                        if i > 0 && rng.one_in(3) {
                            Err(rng.index(i))
                        } else {
                            Ok(*rng.pick(&[
                                Scalar::Int,
                                Scalar::Long,
                                Scalar::Float,
                                Scalar::Double,
                                Scalar::Boolean,
                                Scalar::String,
                                Scalar::Bytes,
                            ]))
                        }
                    })
                    .collect();
                Ty::Object(fields)
            } else {
                match rng.below(3) {
                    0 => Ty::List(rng.index(i)),
                    1 => Ty::Set(rng.index(i)),
                    _ => Ty::Map(rng.index(i), rng.index(i)),
                }
            };
            match &ty {
                Ty::Object(fields) => {
                    write!(text, "T{i} {{").unwrap();
                    for (j, f) in fields.iter().enumerate() {
                        let t = match f {
                            Ok(s) => format!("{s:?}").to_lowercase(),
                            Err(target) => format!("T{target}"),
                        };
                        write!(text, " {t} f{j};").unwrap();
                    }
                    text.push_str(" }\n");
                }
                Ty::List(e) => writeln!(text, "T{i} List<T{e}>;").unwrap(),
                Ty::Set(e) => {
                    writeln!(text, "T{i} Set<T{e}>{};", Self::hash_key(&types, *e, rng)).unwrap()
                }
                Ty::Map(k, v) => writeln!(
                    text,
                    "T{i} Map<T{k}, T{v}>{};",
                    Self::hash_key(&types, *k, rng)
                )
                .unwrap(),
            }
            types.push(ty);
        }
        let schemas = schema::parse_all(&text).unwrap();
        Model { types, schemas }
    }

    /// A hash key on a scalar field of an object element type, sometimes.
    fn hash_key(types: &[Ty], element: usize, rng: &mut Rng) -> String {
        if let Ty::Object(fields) = &types[element] {
            let scalars: Vec<usize> = (0..fields.len()).filter(|&j| fields[j].is_ok()).collect();
            if !scalars.is_empty() && rng.below(2) == 0 {
                return format!(" @HashKey(f{})", rng.pick(&scalars));
            }
        }
        String::new()
    }

    /// A write state with the model registered.
    pub(crate) fn state(&self) -> WriteState {
        let state = WriteState::new();
        for s in &self.schemas {
            state.add_type(s.clone()).unwrap();
        }
        state
    }

    fn value(&self, rng: &mut Rng, t: usize, depth: usize) -> Value {
        match &self.types[t] {
            Ty::Object(fields) => Value::Object(
                fields
                    .iter()
                    .map(|f| {
                        if rng.one_in(6) {
                            return Value::Null;
                        }
                        match f {
                            Err(target) if depth > 3 => {
                                let _ = target;
                                Value::Null
                            }
                            Err(target) => self.value(rng, *target, depth + 1),
                            Ok(Scalar::Int) => {
                                Value::Int(*rng.pick(&[0, 1, -1, 7, i32::MAX, i32::MIN + 1]))
                            }
                            Ok(Scalar::Long) => {
                                Value::Long(*rng.pick(&[0, 3, -3, i64::MAX, i64::MIN + 1, 1 << 40]))
                            }
                            Ok(Scalar::Float) => {
                                Value::Float(*rng.pick(&[0.0, -0.0, 1.5, f32::NAN, f32::INFINITY]))
                            }
                            Ok(Scalar::Double) => {
                                Value::Double(*rng.pick(&[0.0, -0.0, 2.5, f64::NAN, f64::MAX]))
                            }
                            Ok(Scalar::Boolean) => Value::Bool(rng.below(2) == 0),
                            Ok(Scalar::String) => Value::Str((*rng.pick(STRINGS)).to_owned()),
                            Ok(Scalar::Bytes) => {
                                Value::Bytes((0..rng.index(3)).map(|i| i as u8 * 100).collect())
                            }
                        }
                    })
                    .collect(),
            ),
            Ty::List(e) | Ty::Set(e) => {
                let n = if depth > 3 { 0 } else { rng.index(4) };
                Value::Elements((0..n).map(|_| self.value(rng, *e, depth + 1)).collect())
            }
            Ty::Map(k, v) => {
                let n = if depth > 3 { 0 } else { rng.index(4) };
                Value::Entries(
                    (0..n)
                        .map(|_| {
                            (
                                self.value(rng, *k, depth + 1),
                                self.value(rng, *v, depth + 1),
                            )
                        })
                        .collect(),
                )
            }
        }
    }

    /// `n` random top-level records, as (type, value).
    pub(crate) fn records(&self, rng: &mut Rng, n: usize) -> Vec<(usize, Value)> {
        (0..n)
            .map(|_| {
                let t = rng.index(self.types.len());
                (t, self.value(rng, t, 0))
            })
            .collect()
    }

    /// Adds `value` as a record of type `t`, depth first.
    pub(crate) fn add(
        &self,
        w: &mut Writer<'_>,
        handles: &Handles,
        t: usize,
        value: &Value,
    ) -> Ordinal {
        match (&self.types[t], value) {
            (Ty::Object(fields), Value::Object(values)) => {
                let ty = handles.objects[&t].clone();
                let mut rec = w.object(&ty);
                for (j, (f, v)) in fields.iter().zip(values).enumerate() {
                    match (f, v) {
                        (_, Value::Null) => {}
                        (Err(target), v) => {
                            let o = self.add(rec.writer(), handles, *target, v);
                            rec.set_ref(j, o);
                        }
                        (_, Value::Int(v)) => {
                            rec.set_int(j, *v);
                        }
                        (_, Value::Long(v)) => {
                            rec.set_long(j, *v);
                        }
                        (_, Value::Float(v)) => {
                            rec.set_float(j, *v);
                        }
                        (_, Value::Double(v)) => {
                            rec.set_double(j, *v);
                        }
                        (_, Value::Bool(v)) => {
                            rec.set_bool(j, *v);
                        }
                        (_, Value::Str(v)) => {
                            rec.set_str(j, v);
                        }
                        (_, Value::Bytes(v)) => {
                            rec.set_bytes(j, v);
                        }
                        _ => unreachable!(),
                    }
                }
                rec.add().unwrap()
            }
            (Ty::List(e), Value::Elements(values)) => {
                let os: Vec<Ordinal> = values.iter().map(|v| self.add(w, handles, *e, v)).collect();
                w.add_list(&handles.state.list_type(&format!("T{t}")).unwrap(), &os)
                    .unwrap()
            }
            (Ty::Set(e), Value::Elements(values)) => {
                let os: Vec<Ordinal> = values.iter().map(|v| self.add(w, handles, *e, v)).collect();
                w.add_set(&handles.state.set_type(&format!("T{t}")).unwrap(), &os)
                    .unwrap()
            }
            (Ty::Map(k, v), Value::Entries(entries)) => {
                let os: Vec<(Ordinal, Ordinal)> = entries
                    .iter()
                    .map(|(kv, vv)| (self.add(w, handles, *k, kv), self.add(w, handles, *v, vv)))
                    .collect();
                w.add_map(&handles.state.map_type(&format!("T{t}")).unwrap(), &os)
                    .unwrap()
            }
            _ => unreachable!(),
        }
    }

    /// Adds `records` from `threads` threads, each a contiguous share.
    pub(crate) fn add_all(&self, state: &WriteState, records: &[(usize, Value)], threads: usize) {
        let handles = Handles::new(self, state);
        let per = records.len().div_ceil(threads).max(1);
        thread::scope(|s| {
            for chunk in records.chunks(per) {
                let handles = &handles;
                s.spawn(move || {
                    let mut w = state.writer();
                    for (t, v) in chunk {
                        self.add(&mut w, handles, *t, v);
                    }
                });
            }
        });
    }

    /// Adds `n` random records from `threads` threads.
    pub(crate) fn populate(&self, state: &WriteState, rng: &mut Rng, n: usize, threads: usize) {
        let records = self.records(rng, n);
        self.add_all(state, &records, threads);
    }
}

/// The object type handles of a model in a state.
pub(crate) struct Handles<'s> {
    state: &'s WriteState,
    objects: BTreeMap<usize, ObjectType>,
}

impl<'s> Handles<'s> {
    fn new(model: &Model, state: &'s WriteState) -> Handles<'s> {
        let objects = (0..model.types.len())
            .filter(|&t| matches!(model.types[t], Ty::Object(_)))
            .map(|t| (t, state.object_type(&format!("T{t}")).unwrap()))
            .collect();
        Handles { state, objects }
    }
}

#[test]
fn random_models_round_trip_through_snapshots() {
    for seed in 0..24 {
        let mut rng = Rng::new(seed);
        let n = 3 + rng.index(10);
        let model = Model::generate(&mut rng, n);
        let mut state = model.state();
        if seed % 3 == 0 {
            state.set_target_max_type_shard_size(64 + rng.below(512));
        }
        if seed % 4 == 0 {
            state.set_type_resharding(true);
        }
        for c in 0..4 {
            let n = 50 + rng.index(200);
            let records = model.records(&mut rng, n);
            model.add_all(&state, &records, 1 + c % 3);
            // The expected data: the same records, added to a fresh state
            // from one thread.
            let mut fresh = model.state();
            model.add_all(&fresh, &records, 1);
            let want = super::logical(&super::snapshot(&mut fresh));
            let (read, _, _) = super::cycle(&mut state);
            assert_eq!(super::logical(&read), want, "seed {seed}, cycle {c}");
            for t in read.types() {
                assert!(t.shard_count().is_power_of_two());
            }
        }
    }
}
