// SPDX-License-Identifier: Apache-2.0

//! The changes of an incremental cycle, keyed by primary key.

use std::any::TypeId;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::flat::FlatRecord;
use super::hash_key;
use super::mapped::WritePlan;
use super::record::{self, Kind};
use super::types::TypeInfo;
use super::{Error, Ordinal, Writer};
use crate::encoding::varint::NULL;
use crate::model::HollowType;
use crate::read::{Key, KeyValue, narrow};
use crate::schema::Schema;
use crate::schema::path::PathError;

/// The number of keys a [`Mutations`] changes, by kind of change
/// ([`Mutations::counts`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct MutationCounts {
    /// Keys deleted.
    pub deleted: usize,
    /// Keys added or modified.
    pub added_or_modified: usize,
}

/// The changes an incremental cycle makes to the previous state, keyed by
/// type and primary key: the event map of Java's
/// `HollowProducer.Incremental`, applied by
/// [`WriteState::apply_mutations`](super::WriteState::apply_mutations).
///
/// Created empty by [`WriteState::mutations`](super::WriteState::mutations)
/// and filled from any number of threads (every method takes `&self`): an
/// [`IncrementalProducer`](crate::producer::IncrementalProducer) hands its
/// populate closure the mutations of its cycle. Each change names a record
/// of an object type with a primary key, by the values of its key fields; a
/// later change to a key replaces an earlier one, except
/// [`add_if_absent`](Mutations::add_if_absent), which never replaces a
/// change already made.
///
/// Records to add are encoded when given, with every record they refer to,
/// independently of the write state (Java's `FlatRecord`, an internal
/// carrier here): a mutation holds its own copy and the value can be
/// dropped at once.
///
/// ```no_run
/// use hollow_native::read::KeyValue;
/// use hollow_native::write::WriteState;
///
/// # fn f(mut state: WriteState) -> Result<(), hollow_native::write::Error> {
/// let movie = state.object_type("Movie")?;
/// let (id, title) = (movie.field_index("id").unwrap(), movie.field_index("title").unwrap());
/// let changes = state.mutations();
/// changes.add_or_modify_with(|w| w.object(&movie).set_long(id, 6).set_str(title, "Inception").add())?;
/// changes.delete_key("Movie", 7i64)?;
/// changes.delete_key("Movie", &[KeyValue::Long(8)][..])?;
/// state.apply_mutations(changes, None)?;
/// # Ok(()) }
/// ```
pub struct Mutations {
    inner: MutationsInner,
}

/// The state's types as they were when the mutations were created, the
/// per-type key encoders, and the changes in the order their keys were
/// first changed, under a lock.
struct MutationsInner {
    state_id: u64,
    types: HashMap<String, Arc<TypeInfo>>,
    /// The object mapper's plans the state had built, by Rust type: what
    /// the typed adds ([`Mutations::add_or_modify`] and its siblings) map
    /// values with.
    plans: Vec<(TypeId, Arc<WritePlan>)>,
    encoders: Mutex<HashMap<String, Arc<KeyEncoder>>>,
    changes: Mutex<Changes>,
}

/// What a change does to its key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ChangeKind {
    AddOrModify,
    AddIfAbsent,
    Delete,
}

/// The change of one key.
pub(super) struct Change {
    pub(super) type_name: String,
    /// The canonical key (see [`KeyEncoder`]).
    pub(super) key: Box<[u8]>,
    pub(super) kind: ChangeKind,
    /// The record to add; `None` for a deletion.
    pub(super) record: Option<FlatRecord>,
}

/// The changes, in the order their keys were first changed.
#[derive(Default)]
struct Changes {
    /// The position of each key's change, by type name, a zero byte and
    /// the canonical key.
    index: HashMap<Box<[u8]>, usize>,
    list: Vec<Change>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Mutations {
    /// Empty mutations of the state of id `state_id`, whose types are
    /// `types`.
    pub(super) fn new(
        state_id: u64,
        types: HashMap<String, Arc<TypeInfo>>,
        plans: Vec<(TypeId, Arc<WritePlan>)>,
    ) -> Mutations {
        Mutations {
            inner: MutationsInner {
                state_id,
                types,
                plans,
                encoders: Mutex::default(),
                changes: Mutex::default(),
            },
        }
    }

    /// The identity of the state the mutations change.
    pub(super) fn state_id(&self) -> u64 {
        self.inner.state_id
    }

    /// The changes, in the order their keys were first changed, and the key
    /// encoders by type.
    pub(super) fn into_changes(self) -> (Vec<Change>, HashMap<String, Arc<KeyEncoder>>) {
        let changes = self
            .inner
            .changes
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        let encoders = self
            .inner
            .encoders
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        (changes.list, encoders)
    }

    /// How many keys the mutations delete, and how many they add or modify.
    pub fn counts(&self) -> MutationCounts {
        let changes = lock(&self.inner.changes);
        let deleted = changes
            .list
            .iter()
            .filter(|c| c.kind == ChangeKind::Delete)
            .count();
        MutationCounts {
            deleted,
            added_or_modified: changes.list.len() - deleted,
        }
    }

    /// The key encoder of `type_name`.
    fn encoder(&self, type_name: &str) -> Result<Arc<KeyEncoder>, Error> {
        if let Some(enc) = lock(&self.inner.encoders).get(type_name) {
            return Ok(enc.clone());
        }
        let types = &self.inner.types;
        let enc = Arc::new(KeyEncoder::new(
            &|name: &str| types.get(name).map(|t| &t.schema),
            types.len(),
            type_name,
        )?);
        lock(&self.inner.encoders).insert(type_name.to_owned(), enc.clone());
        Ok(enc)
    }

    /// Records a change.
    fn put(&self, change: Change) {
        let mut id = change.type_name.as_bytes().to_vec();
        id.push(0);
        id.extend_from_slice(&change.key);
        let mut changes = lock(&self.inner.changes);
        if let Some(&i) = changes.index.get(&id[..]) {
            if change.kind != ChangeKind::AddIfAbsent {
                changes.list[i] = change;
            }
            return;
        }
        let i = changes.list.len();
        changes.index.insert(id.into_boxed_slice(), i);
        changes.list.push(change);
    }

    /// Builds a flat record with `build` and records it as a change of
    /// `kind` (a deletion keeps only its key).
    fn put_built(
        &self,
        kind: ChangeKind,
        build: impl FnOnce(&mut Writer<'_>) -> Result<Ordinal, Error>,
    ) -> Result<(), Error> {
        let mut writer = Writer::for_mutation(self.inner.state_id, &self.inner.plans);
        let top = build(&mut writer)?;
        let flat = writer.into_flat(top)?;
        let top_entry = &flat.entries()[flat.top()];
        let type_name = top_entry.info.name().to_owned();
        let enc = self.encoder(&type_name)?;
        if let Some(path) = enc.reference_path() {
            // The record's reference is a position in the flat record, the
            // previous state's an ordinal: the keys could never be
            // compared (Java throws "Cannot extract POJO primary key from a
            // REFERENCE mapped field type").
            return Err(Error::KeyMismatch {
                type_name,
                reason: format!(
                    "primary key path {} ends at a reference, which cannot key a record to \
                     add or delete: key the type by fields of the referenced type \
                     ({}.<field>), or delete by the referenced ordinal with delete_key",
                    path.name,
                    path.name.trim_end_matches('!')
                ),
            });
        }
        let mut key = Vec::new();
        if let Some(path) = enc.encode(&mut key, flat.top() as Ordinal, &|t, o| {
            flat.record_of(t, o)
        }) {
            return Err(Error::Value {
                type_name,
                field: enc.paths[path].name.clone(),
                reason: "a primary key field is null: the record could not be found by its key",
            });
        }
        self.put(Change {
            type_name,
            key: key.into_boxed_slice(),
            kind,
            record: (kind != ChangeKind::Delete).then_some(flat),
        });
        Ok(())
    }

    /// Adds `value`, or replaces the record of the previous state with the
    /// same primary key (and what only it referenced): Java's
    /// `addOrModify`. `T` maps to an object type with a primary key.
    ///
    /// # Errors
    ///
    /// [`Error::NoPrimaryKey`], the errors of [`Writer::add`] encoding the
    /// value, [`Error::Value`] for a record whose key field is null (it
    /// could not be found again), and [`Error::KeyMismatch`] for a primary
    /// key path that ends at a reference (a trailing `!`): a record cannot
    /// be keyed by one, as in Java; [`delete_key`](Mutations::delete_key)
    /// can. [`Error::UnknownType`] when `T` was not registered with the
    /// write state before these mutations were created ([`WriteState::register`](super::WriteState::register), or
    /// the producer's `initialize_data_model_for`): a mutation changes the
    /// previous state and cannot add a type to the data model.
    pub fn add_or_modify<T: HollowType>(&self, value: &T) -> Result<(), Error> {
        self.put_built(ChangeKind::AddOrModify, |w| w.add(value))
    }

    /// Adds `value` unless the previous state holds a record with the same
    /// primary key, or a change for that key was already made: Java's
    /// `addIfAbsent`.
    ///
    /// # Errors
    ///
    /// As [`add_or_modify`](Mutations::add_or_modify).
    pub fn add_if_absent<T: HollowType>(&self, value: &T) -> Result<(), Error> {
        self.put_built(ChangeKind::AddIfAbsent, |w| w.add(value))
    }

    /// Removes the record with `value`'s primary key, and what only it
    /// referenced: Java's `delete(Object)`. Deleting a key the previous state
    /// does not hold does nothing.
    ///
    /// # Errors
    ///
    /// As [`add_or_modify`](Mutations::add_or_modify).
    pub fn delete<T: HollowType>(&self, value: &T) -> Result<(), Error> {
        self.put_built(ChangeKind::Delete, |w| w.add(value))
    }

    /// Removes the record of `type_name` whose primary key fields equal
    /// `key`, in key order: Java's `delete(RecordPrimaryKey)`. Keys are any
    /// [`Key`], converted to the key fields' types as
    /// [`KeyValue`](crate::read::KeyValue) documents: `6i64`,
    /// `("The Matrix", 1999)`, or a slice of `KeyValue`s built at run time.
    ///
    /// A key path that ends at a reference takes the referenced record's
    /// ordinal in the previous state ([`KeyValue::Ref`], or an integer).
    ///
    /// # Errors
    ///
    /// [`Error::UnknownType`], [`Error::NoPrimaryKey`], and
    /// [`Error::KeyMismatch`] for a key that cannot match.
    pub fn delete_key<K: Key>(&self, type_name: &str, key: K) -> Result<(), Error> {
        let enc = self.encoder(type_name)?;
        let mut bytes = Vec::new();
        enc.encode_key(&mut bytes, &key)?;
        self.put(Change {
            type_name: type_name.to_owned(),
            key: bytes.into_boxed_slice(),
            kind: ChangeKind::Delete,
            record: None,
        });
        Ok(())
    }

    /// [`add_or_modify`](Mutations::add_or_modify) for a record built at run
    /// time: `build` adds the record and the records it refers to through
    /// the writer it is given (with the type handles of
    /// [`WriteState::object_type`](super::WriteState::object_type) and the
    /// like) and returns the ordinal [`RecordBuilder::add`](super::RecordBuilder::add)
    /// gave the record that is changed. The writer encodes into the
    /// mutation, not into the state; a record it added that the changed
    /// record does not reach, directly or through others, is left out.
    ///
    /// # Errors
    ///
    /// `build`'s error, and as [`add_or_modify`](Mutations::add_or_modify).
    pub fn add_or_modify_with<F>(&self, build: F) -> Result<(), Error>
    where
        F: FnOnce(&mut Writer<'_>) -> Result<Ordinal, Error>,
    {
        self.put_built(ChangeKind::AddOrModify, build)
    }

    /// [`add_if_absent`](Mutations::add_if_absent) for a record built at run
    /// time, as [`add_or_modify_with`](Mutations::add_or_modify_with).
    ///
    /// # Errors
    ///
    /// As [`add_or_modify_with`](Mutations::add_or_modify_with).
    pub fn add_if_absent_with<F>(&self, build: F) -> Result<(), Error>
    where
        F: FnOnce(&mut Writer<'_>) -> Result<Ordinal, Error>,
    {
        self.put_built(ChangeKind::AddIfAbsent, build)
    }

    /// The number of keys changed so far.
    pub fn len(&self) -> usize {
        lock(&self.inner.changes).list.len()
    }

    /// Whether no key was changed.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl fmt::Debug for Mutations {
    /// The number of keys deleted and added or modified, per type.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut per_type: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
        let changes = lock(&self.inner.changes);
        for c in &changes.list {
            let counts = per_type.entry(&c.type_name).or_default();
            if c.kind == ChangeKind::Delete {
                counts.0 += 1;
            } else {
                counts.1 += 1;
            }
        }
        let mut map = f.debug_map();
        for (name, (deleted, added)) in per_type {
            map.entry(
                &name,
                &format_args!("deleted={deleted} added_or_modified={added}"),
            );
        }
        map.finish()
    }
}

/// One field of a key path: the object type it is read from, the kinds of
/// that type's fields, and the field's position.
struct Step {
    type_name: String,
    kinds: Box<[Kind]>,
    field: usize,
}

/// A primary key field path, bound.
struct KeyPath {
    /// The path as the schema declares it.
    name: String,
    steps: Vec<Step>,
}

/// Encodes the primary key of an object type canonically, so that keys
/// compare as bytes: per key field path, the varint length and serialized
/// bytes of the field the path ends at, as a record stores it (an empty
/// value when the path crosses a null reference). Records of the state,
/// records of a mutation and keys given as values encode alike.
pub(super) struct KeyEncoder {
    type_name: String,
    paths: Vec<KeyPath>,
}

impl KeyEncoder {
    /// The encoder of `type_name`'s primary key, bound with the schemas
    /// `lookup` finds, by the rules of hash keys (a final reference expands
    /// into the referenced type's only field or single-field key).
    fn new<'s>(
        lookup: &impl Fn(&str) -> Option<&'s Schema>,
        type_count: usize,
        type_name: &str,
    ) -> Result<KeyEncoder, Error> {
        let schema = lookup(type_name).ok_or_else(|| Error::UnknownType {
            type_name: type_name.to_owned(),
        })?;
        let Schema::Object(object) = schema else {
            return Err(Error::WrongKind {
                type_name: type_name.to_owned(),
                expected: crate::schema::SchemaKind::Object,
                found: schema.kind(),
            });
        };
        let key = match object.primary_key() {
            Some(key) if !key.is_empty() => key,
            _ => {
                return Err(Error::NoPrimaryKey {
                    type_name: type_name.to_owned(),
                });
            }
        };
        let mut paths = Vec::with_capacity(key.len());
        for path in key {
            let steps =
                hash_key::resolve_key(lookup, type_count, type_name, path).map_err(|err| {
                    let reason = match err {
                        PathError::NotBindable(_) => {
                            format!("primary key {path} crosses a type that is not registered")
                        }
                        PathError::Invalid(why) => why,
                    };
                    Error::KeyMismatch {
                        type_name: type_name.to_owned(),
                        reason,
                    }
                })?;
            let steps = steps
                .into_iter()
                .map(|(name, field)| {
                    let kinds = match lookup(name) {
                        Some(Schema::Object(o)) => record::kinds(o),
                        _ => Box::default(),
                    };
                    Step {
                        type_name: name.to_owned(),
                        kinds,
                        field,
                    }
                })
                .collect();
            paths.push(KeyPath {
                name: path.clone(),
                steps,
            });
        }
        Ok(KeyEncoder {
            type_name: type_name.to_owned(),
            paths,
        })
    }

    /// The first key path that ends at a reference (a trailing `!`: a path
    /// that would end at one otherwise does not bind), if any.
    fn reference_path(&self) -> Option<&KeyPath> {
        self.paths.iter().find(|p| {
            p.steps
                .last()
                .is_some_and(|s| s.kinds.get(s.field) == Some(&Kind::Reference))
        })
    }

    /// Appends the key of the record `ordinal` of the encoder's type, whose
    /// records (and those its key paths reach) `record` finds by type and
    /// ordinal. Returns the first path that ends at a null value or crosses
    /// a null reference, if any; its key is encoded all the same.
    pub(super) fn encode<'r>(
        &self,
        out: &mut Vec<u8>,
        ordinal: Ordinal,
        record: &impl Fn(&str, Ordinal) -> Option<&'r [u8]>,
    ) -> Option<usize> {
        let mut null = None;
        for (i, path) in self.paths.iter().enumerate() {
            if !append_field(out, path, ordinal, record) && null.is_none() {
                null = Some(i);
            }
        }
        null
    }

    /// Appends the encoding of `key`, given as values.
    fn encode_key<K: Key + ?Sized>(&self, out: &mut Vec<u8>, key: &K) -> Result<(), Error> {
        let mismatch = |reason: String| Error::KeyMismatch {
            type_name: self.type_name.clone(),
            reason,
        };
        if key.field_count() != self.paths.len() {
            return Err(mismatch(format!(
                "the primary key has {} fields, {} values were given",
                self.paths.len(),
                key.field_count()
            )));
        }
        let mut field = Vec::new();
        for (i, path) in self.paths.iter().enumerate() {
            let Some(last) = path.steps.last() else {
                return Err(mismatch(format!("key path {} names no field", path.name)));
            };
            field.clear();
            encode_value(&mut field, last.kinds[last.field], key.field(i))
                .map_err(|why| mismatch(format!("{}: {why}", path.name)))?;
            record::push_var(out, field.len() as u64);
            out.extend_from_slice(&field);
        }
        Ok(())
    }
}

/// Follows a key path from the record `ordinal` and appends the length and
/// bytes of the field it ends at; returns `false` when the value is null or
/// the path crosses a null reference (or a record that is not there).
fn append_field<'r>(
    out: &mut Vec<u8>,
    path: &KeyPath,
    mut ordinal: Ordinal,
    record: &impl Fn(&str, Ordinal) -> Option<&'r [u8]>,
) -> bool {
    let last = path.steps.len().saturating_sub(1);
    for (i, step) in path.steps.iter().enumerate() {
        let Some(rec) = record(&step.type_name, ordinal) else {
            break;
        };
        let mut pos = 0;
        for &kind in &step.kinds[..step.field] {
            pos = record::skip_field(rec, pos, kind);
        }
        let kind = step.kinds[step.field];
        if i < last {
            if rec[pos] == NULL {
                break;
            }
            ordinal = record::read_var(rec, &mut pos) as Ordinal;
            continue;
        }
        let value = &rec[pos..record::skip_field(rec, pos, kind)];
        record::push_var(out, value.len() as u64);
        out.extend_from_slice(value);
        return !is_null(value, kind);
    }
    record::push_var(out, 0);
    false
}

/// Whether a serialized field is null.
fn is_null(value: &[u8], kind: Kind) -> bool {
    match kind {
        Kind::Float => value == record::NULL_FLOAT_BITS.to_be_bytes(),
        Kind::Double => value == record::NULL_DOUBLE_BITS.to_be_bytes(),
        _ => value == [NULL],
    }
}

/// Appends a key value as a field of kind `kind` is serialized, converting
/// it as [`KeyValue`] documents.
fn encode_value(out: &mut Vec<u8>, kind: Kind, value: KeyValue<'_>) -> Result<(), String> {
    match (kind, value) {
        (_, KeyValue::Null) => record::push_null(out, kind),
        (Kind::Int, KeyValue::Int(v)) => push_int(out, v),
        (Kind::Int, KeyValue::Long(v)) => {
            push_int(
                out,
                narrow(v).ok_or_else(|| format!("{v} is out of int's range"))?,
            );
        }
        (Kind::Long, KeyValue::Long(v)) => push_long(out, v),
        (Kind::Long, KeyValue::Int(v)) => push_long(out, i64::from(v)),
        (Kind::Float, KeyValue::Float(v)) => {
            out.extend_from_slice(&record::float_bits(v).to_be_bytes());
        }
        (Kind::Float, KeyValue::Double(v)) => {
            out.extend_from_slice(&record::float_bits(v as f32).to_be_bytes());
        }
        (Kind::Double, KeyValue::Double(v)) => {
            out.extend_from_slice(&record::double_bits(v).to_be_bytes());
        }
        (Kind::Double, KeyValue::Float(v)) => {
            out.extend_from_slice(&record::double_bits(f64::from(v)).to_be_bytes());
        }
        (Kind::Boolean, KeyValue::Bool(v)) => out.push(u8::from(v)),
        (Kind::String, KeyValue::String(v)) => {
            let mut units = Vec::with_capacity(v.len());
            record::push_string(&mut units, v);
            record::push_var(out, units.len() as u64);
            out.extend_from_slice(&units);
        }
        (Kind::Bytes, KeyValue::Bytes(v)) => {
            record::push_var(out, v.len() as u64);
            out.extend_from_slice(v);
        }
        (Kind::Reference, KeyValue::Ref(v)) => record::push_var(out, u64::from(v)),
        (Kind::Reference, KeyValue::Int(v)) => push_ref(out, i64::from(v))?,
        (Kind::Reference, KeyValue::Long(v)) => push_ref(out, v)?,
        (kind, value) => {
            return Err(format!("a {} field cannot match {value:?}", kind.name()));
        }
    }
    Ok(())
}

/// An `int` as a record stores it; `i32::MIN` is Hollow's null, as
/// [`RecordBuilder::set_int`](super::RecordBuilder::set_int) stores it.
fn push_int(out: &mut Vec<u8>, v: i32) {
    if v == i32::MIN {
        out.push(NULL);
    } else {
        record::push_var(out, u64::from(record::zigzag_encode_int(v)));
    }
}

/// A `long` as a record stores it; `i64::MIN` is Hollow's null.
fn push_long(out: &mut Vec<u8>, v: i64) {
    if v == i64::MIN {
        out.push(NULL);
    } else {
        record::push_var(out, record::zigzag_encode_long(v));
    }
}

/// A reference given as a number: -1 is null, as Java compares it.
fn push_ref(out: &mut Vec<u8>, v: i64) -> Result<(), String> {
    match v {
        -1 => out.push(NULL),
        0..=0x1fff_ffff => record::push_var(out, v as u64),
        _ => return Err(format!("{v} is not an ordinal")),
    }
    Ok(())
}
