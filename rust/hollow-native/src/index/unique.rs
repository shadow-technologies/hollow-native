// SPDX-License-Identifier: Apache-2.0

//! The unique key index: one record per key.
//!
//! The index is one open-addressed table of `size` buckets, bit-packed:
//! a bucket holds `(ordinal + 1) << fp_bits | fingerprint`, and 0 when it
//! is empty. The fingerprint is a few bits of the key's hash, which let a
//! lookup skip most of the records it probes without reading them. No key
//! value is stored: a lookup reads the key fields of the records it probes
//! from the state.
//!
//! The table takes at most the memory Java's `HollowPrimaryKeyIndex` takes
//! for the same records (a power of two of buckets as wide as an ordinal, at
//! most 70% full), less a margin where it can, and spends the part of it
//! Java leaves empty on fingerprint bits ([`geometry`]). The number of
//! buckets need not be a power of two: a hash selects its bucket by the high
//! half of `hash * size`.

use std::fmt;
use std::sync::{Arc, OnceLock};

use super::table::{PADDING_BITS, Packed, PackedMut, bits_for};
use super::value::{FieldReader, KEY_SEED, Mode, Query, Value, bucket_of, fold};
use super::{Error, Updatable, object_type};
use crate::read::path::{self, KeyPath, PathRules};
use crate::read::{
    Converted, FieldKind, FieldValue, Key, ObjectState, Ordinal, ReadState, TypeState,
};
use crate::schema::FieldType;

/// Finds the record of an object type with a given key, made of one or more
/// field paths: Java's `HollowPrimaryKeyIndex` (and `HollowUniqueKeyIndex`),
/// for the type's primary key or any other.
///
/// A key should identify one record. The producer does not enforce it: when
/// several records share a key, [`find`](UniqueKeyIndex::find) returns one
/// of them (the lowest ordinal, in an index built from scratch), and
/// [`duplicate_keys`](UniqueKeyIndex::duplicate_keys) reports them.
///
/// The index is an open-addressed table of ordinals, bit-packed; it stores
/// no key values and reads them from the state it holds
/// ([`state`](UniqueKeyIndex::state)), whose ordinals it returns. It is
/// immutable and `Send + Sync`; see the [module](super) documentation for
/// field paths, key conversions and nulls.
///
/// ```
/// use hollow_native::index::{Error, UniqueKeyIndex};
/// use hollow_native::read::{KeyValue, ReadState};
///
/// # let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/edge-dedup-snapshot-1.blob");
/// let state = ReadState::read_snapshot(std::fs::File::open(path)?)?;
/// // Movie @PrimaryKey(id) { long id; String title; ListOfString tags; }
/// let by_id = UniqueKeyIndex::primary_key(&state, "Movie")?;
/// let movie = by_id.find(3i64).ok_or("no movie 3")?;
/// let movies = state.object_type("Movie").ok_or("no Movie type")?;
/// assert_eq!(movies.read_long(movie, 0), Some(3));
/// assert_eq!(by_id.find(99i64), None);
///
/// // `title` expands into the only field of String. Movie 4 has no title,
/// // so the movies cannot be indexed by it, as in Java.
/// assert!(matches!(
///     UniqueKeyIndex::new(&state, "Movie", ["title"]),
///     Err(Error::NullKeyField { ordinal: 3, .. })
/// ));
/// // `title!` stops at the reference: the key is the String's ordinal, and
/// // -1 for none. Two movies share the title "same".
/// let by_title = UniqueKeyIndex::new(&state, "Movie", ["title!"])?;
/// assert!(by_title.find(KeyValue::Int(-1)).is_some());
/// assert!(by_title.contains_duplicates());
/// assert_eq!(by_title.duplicate_keys().map(|d| d.count).collect::<Vec<_>>(), [2]);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use = "an index is immutable: updated returns the new index rather than changing this one"]
pub struct UniqueKeyIndex {
    inner: UniqueInner,
}

/// The state an index reads, what it was asked for, and its table.
struct UniqueInner {
    state: ReadState,
    shape: Arc<Shape>,
    table: Arc<Table>,
}

/// What the index was asked for: the same for every state it follows.
#[derive(Debug)]
struct Shape {
    type_name: String,
    field_paths: Box<[String]>,
    field_types: Box<[FieldType]>,
}

/// The paths bound to a state, and the table of its records. Shared by the
/// indexes of the states that hold the same type states.
struct Table {
    root: Arc<ObjectState>,
    fields: Box<[FieldReader]>,
    slots: Packed,
    size: u64,
    fp_bits: u32,
    fp_mask: u64,
    count: usize,
    duplicates: OnceLock<bool>,
}

/// The highest load of a table built from scratch.
const MAX_BUILD_LOAD: f64 = 0.8;
/// The most fingerprint bits a bucket holds.
const MAX_FP_BITS: u32 = 4;

/// The number of buckets and of fingerprint bits of a table for `n`
/// records whose ordinals plus one take `w` bits.
///
/// It spends the memory Java's table takes (a power of two of buckets at a
/// load factor of at most 0.7, each as wide as an ordinal), less a margin
/// of a sixteenth where it can, rounded down to whole 8 KiB pages above
/// 32 KiB (what an allocator hands out for an array that large), and turns
/// the part of it Java leaves empty into fingerprint bits. Small tables,
/// where the rounding leaves no room, get Java's load factor.
fn geometry(n: u64, w: u32) -> (u64, u32) {
    let java = java_index_table_size(n) * u64::from(w);
    for budget in [java - java / 16, java] {
        let mut budget = budget;
        let bytes = budget / 8;
        if bytes > 32 << 10 {
            budget = (bytes & !((8 << 10) - 1)) * 8;
        }
        // The array's padding.
        budget -= budget.min(PADDING_BITS);
        for fp in (0..=MAX_FP_BITS).rev() {
            if w + fp == 0 {
                break;
            }
            let size = budget / u64::from(w + fp);
            if size > n && n as f64 <= MAX_BUILD_LOAD * size as f64 {
                return (size, fp);
            }
        }
    }
    (n * 10 / 7 + 1, 0)
}

/// Java's `HashCodes.hashTableSize` for indexes: the power-of-two number
/// of buckets Java's indexes use for `n` elements.
fn java_index_table_size(n: u64) -> u64 {
    match n {
        0 => 1,
        1 | 2 => n * 2,
        _ => 1 << bits_for(n * 10 / 7 - 1),
    }
}

impl UniqueKeyIndex {
    /// Indexes the object type `type_name` of `state` by the primary key
    /// its schema declares (Java's `HollowPrimaryKeyIndex(engine,
    /// primaryKey)`).
    ///
    /// O(records of the type).
    ///
    /// # Errors
    ///
    /// [`Error::NoPrimaryKey`] when the schema declares none, and otherwise
    /// as [`UniqueKeyIndex::new`].
    pub fn primary_key(state: &ReadState, type_name: &str) -> Result<UniqueKeyIndex, Error> {
        let root = object_type(state, type_name)?;
        let Some(key) = root.schema().primary_key() else {
            return Err(Error::NoPrimaryKey {
                type_name: type_name.to_owned(),
            });
        };
        UniqueKeyIndex::new(state, type_name, key)
    }

    /// Indexes the object type `type_name` of `state` by the given field
    /// paths, in key order (Java's `HollowPrimaryKeyIndex(engine, type,
    /// fieldPaths...)`).
    ///
    /// O(records of the type).
    ///
    /// # Errors
    ///
    /// - [`Error::NoSuchType`], [`Error::NotAnObjectType`]: the type is not
    ///   an object type of `state`;
    /// - [`Error::NoFieldPaths`]: `field_paths` is empty;
    /// - [`Error::InvalidFieldPath`]: a path does not resolve;
    /// - [`Error::NullKeyField`]: a record's key path crosses a null
    ///   reference, which Java cannot index either (it throws a
    ///   `NullPointerException`).
    pub fn new<I>(
        state: &ReadState,
        type_name: &str,
        field_paths: I,
    ) -> Result<UniqueKeyIndex, Error>
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        let field_paths: Box<[String]> = field_paths
            .into_iter()
            .map(|p| p.as_ref().to_owned())
            .collect();
        object_type(state, type_name)?;
        if field_paths.is_empty() {
            return Err(Error::NoFieldPaths);
        }
        let (root, fields, field_types) = bind(state, type_name, &field_paths)?;
        let shape = Arc::new(Shape {
            type_name: type_name.to_owned(),
            field_types,
            field_paths,
        });
        let table = Table::build(&shape, root, fields)?;
        Ok(UniqueKeyIndex {
            inner: UniqueInner {
                state: state.clone(),
                shape,
                table: Arc::new(table),
            },
        })
    }

    /// The ordinal of the record whose key fields equal `key`, in key order
    /// (Java's `getMatchingOrdinal`), or `None`.
    ///
    /// Values convert as [`KeyValue`](crate::read::KeyValue) documents. As
    /// in Java, a null `int` or `long` field matches `i32::MIN` or
    /// `i64::MIN`, a null reference -1, a null `boolean` or `string` field
    /// matches [`KeyValue::Null`](crate::read::KeyValue::Null), and NaN
    /// matches nothing. A key that cannot match (see
    /// [`check_key`](UniqueKeyIndex::check_key)) finds nothing; Java throws.
    ///
    /// O(1) expected; no allocation for any key, `string` keys included.
    #[inline]
    pub fn find<K: Key>(&self, key: K) -> Option<Ordinal> {
        self.inner.table.find(&key)
    }

    /// Whether `key` can be looked up: `Ok` when it has a value for each
    /// field and each converts to its field's type (whether or not a
    /// record has the key), and otherwise why [`find`](UniqueKeyIndex::find)
    /// will find nothing.
    ///
    /// NaN is a value that converts (and matches nothing, as in Java).
    ///
    /// # Errors
    ///
    /// [`Error::KeyLength`], [`Error::KeyValueType`] or
    /// [`Error::NullKeyValue`].
    pub fn check_key<K: Key>(&self, key: K) -> Result<(), Error> {
        let fields = &self.inner.table.fields;
        if key.field_count() != fields.len() {
            return Err(Error::KeyLength {
                expected: fields.len(),
                found: key.field_count(),
            });
        }
        for (position, field) in fields.iter().enumerate() {
            let value = key.field(position);
            match value.convert(field.kind()) {
                Some(Converted::Null)
                    if !matches!(field.kind(), FieldKind::Boolean | FieldKind::String) =>
                {
                    return Err(Error::NullKeyValue { position });
                }
                Some(_) => {}
                None => {
                    return Err(Error::KeyValueType {
                        position,
                        field_type: self.inner.shape.field_types[position].clone(),
                    });
                }
            }
        }
        Ok(())
    }

    /// Whether two or more records share a key (Java's
    /// `containsDuplicates`). Scans the table the first time it is asked,
    /// O(records), and remembers the answer.
    pub fn contains_duplicates(&self) -> bool {
        let table = &self.inner.table;
        *table
            .duplicates
            .get_or_init(|| table.duplicates().next().is_some())
    }

    /// The keys that two or more records share, each once, with how many
    /// records share it, in the order of their first record (Java's
    /// `getDuplicateKeys`, which can report a key twice). Take as many as
    /// you need: `duplicate_keys().take(10)`.
    ///
    /// Keys compare as Java's `HollowReadFieldUtils.fieldsAreEqual` does:
    /// NaN equals NaN and null equals null. Scans the table: O(records).
    pub fn duplicate_keys(&self) -> impl Iterator<Item = DuplicateKey<'_>> {
        let table = &*self.inner.table;
        table
            .duplicates()
            .map(|(first_ordinal, count)| DuplicateKey {
                key: table.record_key(first_ordinal).unwrap_or_default(),
                count,
                first_ordinal,
            })
    }

    /// The state the index was built over (or updated to): every ordinal
    /// the index returns is an ordinal of this state, which is where to
    /// read the record.
    pub fn state(&self) -> &ReadState {
        &self.inner.state
    }

    /// The indexed object type's name.
    pub fn type_name(&self) -> &str {
        &self.inner.shape.type_name
    }

    /// The key's field paths, as given (Java's `getPrimaryKey().getFieldPaths()`).
    pub fn field_paths(&self) -> &[String] {
        &self.inner.shape.field_paths
    }

    /// The types of the key's fields, in key order: the type of the field
    /// each path ends at, or a reference for a path ending in `!` (Java's
    /// `getFieldTypes`).
    pub fn field_types(&self) -> &[FieldType] {
        &self.inner.shape.field_types
    }

    /// The approximate memory the index holds, in bytes, excluding the
    /// state it reads (Java's `approxHeapFootprintInBytes`): its table.
    pub fn approx_heap_size(&self) -> usize {
        self.inner.table.slots.heap_size()
    }

    /// The index over `next` (Java's delta updates of a listening index,
    /// without changing `self`).
    ///
    /// - When the indexed type, and the types its key paths cross, are the
    ///   same in `next` ([`TypeState::ptr_eq`]), the result shares this
    ///   index's table: O(key paths).
    /// - Otherwise it is built from scratch over `next`. (Updating a copy
    ///   of the table with the records a delta removed and added, as Java's
    ///   delta update does, is not built yet.)
    ///
    /// # Errors
    ///
    /// The errors of [`UniqueKeyIndex::new`] over `next`, such as a type
    /// that `next` no longer holds.
    pub fn updated(&self, next: &ReadState) -> Result<UniqueKeyIndex, Error> {
        let UniqueInner { shape, table, .. } = &self.inner;
        if table.is_bound_to(next) {
            return Ok(UniqueKeyIndex {
                inner: UniqueInner {
                    state: next.clone(),
                    shape: Arc::clone(shape),
                    table: Arc::clone(table),
                },
            });
        }
        // An incremental update belongs here: when `next` descends from
        // `self.state()` by deltas (`ReadState::changes_since`) and few
        // records changed, a copy of the table with the removed records
        // taken out and the added ones put in.
        let (root, fields, field_types) = bind(next, &shape.type_name, &shape.field_paths)?;
        let shape = if field_types == shape.field_types {
            Arc::clone(shape)
        } else {
            Arc::new(Shape {
                type_name: shape.type_name.clone(),
                field_paths: shape.field_paths.clone(),
                field_types,
            })
        };
        let table = Table::build(&shape, root, fields)?;
        Ok(UniqueKeyIndex {
            inner: UniqueInner {
                state: next.clone(),
                shape,
                table: Arc::new(table),
            },
        })
    }

    /// The key values of the record at `ordinal`, as
    /// [`DuplicateKey::key`] holds them; `None` when it holds no record.
    #[cfg(test)]
    pub(crate) fn record_key(&self, ordinal: Ordinal) -> Option<Vec<Option<FieldValue<'_>>>> {
        self.inner.table.record_key(ordinal)
    }
}

/// The root state, the readers and the types of a key bound to a state.
type Bound = (Arc<ObjectState>, Box<[FieldReader]>, Box<[FieldType]>);

/// Binds the key's field paths to `state`.
fn bind(state: &ReadState, type_name: &str, field_paths: &[String]) -> Result<Bound, Error> {
    let root = Arc::clone(object_type(state, type_name)?);
    let invalid = |path: &str, reason: &str| Error::InvalidFieldPath {
        type_name: type_name.to_owned(),
        path: path.to_owned(),
        reason: reason.to_owned(),
    };
    let paths = field_paths
        .iter()
        .map(|p| {
            let segments = path::resolve(state.types(), type_name, p, PathRules::KEY)
                .map_err(|e| invalid(p, e.reason()))?;
            KeyPath::new(&segments).ok_or_else(|| invalid(p, "the path names no field"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let types = paths.iter().map(|p| p.field_type().clone()).collect();
    Ok((
        root,
        paths.into_iter().map(FieldReader::new).collect(),
        types,
    ))
}

impl Table {
    /// Indexes every record of `root`.
    fn build(
        shape: &Shape,
        root: Arc<ObjectState>,
        fields: Box<[FieldReader]>,
    ) -> Result<Table, Error> {
        let n = root.populated_ordinals().len();
        let ordinal_bits = bits_for(root.max_ordinal().map_or(0, |m| u64::from(m) + 1));
        let (size, fp_bits) = geometry(n as u64, ordinal_bits);
        let mut slots = PackedMut::new(size, ordinal_bits + fp_bits);
        let fp_mask = (1 << fp_bits) - 1;
        for ordinal in root.populated_ordinals() {
            let Some(h) = record_hash(&fields, ordinal) else {
                let path = fields
                    .iter()
                    .position(|f| f.read(ordinal).is_none())
                    .map_or("", |i| &shape.field_paths[i]);
                return Err(Error::NullKeyField {
                    type_name: shape.type_name.clone(),
                    path: path.to_owned(),
                    ordinal,
                });
            };
            // The table always has an empty bucket: size > n.
            let mut b = bucket_of(h, size);
            while slots.get(b) != 0 {
                b += 1;
                if b == size {
                    b = 0;
                }
            }
            slots.set(b, (u64::from(ordinal) + 1) << fp_bits | h & fp_mask);
        }
        Ok(Table {
            root,
            fields,
            slots: slots.freeze(),
            size,
            fp_bits,
            fp_mask,
            count: n,
            duplicates: OnceLock::new(),
        })
    }

    /// Whether `next` holds every type state the table reads.
    fn is_bound_to(&self, next: &ReadState) -> bool {
        next.type_state(self.root.schema().name())
            .and_then(TypeState::as_object)
            .is_some_and(|root| Arc::ptr_eq(root, &self.root))
            && self
                .fields
                .iter()
                .all(|f| f.path().is_some_and(|p| p.is_bound_to(next.types())))
    }

    /// The record at a non-empty bucket value, unless the value is corrupt.
    #[inline]
    fn ordinal_of(&self, slot: u64) -> Option<Ordinal> {
        Ordinal::try_from((slot >> self.fp_bits).wrapping_sub(1)).ok()
    }

    /// Probes the table from the bucket of hash `h` for the first record
    /// with `h`'s fingerprint that `matches` accepts. It visits at most
    /// every bucket once.
    #[inline]
    fn probe(&self, h: u64, mut matches: impl FnMut(Ordinal) -> bool) -> Option<Ordinal> {
        let fp = h & self.fp_mask;
        let mut b = bucket_of(h, self.size);
        for _ in 0..self.size {
            let slot = self.slots.get(b);
            if slot == 0 {
                return None;
            }
            if slot & self.fp_mask == fp {
                if let Some(ordinal) = self.ordinal_of(slot).filter(|&o| matches(o)) {
                    return Some(ordinal);
                }
            }
            b += 1;
            if b == self.size {
                b = 0;
            }
        }
        None
    }

    /// The record with key `key`.
    #[inline]
    fn find<K: Key + ?Sized>(&self, key: &K) -> Option<Ordinal> {
        if key.field_count() != self.fields.len() {
            return None;
        }
        if let [field] = &*self.fields {
            // One field: the value is converted once.
            let query = Query::new(field.kind(), key.field(0), Mode::Unique)?;
            return self.probe(fold(KEY_SEED, query.hash()), |o| {
                field.read(o).is_some_and(|v| query.matches(&v))
            });
        }
        let mut h = KEY_SEED;
        for (i, field) in self.fields.iter().enumerate() {
            h = fold(
                h,
                Query::new(field.kind(), key.field(i), Mode::Unique)?.hash(),
            );
        }
        self.probe(h, |o| {
            self.fields.iter().enumerate().all(|(i, field)| {
                let query = Query::new(field.kind(), key.field(i), Mode::Unique);
                matches!((query, field.read(o)), (Some(q), Some(v)) if q.matches(&v))
            })
        })
    }

    /// Whether the records at `a` and `b` have equal keys.
    fn same_key(&self, a: Ordinal, b: Ordinal) -> bool {
        self.fields
            .iter()
            .all(|f| matches!((f.read(a), f.read(b)), (Some(x), Some(y)) if x == y))
    }

    /// The keys two or more records share, as the lowest ordinal with the
    /// key and the number of records with it, by lowest ordinal.
    fn duplicates(&self) -> std::vec::IntoIter<(Ordinal, usize)> {
        let mut dups = Vec::new();
        let size = self.size;
        let ordinals = self.root.max_ordinal().map_or(0, |m| m as usize + 1);
        let mut counted = vec![0u64; ordinals.div_ceil(64)];
        let mut take = |o: Ordinal| -> bool {
            let (word, bit) = ((o / 64) as usize, o % 64);
            match counted.get_mut(word) {
                Some(w) if *w >> bit & 1 == 0 => {
                    *w |= 1 << bit;
                    true
                }
                _ => false,
            }
        };
        // Records with equal keys hash alike, so each sits in the run of
        // occupied buckets that follows the first of them. Scanning from an
        // empty bucket keeps every run in one piece.
        let Some(start) = (0..size).find(|&b| self.slots.get(b) == 0) else {
            return dups.into_iter();
        };
        for n in 1..=size {
            let b = (start + n) % size;
            let slot = self.slots.get(b);
            let Some(ordinal) = self.ordinal_of(slot).filter(|_| slot != 0) else {
                continue;
            };
            if !take(ordinal) {
                continue;
            }
            let (mut first, mut count) = (ordinal, 1);
            let mut c = (b + 1) % size;
            while c != b {
                let other_slot = self.slots.get(c);
                if other_slot == 0 {
                    break;
                }
                if other_slot & self.fp_mask == slot & self.fp_mask {
                    if let Some(other) = self.ordinal_of(other_slot) {
                        if self.same_key(ordinal, other) && take(other) {
                            count += 1;
                            first = first.min(other);
                        }
                    }
                }
                c = (c + 1) % size;
            }
            if count > 1 {
                dups.push((first, count));
            }
        }
        dups.sort_unstable();
        dups.into_iter()
    }

    /// The key of the record at `ordinal`, as Java's
    /// `HollowReadFieldUtils.fieldValueObject` gives it: `None` for a null,
    /// and for the values Hollow reads nulls as.
    fn record_key(&self, ordinal: Ordinal) -> Option<Vec<Option<FieldValue<'_>>>> {
        if !self.root.populated_ordinals().contains(ordinal) {
            return None;
        }
        fn value(f: &FieldReader, ordinal: Ordinal) -> Option<FieldValue<'_>> {
            let (record, field) = f.path()?.reach(ordinal)?;
            match record.read_value(field)? {
                FieldValue::Int(i32::MIN) | FieldValue::Long(i64::MIN) => None,
                FieldValue::Float(v) if v.is_nan() => None,
                FieldValue::Double(v) if v.is_nan() => None,
                value => Some(value),
            }
        }
        Some(self.fields.iter().map(|f| value(f, ordinal)).collect())
    }
}

/// The hash of the key of the record at `ordinal`, or `None` when a key
/// path crosses a null reference.
#[inline]
fn record_hash(fields: &[FieldReader], ordinal: Ordinal) -> Option<u64> {
    fields.iter().try_fold(KEY_SEED, |h, field| {
        field.read(ordinal).map(|v: Value<'_>| fold(h, v.hash()))
    })
}

impl UniqueKeyIndex {
    /// Whether the two indexes share their tables.
    #[cfg(test)]
    pub(super) fn shares_table_with(&self, other: &UniqueKeyIndex) -> bool {
        Arc::ptr_eq(&self.inner.table, &other.inner.table)
    }
}

impl Updatable for UniqueKeyIndex {
    fn updated(&self, next: &ReadState) -> Result<UniqueKeyIndex, Error> {
        UniqueKeyIndex::updated(self, next)
    }
}

impl fmt::Debug for UniqueKeyIndex {
    /// The type, the field paths and the number of records indexed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UniqueKeyIndex")
            .field("type_name", &self.inner.shape.type_name)
            .field("field_paths", &self.inner.shape.field_paths)
            .field("records", &self.inner.table.count)
            .finish()
    }
}

/// A key that two or more records share ([`UniqueKeyIndex::duplicate_keys`]):
/// Java's `HollowPrimaryKeyIndex.DuplicateKeyInfo`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct DuplicateKey<'a> {
    /// The key's values, one per field in key order, `None` for a null
    /// field (and, as in Java, for the values Hollow reads nulls as:
    /// `i32::MIN`, `i64::MIN`, NaN). Strings and bytes borrow the state.
    pub key: Vec<Option<FieldValue<'a>>>,
    /// The number of records with the key.
    pub count: usize,
    /// The lowest ordinal of a record with the key.
    pub first_ordinal: Ordinal,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The geometry is Go's, which keeps the table within Java's budget:
    /// the budget less a sixteenth, in whole pages above 32 KiB, with as
    /// many fingerprint bits as fit at a load of at most 0.8.
    #[test]
    fn geometry_spends_javas_budget_on_fingerprints() {
        // 40,000 records with 17-bit ordinals: Java takes 65,536 buckets of
        // 17 bits.
        let (size, fp) = geometry(40_000, 17);
        let java_bits = 65_536 * 17;
        assert!(size * u64::from(17 + fp) + PADDING_BITS <= java_bits);
        assert!(40_000.0 <= MAX_BUILD_LOAD * size as f64);
        assert!(fp >= 2, "{fp}");
        for n in [0, 1, 2, 3, 10, 100, 1_000, 100_000] {
            let w = bits_for(n + 1);
            let (size, _) = geometry(n, w);
            assert!(size > n, "{n} records, {size} buckets");
        }
        assert_eq!(java_index_table_size(0), 1);
        assert_eq!(java_index_table_size(2), 4);
        assert_eq!(java_index_table_size(700), 1024);
        assert_eq!(java_index_table_size(717), 1024);
        assert_eq!(java_index_table_size(718), 2048);
    }
}
