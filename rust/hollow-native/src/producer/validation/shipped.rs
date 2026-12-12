// SPDX-License-Identifier: Apache-2.0

//! The validators Java's producer ships.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::javafmt::{self, JavaFloat};
use super::{ValidationResult, ValidationResultBuilder, Validator};
use crate::consumer::Attach;
use crate::index::UniqueKeyIndex;
use crate::model::{HollowType, Model};
use crate::producer::{Listener, ProducedState, Producer, RestoreStatus, Status};
use crate::read::path::{KeyPath, PathRules, resolve};
use crate::read::{FieldValue, KeyValue, Ordinal, OrdinalSet, ReadState};
use crate::schema::{Schema, SchemaKind};

const PACKAGE: &str = "com.netflix.hollow.api.producer.validation.";
const DETAIL_TYPE_NAME: &str = "Typename";
const DETAIL_FIELD_PATHS: &str = "FieldPaths";
const DETAIL_SKIPPED: &str = "skipped";
/// The most duplicate keys a result lists.
const MAX_DUPLICATE_KEYS: usize = 10;
/// The most records with a null key a result lists.
const MAX_NULL_KEYS: usize = 100;
/// Hollow's limit on a type's records, which a minimum may not exceed.
const MAX_TYPE_RECORDS: i64 = 1 << 29;

/// The message of an index that cannot be built, as Java words the one
/// Java's index throws for a key path through a null reference.
fn index_error(err: &crate::index::Error) -> String {
    match err {
        crate::index::Error::NullKeyField {
            type_name,
            path,
            ordinal,
        } => format!(
            "Cannot hash null primary-key field \"{path}\" in type {type_name} at ordinal {ordinal}"
        ),
        err => err.to_string(),
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Java's name of a schema kind.
fn java_kind(kind: SchemaKind) -> &'static str {
    match kind {
        SchemaKind::Object => "OBJECT",
        SchemaKind::List => "LIST",
        SchemaKind::Set => "SET",
        SchemaKind::Map => "MAP",
    }
}

/// The populated ordinals of `type_name` in `state`; empty when it lacks
/// the type.
fn populated<'a>(state: &'a ReadState, type_name: &str) -> Option<&'a OrdinalSet> {
    state.type_state(type_name).map(|t| t.populated_ordinals())
}

fn count(set: Option<&OrdinalSet>) -> usize {
    set.map_or(0, OrdinalSet::len)
}

/// The ordinals of `a` not in `b`.
fn and_not(a: Option<&OrdinalSet>, b: Option<&OrdinalSet>) -> Vec<Ordinal> {
    a.into_iter()
        .flat_map(|a| a.iter())
        .filter(|&o| !b.is_some_and(|b| b.contains(o)))
        .collect()
}

/// The previous state's populated ordinals of `type_name`, when the state
/// continues a delta chain (Java's `getPreviousOrdinals`).
fn previous<'a>(produced: &ProducedState<'a>, type_name: &str) -> Option<&'a OrdinalSet> {
    produced.previous.and_then(|(_, s)| populated(s, type_name))
}

/// Reads the key of records of an object type: its field paths, bound to
/// a state.
struct KeyReader {
    paths: Vec<KeyPath>,
}

impl KeyReader {
    fn new(state: &ReadState, type_name: &str, fields: &[String]) -> Result<KeyReader, String> {
        let mut paths = Vec::with_capacity(fields.len());
        for path in fields {
            let segments = resolve(state.types(), type_name, path, PathRules::KEY)
                .map_err(|e| format!("primary key {type_name}.{path}: {}", e.reason()))?;
            paths.push(
                KeyPath::new(&segments)
                    .ok_or_else(|| format!("primary key {type_name}.{path} names no field"))?,
            );
        }
        Ok(KeyReader { paths })
    }

    /// The key of the record `ordinal`: `None` for a null value, a path
    /// that crosses a null reference, or NaN.
    fn key(&self, ordinal: Ordinal) -> Vec<Option<FieldValue<'_>>> {
        self.paths
            .iter()
            .map(|p| {
                let (rec, field) = p.reach(ordinal)?;
                match rec.read_value(field)? {
                    FieldValue::Float(v) if v.is_nan() => None,
                    FieldValue::Double(v) if v.is_nan() => None,
                    v => Some(v),
                }
            })
            .collect()
    }
}

/// A key's values with their types, as text that equal keys share.
fn key_string(key: &[Option<FieldValue<'_>>]) -> String {
    key.iter()
        .map(|v| match v {
            None => "null\0".to_owned(),
            Some(v) => format!("{v:?}\0"),
        })
        .collect()
}

/// An owned key value, which a [`KeyValue`] borrows.
enum Owned {
    Value(KeyValue<'static>),
    String(String),
    Bytes(Vec<u8>),
}

fn owned(key: &[Option<FieldValue<'_>>]) -> Vec<Owned> {
    key.iter()
        .map(|v| match v {
            None => Owned::Value(KeyValue::Null),
            Some(FieldValue::Int(v)) => Owned::Value(KeyValue::Int(*v)),
            Some(FieldValue::Long(v)) => Owned::Value(KeyValue::Long(*v)),
            Some(FieldValue::Bool(v)) => Owned::Value(KeyValue::Bool(*v)),
            Some(FieldValue::Float(v)) => Owned::Value(KeyValue::Float(*v)),
            Some(FieldValue::Double(v)) => Owned::Value(KeyValue::Double(*v)),
            Some(FieldValue::Ref(o)) => Owned::Value(KeyValue::Ref(*o)),
            Some(FieldValue::String(s)) => Owned::String(s.to_string()),
            Some(FieldValue::Bytes(b)) => Owned::Bytes(b.to_vec()),
        })
        .collect()
}

fn borrowed(values: &[Owned]) -> Vec<KeyValue<'_>> {
    values
        .iter()
        .map(|v| match v {
            Owned::Value(v) => *v,
            Owned::String(s) => KeyValue::String(s),
            Owned::Bytes(b) => KeyValue::Bytes(b),
        })
        .collect()
}

/// Looks `key` up in `index`: `Err` with the reason when it cannot be
/// looked up (Java throws).
fn find(index: &UniqueKeyIndex, key: &[Option<FieldValue<'_>>]) -> Result<Option<Ordinal>, String> {
    let values = owned(key);
    let values = borrowed(&values);
    index.check_key(&values[..]).map_err(|e| e.to_string())?;
    Ok(index.find(&values[..]))
}

/// What the duplicate detector did in the cycle that runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Action {
    #[default]
    None,
    BuiltBaseline,
    RanDelta,
}

/// The index an incremental duplicate detector keeps between cycles.
#[derive(Default)]
struct Lagged {
    /// An index of the type's keys over the last validated state.
    index: Option<Arc<UniqueKeyIndex>>,
    /// The state the cycle that runs validated, which the index follows
    /// when the cycle succeeds.
    pending: Option<ReadState>,
    action: Action,
}

/// Fails a cycle in which two or more records of a type share a primary key
/// (or the values of given field paths): Java's
/// `DuplicateDataDetectionValidator`, named
/// `com.netflix.hollow.api.producer.validation.DuplicateDataDetectionValidator_<type>`.
///
/// It reports at most ten duplicate keys, with their counts, in ordinal
/// order. By default it indexes the whole type every cycle; in
/// [incremental](DuplicateDataDetectionValidator::incremental) mode it
/// keeps an index between cycles (following them as a
/// [`Listener`]) and checks only the records a cycle adds.
pub struct DuplicateDataDetectionValidator {
    inner: DuplicateInner,
}

/// The type, the field paths, the incremental switch and index.
struct DuplicateInner {
    type_name: String,
    name: String,
    /// `None`: the schema's primary key.
    field_paths: Option<Vec<String>>,
    incremental: Option<Box<dyn Fn() -> bool + Send + Sync>>,
    lagged: Mutex<Lagged>,
}

impl DuplicateDataDetectionValidator {
    /// Checks `type_name` by the primary key its schema declares (Java's
    /// constructor with a type name).
    pub fn new(type_name: impl Into<String>) -> Self {
        let type_name = type_name.into();
        DuplicateDataDetectionValidator {
            inner: DuplicateInner {
                name: format!("{PACKAGE}DuplicateDataDetectionValidator_{type_name}"),
                type_name,
                field_paths: None,
                incremental: None,
                lagged: Mutex::default(),
            },
        }
    }

    /// Checks by `field_paths` instead of the primary key (Java's
    /// constructor with field paths).
    pub fn field_paths<I>(mut self, field_paths: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<String>,
    {
        self.inner.field_paths = Some(field_paths.into_iter().map(Into::into).collect());
        self
    }

    /// Keeps an index between cycles when `enabled` returns `true`
    /// (consulted at the start of every cycle), so that a cycle costs time
    /// in proportion to its changes rather than to the type (Go's
    /// `WithIncremental`).
    pub fn incremental(mut self, enabled: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        self.inner.incremental = Some(Box::new(enabled));
        self
    }

    /// Registers a validator for every type of the producer's data model
    /// that declares a primary key (Java's
    /// `addValidatorsForSchemaWithPrimaryKey`), and returns how many.
    pub fn add_for_primary_keys(producer: &mut Producer) -> usize {
        let keyed: Vec<String> = producer
            .write_state()
            .schemas()
            .into_iter()
            .filter(|s| matches!(s, Schema::Object(o) if o.primary_key().is_some_and(|k| !k.is_empty())))
            .map(|s| s.name().to_owned())
            .collect();
        for name in &keyed {
            producer.add_validator(DuplicateDataDetectionValidator::new(name.as_str()));
        }
        keyed.len()
    }

    fn full_scan(
        &self,
        state: &ReadState,
        fields: &[String],
        paths: &str,
        b: ValidationResultBuilder,
    ) -> ValidationResult {
        match UniqueKeyIndex::new(state, &self.inner.type_name, fields) {
            Ok(index) => self.check_duplicates(&index, paths, b),
            Err(err) => ValidationResult::builder(&*self.inner.name).error(index_error(&err)),
        }
    }

    fn check_duplicates(
        &self,
        index: &UniqueKeyIndex,
        paths: &str,
        b: ValidationResultBuilder,
    ) -> ValidationResult {
        let duplicates: Vec<_> = index.duplicate_keys().take(MAX_DUPLICATE_KEYS).collect();
        if duplicates.is_empty() {
            return b.passed();
        }
        let affected: usize = duplicates.iter().map(|d| d.count).sum();
        let keys: Vec<String> = duplicates
            .iter()
            .map(|d| format!("{} (count={})", javafmt::key(&d.key), d.count))
            .collect();
        let summary = format!(
            "{} distinct keys that each have duplicate records affecting {affected} records",
            duplicates.len()
        );
        b.failed(format!(
            "Duplicate keys found for type {}. Primarykey in schema is {paths}. Duplicate IDs are: {}",
            self.inner.type_name,
            format_keys(&keys, &summary)
        ))
    }

    /// The incremental check (Go's `validateDelta`): the keys the cycle
    /// added, duplicated among themselves or matching a record of the
    /// previous state that the new one still holds.
    fn delta(
        &self,
        lagged: &UniqueKeyIndex,
        produced: &ProducedState<'_>,
        fields: &[String],
        paths: &str,
        b: ValidationResultBuilder,
    ) -> ValidationResult {
        let name = &self.inner.type_name;
        let now = populated(produced.state, name);
        let added = and_not(now, previous(produced, name));
        if added.is_empty() {
            return b.passed();
        }
        let reader = match KeyReader::new(produced.state, name, fields) {
            Ok(reader) => reader,
            Err(err) => return ValidationResult::builder(&*self.inner.name).error(err),
        };
        let mut seen: HashMap<String, bool> = HashMap::new();
        let mut order = Vec::new();
        let mut duplicates = Vec::new();
        for &ordinal in &added {
            if duplicates.len() >= MAX_DUPLICATE_KEYS {
                break;
            }
            let key = reader.key(ordinal);
            let text = key_string(&key);
            match seen.get_mut(&text) {
                Some(reported) => {
                    if !*reported {
                        *reported = true;
                        duplicates.push((text, javafmt::key(&key)));
                    }
                }
                None => {
                    seen.insert(text.clone(), false);
                    order.push((text, key));
                }
            }
        }
        // Java walks its `HashMap` of the keys seen: in the order of their
        // buckets, then of insertion.
        java_hash_map_order(&mut order, |(_, key)| java_list_hash(key));
        for (text, key) in order {
            if duplicates.len() >= MAX_DUPLICATE_KEYS {
                break;
            }
            if seen[&text] {
                continue;
            }
            match find(lagged, &key) {
                Err(err) => {
                    return ValidationResult::builder(&*self.inner.name).error(format!(
                        "cannot look up the key {} of an added record in the previous state: {err}",
                        javafmt::key(&key)
                    ));
                }
                Ok(Some(matched)) if now.is_some_and(|n| n.contains(matched)) => {
                    duplicates.push((text, javafmt::key(&key)));
                }
                Ok(_) => {}
            }
        }
        if duplicates.is_empty() {
            return b.passed();
        }
        let keys: Vec<String> = duplicates.into_iter().map(|(_, k)| k).collect();
        let summary = format!("{} distinct duplicate keys detected", keys.len());
        b.failed(format!(
            "Duplicate keys found for type {name} (delta check - exact counts available on snapshot cycles). Primarykey in schema is {paths}. Duplicate keys: {}",
            format_keys(&keys, &summary)
        ))
    }
}

fn format_keys(keys: &[String], summary: &str) -> String {
    format!(
        "{} ... ({summary}; showing at most {MAX_DUPLICATE_KEYS} keys)",
        keys.join(", ")
    )
}

impl Validator for DuplicateDataDetectionValidator {
    fn name(&self) -> &str {
        &self.inner.name
    }

    fn validate(&self, produced: &ProducedState<'_>) -> super::ValidationResult {
        let inner = &self.inner;
        let type_name = &inner.type_name;
        let b = ValidationResult::builder(&*inner.name).detail(DETAIL_TYPE_NAME, type_name);
        let fields = match &inner.field_paths {
            Some(fields) => fields.clone(),
            None => match produced.state.type_state(type_name).map(|t| t.schema()) {
                None => {
                    return b.failed(format!(
                        "DuplicateDataDetectionValidator defined for data type {type_name} but schema not found.Please check that the HollowProducer is initialized with the data type's schema (see initializeDataModel)"
                    ));
                }
                Some(Schema::Object(o)) => match o.primary_key() {
                    Some(key) if !key.is_empty() => key.to_vec(),
                    _ => {
                        return b.failed(format!(
                            "DuplicateDataDetectionValidator defined but unable to find primary key for data type {type_name}. Please check schema definition."
                        ));
                    }
                },
                Some(_) => {
                    return b.failed(format!(
                        "DuplicateDataDetectionValidator is defined but schema type of {type_name} is not Object. This validation cannot be done."
                    ));
                }
            },
        };
        let paths = format!("[{}]", fields.join(", "));
        let b = b.detail(DETAIL_FIELD_PATHS, &paths);
        let mut lagged = lock(&inner.lagged);
        if !inner.incremental.as_ref().is_some_and(|on| on()) {
            *lagged = Lagged::default();
            return self.full_scan(produced.state, &fields, &paths, b);
        }
        let follows = lagged.index.as_ref().is_some_and(|index| {
            produced
                .previous
                .is_some_and(|(_, p)| p.randomized_tag() == index.state().randomized_tag())
        });
        if !follows {
            // A snapshot baseline: index the whole new state.
            *lagged = Lagged::default();
            return match UniqueKeyIndex::new(produced.state, type_name, &fields) {
                Ok(index) => {
                    let result = self.check_duplicates(&index, &paths, b);
                    lagged.index = Some(Arc::new(index));
                    lagged.action = Action::BuiltBaseline;
                    result
                }
                Err(err) => ValidationResult::builder(&*inner.name).error(index_error(&err)),
            };
        }
        lagged.action = Action::RanDelta;
        lagged.pending = Some(produced.state.clone());
        let index = lagged.index.clone();
        drop(lagged);
        match index {
            Some(index) => self.delta(&index, produced, &fields, &paths, b),
            None => b.passed(),
        }
    }

    /// Itself, in incremental mode, to keep its index in step with the
    /// announced state.
    fn listener(&self) -> Option<&dyn Listener> {
        self.inner
            .incremental
            .as_ref()
            .map(|_| self as &dyn Listener)
    }
}

/// Keeps the incremental index in step with the producer's state.
impl Listener for DuplicateDataDetectionValidator {
    fn restore_started(&self, _: i64) {
        *lock(&self.inner.lagged) = Lagged::default();
    }

    fn restore_completed(&self, _: &RestoreStatus<'_>) {}

    fn cycle_started(&self, _: i64) {
        let mut lagged = lock(&self.inner.lagged);
        lagged.action = Action::None;
        lagged.pending = None;
    }

    fn cycle_completed(&self, status: &Status<'_>, state: Option<&ProducedState<'_>>) {
        let mut lagged = lock(&self.inner.lagged);
        match (status.succeeded(), lagged.action) {
            (true, Action::RanDelta) => {
                let next = lagged.pending.take();
                let advanced = match (&lagged.index, next, state) {
                    (Some(index), Some(next), Some(state))
                        if state.state.randomized_tag() == next.randomized_tag() =>
                    {
                        index.updated(&next).ok().map(Arc::new)
                    }
                    _ => None,
                };
                // An index that cannot follow is dropped: the next cycle
                // rebuilds a baseline.
                lagged.index = advanced;
            }
            (false, Action::BuiltBaseline) => *lagged = Lagged::default(),
            _ => {}
        }
    }
}

impl fmt::Debug for DuplicateDataDetectionValidator {
    /// The type and the field paths.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DuplicateDataDetectionValidator")
            .field("type_name", &self.inner.type_name)
            .field("field_paths", &self.inner.field_paths)
            .field("incremental", &self.inner.incremental.is_some())
            .finish()
    }
}

/// Fails a cycle in which a record has a null primary key field, or a null
/// reference on the way to one, so that it cannot be found by its key:
/// Java's `NullPrimaryKeyFieldValidator`, named
/// `com.netflix.hollow.api.producer.validation.NullPrimaryKeyFieldValidator_<type>`.
/// It reports at most a hundred records.
#[derive(Debug)]
pub struct NullPrimaryKeyFieldValidator {
    type_name: String,
    name: String,
}

impl NullPrimaryKeyFieldValidator {
    /// Checks `type_name`, by the primary key its schema declares.
    pub fn new(type_name: impl Into<String>) -> Self {
        let type_name = type_name.into();
        NullPrimaryKeyFieldValidator {
            name: format!("{PACKAGE}NullPrimaryKeyFieldValidator_{type_name}"),
            type_name,
        }
    }
}

impl Validator for NullPrimaryKeyFieldValidator {
    fn name(&self) -> &str {
        &self.name
    }

    fn validate(&self, produced: &ProducedState<'_>) -> ValidationResult {
        let type_name = &self.type_name;
        let b = ValidationResult::builder(&*self.name).detail(DETAIL_TYPE_NAME, type_name);
        let Some(t) = produced.state.type_state(type_name) else {
            return b.failed(format!(
                "NullPrimaryKeyFieldValidator defined for data type {type_name} but schema not found. Please check that the HollowProducer is initialized with the data type's schema (see initializeDataModel)"
            ));
        };
        let Schema::Object(object) = t.schema() else {
            return b.failed(format!(
                "NullPrimaryKeyFieldValidator is defined but schema type of {type_name} is not Object. This validation cannot be done."
            ));
        };
        let key = match object.primary_key() {
            Some(key) if !key.is_empty() => key.to_vec(),
            _ => {
                return b.failed(format!(
                    "NullPrimaryKeyFieldValidator defined but unable to find primary key for data type {type_name}. Please check schema definition."
                ));
            }
        };
        let paths = format!("[{}]", key.join(", "));
        let b = b.detail(DETAIL_FIELD_PATHS, &paths);
        let reader = match KeyReader::new(produced.state, type_name, &key) {
            Ok(reader) => reader,
            Err(err) => return ValidationResult::builder(&*self.name).error(err),
        };
        let nulls: Vec<(Ordinal, String)> = t
            .populated_ordinals()
            .iter()
            .filter_map(|o| {
                let k = reader.key(o);
                k.iter().any(Option::is_none).then(|| (o, javafmt::key(&k)))
            })
            .collect();
        if nulls.is_empty() {
            return b.passed_with(format!(
                "{}no records with null primary key fields",
                self.name
            ));
        }
        b.failed(format!(
            "Null primary key fields found for type {type_name}. Primary Key in schema is {paths}. Null records: [{}]",
            null_keys(nulls)
        ))
    }
}

/// Sorts `entries`, in the order they were first put into a Java `HashMap`
/// (`new HashMap<>()`), into the order the map iterates them: by bucket of
/// the spread `hash`, then in insertion order. A bin of eight or more
/// entries in a table of 64 buckets or more is a tree in Java, iterated in
/// another order, which this does not reproduce (nor the resizes such a
/// bin causes below 64 buckets).
fn java_hash_map_order<T>(entries: &mut [T], hash: impl Fn(&T) -> i32) {
    let mut capacity: u64 = 16;
    while entries.len() as u64 > capacity * 3 / 4 {
        capacity *= 2;
    }
    entries.sort_by_cached_key(|e| {
        let h = hash(e) as u32;
        u64::from(h ^ (h >> 16)) & (capacity - 1)
    });
}

/// Java's `List.hashCode` of a key's values (`Arrays.asList` of Java's
/// boxed values). A `bytes` value is a `byte[]` there, whose hash is its
/// identity: it counts as 0 here.
pub(super) fn java_list_hash(key: &[Option<FieldValue<'_>>]) -> i32 {
    key.iter().fold(1i32, |h, v| {
        let e = match v {
            None | Some(FieldValue::Bytes(_)) => 0,
            Some(FieldValue::Int(v)) => *v,
            Some(FieldValue::Ref(o)) => *o as i32,
            Some(FieldValue::Long(v)) => (*v ^ (*v as u64 >> 32) as i64) as i32,
            Some(FieldValue::Bool(b)) => {
                if *b {
                    1231
                } else {
                    1237
                }
            }
            Some(FieldValue::Float(f)) => {
                if f.is_nan() {
                    0x7fc0_0000
                } else {
                    f.to_bits() as i32
                }
            }
            Some(FieldValue::Double(d)) => {
                let bits = if d.is_nan() {
                    0x7ff8_0000_0000_0000
                } else {
                    d.to_bits()
                };
                (bits ^ (bits >> 32)) as i32
            }
            Some(FieldValue::String(s)) => s
                .code_units()
                .fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(i32::from(c))),
        };
        h.wrapping_mul(31).wrapping_add(e)
    })
}

/// The records with a null key as Java lists them: in the iteration order
/// of a `HashMap` keyed by ordinal, at most [`MAX_NULL_KEYS`].
fn null_keys(mut nulls: Vec<(Ordinal, String)>) -> String {
    java_hash_map_order(&mut nulls, |&(o, _)| o as i32);
    let total = nulls.len();
    let shown: Vec<String> = nulls
        .iter()
        .take(MAX_NULL_KEYS)
        .map(|(o, k)| format!("(ordinal={o}, key={k})"))
        .collect();
    let mut s = shown.join(", ");
    if total > MAX_NULL_KEYS {
        s = format!("{s} ... (showing {MAX_NULL_KEYS} of {total} null keys)");
    }
    s
}

/// Fails a cycle in which a type has fewer records than a threshold: Java's
/// `MinimumRecordCountValidator`, named
/// `MinimumRecordCountValidator_<type>`.
pub struct MinimumRecordCountValidator {
    inner: ThresholdInner<i64>,
}

/// A type name, the validator's name and a threshold read at every
/// validation.
struct ThresholdInner<T> {
    type_name: String,
    name: String,
    threshold: Box<dyn Fn() -> Option<T> + Send + Sync>,
}

impl MinimumRecordCountValidator {
    /// Fails when `type_name` has fewer than `minimum` records.
    pub fn new(type_name: impl Into<String>, minimum: usize) -> Self {
        let minimum = i64::try_from(minimum).unwrap_or(i64::MAX);
        MinimumRecordCountValidator::dynamic(type_name, move || Some(minimum))
    }

    /// Reads the minimum from `minimum` at every validation (Go's
    /// `NewDynamicMinimumRecordCountValidator`, Java's `Supplier`
    /// constructor). `None`, a negative value or one above Hollow's 2^29
    /// records is an invalid threshold, reported as an
    /// [`Outcome::Error`](super::Outcome::Error) result as Java reports it.
    pub fn dynamic(
        type_name: impl Into<String>,
        minimum: impl Fn() -> Option<i64> + Send + Sync + 'static,
    ) -> Self {
        let type_name = type_name.into();
        MinimumRecordCountValidator {
            inner: ThresholdInner {
                name: format!("MinimumRecordCountValidator_{type_name}"),
                type_name,
                threshold: Box::new(minimum),
            },
        }
    }
}

impl Validator for MinimumRecordCountValidator {
    fn name(&self) -> &str {
        &self.inner.name
    }

    fn validate(&self, produced: &ProducedState<'_>) -> ValidationResult {
        let ThresholdInner {
            type_name, name, ..
        } = &self.inner;
        let b = ValidationResult::builder(name.as_str());
        let minimum = match (self.inner.threshold)() {
            Some(m) if (0..=MAX_TYPE_RECORDS).contains(&m) => m,
            other => {
                let value = other.map_or_else(|| "null".to_owned(), |m| m.to_string());
                return b.error(format!(
                    "Minimum record count validation for type {type_name} has failed due to invalid threshold: {value}"
                ));
            }
        };
        let b = b
            .detail(DETAIL_TYPE_NAME, type_name)
            .detail("AllowableMinRecordCount", minimum);
        let Some(records) = populated(produced.state, type_name) else {
            return ValidationResult::builder(name.as_str()).error(format!(
                "MinimumRecordCountValidator: type {type_name} not found in the state"
            ));
        };
        let records = records.len();
        let b = b.detail("RecordCount", records);
        if (records as i64) < minimum {
            return b.failed(format!(
                "Minimum record count validation for type {type_name} has failed since the record count {records} is less than the configured threshold of {minimum}"
            ));
        }
        b.passed_with(format!(
            "MinimumRecordCount type={type_name}, numRecords={records}, threshold={minimum}"
        ))
    }
}

impl fmt::Debug for MinimumRecordCountValidator {
    /// The type.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MinimumRecordCountValidator")
            .field("type_name", &self.inner.type_name)
            .finish_non_exhaustive()
    }
}

/// Fails a cycle in which a type's record count changed, either way, by
/// more than a percentage of the previous count: Java's
/// `RecordCountVarianceValidator`, named
/// `com.netflix.hollow.api.producer.validation.RecordCountVarianceValidator_<type>`.
/// It passes on the first cycle of a delta chain.
pub struct RecordCountVarianceValidator {
    inner: ThresholdInner<f32>,
}

impl RecordCountVarianceValidator {
    /// Fails when `type_name`'s count changes by more than
    /// `allowable_variance_percent` percent (`50.0` for half).
    ///
    /// # Errors
    ///
    /// For a negative percentage, as Java's constructor refuses it; the
    /// message is Java's.
    pub fn new(
        type_name: impl Into<String>,
        allowable_variance_percent: f32,
    ) -> Result<Self, String> {
        RecordCountVarianceValidator::dynamic(type_name, move || Some(allowable_variance_percent))
    }

    /// Reads the percentage from `allowable_variance_percent` at every
    /// validation; `None` fails the check, as Java's null threshold does,
    /// and so does a negative one (no count changes by less).
    ///
    /// # Errors
    ///
    /// When the percentage, read once now, is `None` or negative, as Java's
    /// constructor refuses it; the message is Java's.
    pub fn dynamic(
        type_name: impl Into<String>,
        allowable_variance_percent: impl Fn() -> Option<f32> + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let type_name = type_name.into();
        match allowable_variance_percent() {
            Some(p) if p >= 0.0 || p.is_nan() => {}
            p => {
                return Err(format!(
                    "RecordCountVarianceValidator for type {type_name}: cannot have allowableVariancePercent be null or less than 0. Value provided: {}",
                    p.map_or_else(|| "null".to_owned(), |p| JavaFloat(p).to_string())
                ));
            }
        }
        Ok(RecordCountVarianceValidator {
            inner: ThresholdInner {
                name: format!("{PACKAGE}RecordCountVarianceValidator_{type_name}"),
                type_name,
                threshold: Box::new(allowable_variance_percent),
            },
        })
    }
}

impl Validator for RecordCountVarianceValidator {
    fn name(&self) -> &str {
        &self.inner.name
    }

    fn validate(&self, produced: &ProducedState<'_>) -> ValidationResult {
        let ThresholdInner {
            type_name, name, ..
        } = &self.inner;
        let b = ValidationResult::builder(name.as_str());
        // A negative allowance read now fails below, as in Java: only the
        // constructor checks it.
        let Some(allowed) = (self.inner.threshold)() else {
            return b.failed(format!(
                "Record count validation for type {type_name} has failed because the variance threshold was null."
            ));
        };
        let latest = count(populated(produced.state, type_name));
        let prev = count(previous(produced, type_name));
        let b = b
            .detail("AllowableVariancePercent", JavaFloat(allowed))
            .detail(DETAIL_TYPE_NAME, type_name)
            .detail("LatestRecordCount", latest)
            .detail("PreviousRecordCount", prev);
        if prev == 0 {
            return b.detail(DETAIL_SKIPPED, true).passed_with(format!(
                "Previous record count is 0. Not running RecordCountVarianceValidator for type {type_name}. This scenario is not expected except when starting a new namespace."
            ));
        }
        let actual = 100.0f32 * (latest.abs_diff(prev) as f32) / prev as f32;
        let b = b.detail("ActualChangePercent", JavaFloat(actual));
        if java_float_compare(actual, allowed) == std::cmp::Ordering::Greater {
            return b.failed(format!(
                "Record count validation for type {type_name} has failed as actual change percent {} is greater than allowed change percent {}.",
                JavaFloat(actual),
                JavaFloat(allowed)
            ));
        }
        b.passed_with(format!(
            "{name} percentChange={}%, threshold={}%",
            javafmt::fixed(actual, 2),
            javafmt::fixed(allowed, 2)
        ))
    }
}

/// Java's `Float.compare`.
fn java_float_compare(a: f32, b: f32) -> std::cmp::Ordering {
    let bits = |f: f32| {
        if f.is_nan() {
            0x7fc0_0000
        } else {
            f.to_bits() as i32
        }
    };
    a.partial_cmp(&b)
        .filter(|o| o.is_ne())
        .unwrap_or_else(|| bits(a).cmp(&bits(b)))
}

impl fmt::Debug for RecordCountVarianceValidator {
    /// The type.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecordCountVarianceValidator")
            .field("type_name", &self.inner.type_name)
            .finish_non_exhaustive()
    }
}

/// The largest fractions of a type's previous record count a cycle may
/// remove, add and update, each exclusive, read at every validation (Java's
/// `RecordCountPercentChangeValidator.Threshold`): `0.01` is 1%. A
/// threshold not set is not checked.
#[derive(Default)]
#[must_use]
pub struct PercentChangeThreshold {
    removed: Option<Box<dyn Fn() -> f32 + Send + Sync>>,
    added: Option<Box<dyn Fn() -> f32 + Send + Sync>>,
    updated: Option<Box<dyn Fn() -> f32 + Send + Sync>>,
}

impl PercentChangeThreshold {
    /// No threshold.
    pub fn new() -> Self {
        PercentChangeThreshold::default()
    }

    /// The fraction of records a cycle may remove, between 0 and 1.
    pub fn removed(mut self, fraction: impl Fn() -> f32 + Send + Sync + 'static) -> Self {
        self.removed = Some(Box::new(fraction));
        self
    }

    /// The fraction of records a cycle may add, at least 0.
    pub fn added(mut self, fraction: impl Fn() -> f32 + Send + Sync + 'static) -> Self {
        self.added = Some(Box::new(fraction));
        self
    }

    /// The fraction of records a cycle may update (remove and add with the
    /// same primary key), between 0 and 1.
    pub fn updated(mut self, fraction: impl Fn() -> f32 + Send + Sync + 'static) -> Self {
        self.updated = Some(Box::new(fraction));
        self
    }
}

impl fmt::Debug for PercentChangeThreshold {
    /// Which thresholds are set, and their current values.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let value = |t: &Option<Box<dyn Fn() -> f32 + Send + Sync>>| t.as_ref().map(|t| t());
        f.debug_struct("PercentChangeThreshold")
            .field("removed", &value(&self.removed))
            .field("added", &value(&self.added))
            .field("updated", &value(&self.updated))
            .finish()
    }
}

/// Fails a cycle whose added, removed or updated records of a type make up
/// as large a fraction of the previous count as a threshold, or more:
/// Java's `RecordCountPercentChangeValidator`, named
/// `com.netflix.hollow.api.producer.validation.RecordCountPercentChangeValidator_<type>`.
/// A record is updated when the cycle removed one and added one with the
/// same primary key; it then counts as neither added nor removed. The type
/// must have a primary key. It passes when the previous cycle had no record
/// of the type.
#[derive(Debug)]
pub struct RecordCountPercentChangeValidator {
    type_name: String,
    name: String,
    threshold: PercentChangeThreshold,
}

impl RecordCountPercentChangeValidator {
    /// Checks `type_name` against `threshold`.
    ///
    /// # Errors
    ///
    /// When a threshold's current value is out of range, as Java's
    /// `Threshold` builder refuses it; the message is Java's.
    pub fn new(
        type_name: impl Into<String>,
        threshold: PercentChangeThreshold,
    ) -> Result<Self, String> {
        let check = |t: &Option<Box<dyn Fn() -> f32 + Send + Sync>>, what: &str, max: bool| match t
            .as_ref()
            .map(|t| t())
        {
            Some(v) if v < 0.0 || (max && v > 1.0) => Err(if max {
                format!(
                    "{what} percentage threshold must be between 0 and 1, value {} is invalid.",
                    JavaFloat(v)
                )
            } else {
                format!(
                    "{what} percentage threshold must be >= 0, value {} is invalid.",
                    JavaFloat(v)
                )
            }),
            _ => Ok(()),
        };
        check(&threshold.removed, "removed", true)?;
        check(&threshold.updated, "updated", true)?;
        check(&threshold.added, "added", false)?;
        let type_name = type_name.into();
        Ok(RecordCountPercentChangeValidator {
            name: format!("{PACKAGE}RecordCountPercentChangeValidator_{type_name}"),
            type_name,
            threshold,
        })
    }

    /// The records added, removed and updated (removed and added with the
    /// same key) since the previous state.
    fn changes(
        &self,
        produced: &ProducedState<'_>,
        key: &[String],
    ) -> Result<(usize, usize, usize), String> {
        let name = &self.type_name;
        let now = populated(produced.state, name);
        let before = previous(produced, name);
        let added = and_not(now, before);
        let removed = and_not(before, now);
        let (mut a, mut r, mut u) = (added.len(), removed.len(), 0);
        if added.is_empty() {
            return Ok((a, r, 0));
        }
        let Some((_, prior)) = produced.previous else {
            return Ok((a, r, 0));
        };
        // Java indexes the removed records alone. The index of the whole
        // previous state finds the same records, and checks keys as Java's
        // lookup does; when it finds a kept record of a duplicated key, the
        // removed records are searched for one with the key.
        let removed_set: HashSet<Ordinal> = removed.iter().copied().collect();
        let index = UniqueKeyIndex::new(prior, name, key).map_err(|e| index_error(&e))?;
        let reader = KeyReader::new(produced.state, name, key)?;
        let prior_reader = KeyReader::new(prior, name, key)?;
        let mut removed_keys: Option<HashMap<String, Ordinal>> = None;
        let mut matched = HashSet::new();
        for o in added {
            let k = reader.key(o);
            let found = find(&index, &k).map_err(|err| {
                format!(
                    "cannot match the key {} of an added record with the removed records: {err}",
                    javafmt::key(&k)
                )
            })?;
            let found = match found {
                Some(f) if removed_set.contains(&f) => Some(f),
                Some(_) => removed_keys
                    .get_or_insert_with(|| {
                        let mut keys = HashMap::new();
                        for &o in &removed {
                            keys.entry(key_string(&prior_reader.key(o))).or_insert(o);
                        }
                        keys
                    })
                    .get(&key_string(&k))
                    .copied(),
                None => None,
            };
            if let Some(f) = found {
                u += 1;
                a -= 1;
                if matched.insert(f) {
                    r -= 1;
                }
            }
        }
        Ok((a, r, u))
    }
}

impl Validator for RecordCountPercentChangeValidator {
    fn name(&self) -> &str {
        &self.name
    }

    fn validate(&self, produced: &ProducedState<'_>) -> ValidationResult {
        let name = &self.type_name;
        let thrown = |message: String| ValidationResult::builder(&*self.name).error(message);
        let Some(t) = produced.state.type_state(name) else {
            return thrown(format!(
                "type not loaded or does not exist in dataset; type={name}"
            ));
        };
        let Schema::Object(object) = t.schema() else {
            return thrown(format!(
                "Unsupported DataType={name} with SchemaType={} : Only supported type=OBJECT",
                java_kind(t.kind())
            ));
        };
        let key = match object.primary_key() {
            Some(key) if !key.is_empty() => key.to_vec(),
            _ => {
                return thrown(format!(
                    "Unsupported DataType={name} with SchemaType=OBJECT : PrimaryKey is missing"
                ));
            }
        };
        let prev = count(previous(produced, name));
        if prev == 0 {
            return ValidationResult::builder(&*self.name)
                .passed_with("Ignore the check if previous records are empty.");
        }
        let (added, removed, updated) = match self.changes(produced, &key) {
            Ok(changes) => changes,
            Err(err) => return thrown(err),
        };
        let fraction = |n: usize| n as f32 / prev as f32;
        let threshold =
            |t: &Option<Box<dyn Fn() -> f32 + Send + Sync>>| t.as_ref().map_or(-1.0, |t| t());
        let (added_t, removed_t, updated_t) = (
            threshold(&self.threshold.added),
            threshold(&self.threshold.removed),
            threshold(&self.threshold.updated),
        );
        let (added_p, removed_p, updated_p) =
            (fraction(added), fraction(removed), fraction(updated));
        let b = ValidationResult::builder(&*self.name)
            .detail("addedRecordNumber", added)
            .detail("removedRecordNumber", removed)
            .detail("updatedRecordNumber", updated)
            .detail("previousRecordNumber", prev)
            .detail("addedPercentageThreshold", JavaFloat(added_t))
            .detail("removedPercentageThreshold", JavaFloat(removed_t))
            .detail("updatedPercentageThreshold", JavaFloat(updated_t));
        let pct = |f: f32| javafmt::fixed(f * 100.0, 2);
        // Java's conditions, which differ for a NaN threshold: it neither
        // passes nor names the change it failed for.
        let under = |p: f32, t: f32| t < 0.0 || p < t;
        let over = |p: f32, t: f32| t >= 0.0 && p >= t;
        let mut details = Vec::new();
        for (what, p, t) in [
            ("added", added_p, added_t),
            ("removed", removed_p, removed_t),
            ("updated", updated_p, updated_t),
        ] {
            if over(p, t) {
                details.push(format!("{what} {}% > {}%", pct(p), pct(t)));
            }
        }
        if under(added_p, added_t) && under(removed_p, removed_t) && under(updated_p, updated_t) {
            return b.passed_with(format!(
                "{} added={}% (<{}%), removed={}% (<{}%), updated={}% (<{}%)",
                self.name,
                pct(added_p),
                pct(added_t),
                pct(removed_p),
                pct(removed_t),
                pct(updated_p),
                pct(updated_t)
            ));
        }
        b.failed(format!(
            "'{name}' record count change exceeds threshold: {}",
            details.join(", ")
        ))
    }
}

/// Runs a function on the previous and new versions of every record of `T`
/// that a cycle modified (removed and added again with the same primary
/// key), and fails the cycle when it returns `false` for one: Java's
/// `ObjectModificationValidator`, named `ObjectModificationValidator_<type>`.
///
/// The records are read through `T`'s typed view, bound to the previous and
/// the new state: the function compares two handles.
///
/// ```ignore
/// let year_unchanged = ObjectModificationValidator::new(
///     Model::<Movie>::new()?,
///     |old: MovieRef<'_>, new: MovieRef<'_>| old.release_year() == new.release_year(),
/// );
/// ```
pub struct ObjectModificationValidator<T: HollowType, F> {
    model: Model<T>,
    filter: F,
    name: String,
}

impl<T, F> ObjectModificationValidator<T, F>
where
    T: HollowType,
    F: for<'a> Fn(T::Value<'a>, T::Value<'a>) -> bool + Send + Sync,
{
    /// Validates the modified records of `model`'s type with `filter`, which
    /// returns whether a modification is acceptable.
    pub fn new(model: Model<T>, filter: F) -> Self {
        let name = format!("ObjectModificationValidator_{}", model.type_name());
        ObjectModificationValidator {
            model,
            filter,
            name,
        }
    }
}

impl<T, F> Validator for ObjectModificationValidator<T, F>
where
    T: HollowType,
    F: for<'a> Fn(T::Value<'a>, T::Value<'a>) -> bool + Send + Sync,
{
    fn name(&self) -> &str {
        &self.name
    }

    fn validate(&self, produced: &ProducedState<'_>) -> ValidationResult {
        let mut views = None;
        modifications(
            &self.name,
            self.model.type_name(),
            produced,
            &mut |old, from, new, to| {
                if views.is_none() {
                    views = Some((self.model.build(old), self.model.build(new)));
                }
                match &views {
                    Some((Ok(old), Ok(new))) => match (old.get(from), new.get(to)) {
                        (Some(a), Some(b)) => Ok((self.filter)(a, b)),
                        _ => Ok(true),
                    },
                    Some((Err(err), _) | (_, Err(err))) => Err(err.to_string()),
                    None => Ok(true),
                }
            },
        )
    }
}

/// What a modification check compares: the previous state and a record's
/// ordinal in it, the new state and the record's ordinal in it.
pub(super) type Compare<'c> =
    dyn FnMut(&ReadState, Ordinal, &ReadState, Ordinal) -> Result<bool, String> + 'c;

/// Java's `ObjectModificationValidator.onValidate`, comparing the records a
/// cycle removed and added again with the same key through `compare`.
pub(super) fn modifications(
    name: &str,
    type_name: &str,
    produced: &ProducedState<'_>,
    compare: &mut Compare<'_>,
) -> ValidationResult {
    let b = ValidationResult::builder(name).detail(DETAIL_TYPE_NAME, type_name);
    let Some(t) = produced.state.type_state(type_name) else {
        return b.failed(format!(
            "Cannot execute ObjectModificationValidator on missing type {type_name}"
        ));
    };
    let Schema::Object(object) = t.schema() else {
        return b.failed(format!(
            "Cannot execute ObjectModificationValidator on type {type_name} because it is not a HollowObjectSchema - it is a {}",
            java_kind(t.kind())
        ));
    };
    let (Some((_, prior)), true) = (produced.previous, count(previous(produced, type_name)) > 0)
    else {
        return b.detail(DETAIL_SKIPPED, true).passed_with(format!(
            "Nothing to do because previous cycle has no {type_name}"
        ));
    };
    let gone = and_not(populated(prior, type_name), Some(t.populated_ordinals()));
    if gone.is_empty() {
        return b.detail(DETAIL_SKIPPED, true).passed_with(format!(
            "Nothing to do because {type_name} has no removals or modifications"
        ));
    }
    let thrown = |message: String| ValidationResult::builder(name).error(message);
    let key = match object.primary_key() {
        Some(key) if !key.is_empty() => key.to_vec(),
        _ => {
            return thrown(format!(
                "ObjectModificationValidator: type {type_name} declares no primary key"
            ));
        }
    };
    let current = match UniqueKeyIndex::new(produced.state, type_name, &key) {
        Ok(index) => index,
        Err(err) => return thrown(index_error(&err)),
    };
    let reader = match KeyReader::new(prior, type_name, &key) {
        Ok(reader) => reader,
        Err(err) => return thrown(err),
    };
    for from in gone {
        let candidate = reader.key(from);
        let to = match find(&current, &candidate) {
            Ok(Some(to)) => to,
            Ok(None) => continue,
            Err(err) => {
                return thrown(format!(
                    "cannot look up the key {} of a removed or modified record in the new state: {err}",
                    javafmt::key(&candidate)
                ));
            }
        };
        match compare(prior, from, produced.state, to) {
            Ok(true) => {}
            Ok(false) => {
                return b
                    .detail("candidateKey", javafmt::key(&candidate))
                    .detail("fromOrdinal", from)
                    .detail("toOrdinal", to)
                    .failed("Validation failed for candidate key");
            }
            Err(err) => return thrown(err),
        }
    }
    b.passed()
}

impl<T: HollowType, F> fmt::Debug for ObjectModificationValidator<T, F> {
    /// The validator's name.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ObjectModificationValidator")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}
