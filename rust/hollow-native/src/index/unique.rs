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
use super::{Error, Rebuild, Updatable, Update, object_type};
use crate::read::path::{self, KeyPath, PathRules};
use crate::read::{
    Converted, FieldKind, FieldValue, Key, ObjectState, Ordinal, OrdinalSet, ReadState,
    StateChanges, TypeState,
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
/// indexes of the states that hold the same type states; the buckets are
/// also shared by the indexes of states that hold the same records in
/// other type states.
struct Table {
    root: Arc<ObjectState>,
    fields: Box<[FieldReader]>,
    slots: Arc<Packed>,
    size: u64,
    fp_bits: u32,
    fp_mask: u64,
    count: usize,
    duplicates: OnceLock<bool>,
}

/// The highest load of a table built from scratch.
const MAX_BUILD_LOAD: f64 = 0.8;
/// The load band a table updated by deltas stays in (Go's); outside it the
/// table is rebuilt at its build load.
const MIN_DELTA_LOAD: f64 = 0.3;
/// See [`MIN_DELTA_LOAD`].
const MAX_DELTA_LOAD: f64 = 0.85;
/// The most removed records an incremental update takes out, as a fraction
/// of the records indexed (Java's `shouldPerformDeltaUpdate`).
const MAX_DELTA_REMOVED: f64 = 0.1;
/// The most records an incremental update removes and adds together, as a
/// fraction of the records indexed: beyond it, a rebuild costs less.
///
/// A rebuild reads every key once, in ordinal order. An update reads, at
/// random, the key of each record removed or added and of the records after
/// a removed one that may move back: on the performance dataset (40,000
/// `Title` records keyed by `id`, 3,200 removed and 3,200 added per delta)
/// 15,000 keys, 2.3 per record changed, at twice a rebuild's cost per key
/// (0.7 ms against 0.9 ms for a rebuild). They break even near a fifth of
/// the records changed.
const MAX_DELTA_CHANGED: f64 = 0.2;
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
pub(super) fn java_index_table_size(n: u64) -> u64 {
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
    /// without changing `self`), reusing what it can:
    ///
    /// - When the indexed type and the types its key paths cross are the
    ///   same type states in `next` ([`TypeState::ptr_eq`]), the result
    ///   shares this index's table: O(key paths).
    /// - When they hold the same records ([`ReadState::changes_since`]
    ///   reports no change in them), the result shares its buckets.
    /// - When `next` descends from [`state`](UniqueKeyIndex::state) by one
    ///   or more deltas, the result is a copy of the table with the records
    ///   the deltas removed taken out and the ones they added put in, as
    ///   Java's delta update does: a memory copy of the table, plus
    ///   O(records removed and added).
    /// - Otherwise it is built from scratch over `next`: after a snapshot,
    ///   and when an update is not worthwhile or not possible: more than a
    ///   tenth of the records were removed (Java's rule), or more than a
    ///   fifth removed and added together, or the update would read more
    ///   than half as many keys as a rebuild (long runs of duplicate keys),
    ///   all of which make a rebuild cheaper; the table would be fuller than 85% or
    ///   emptier than 30%, or larger than a table built for its records may
    ///   be; the ordinals need another number of bits; or the key reads
    ///   other fields in `next`. A key that reads through
    ///   references is also rebuilt when a record its paths reach was
    ///   replaced by another at the same ordinal: a record that did not
    ///   change would then have another key.
    ///
    /// Either way the result answers every lookup as an index built from
    /// scratch over `next` does, duplicate keys included.
    ///
    /// # Errors
    ///
    /// The errors of [`UniqueKeyIndex::new`] over `next`, such as a type
    /// that `next` no longer holds.
    pub fn updated(&self, next: &ReadState) -> Result<UniqueKeyIndex, Error> {
        self.update(next).map(|(index, _)| index)
    }

    /// [`updated`](UniqueKeyIndex::updated), and how it was done.
    pub(crate) fn update(&self, next: &ReadState) -> Result<(UniqueKeyIndex, Update), Error> {
        let UniqueInner {
            state,
            shape,
            table,
        } = &self.inner;
        let index = |shape: &Arc<Shape>, table: Arc<Table>| UniqueKeyIndex {
            inner: UniqueInner {
                state: next.clone(),
                shape: Arc::clone(shape),
                table,
            },
        };
        if table.is_bound_to(next) {
            return Ok((index(shape, Arc::clone(table)), Update::Shared));
        }
        let (root, fields, field_types) = bind(next, &shape.type_name, &shape.field_paths)?;
        let reason = if field_types != shape.field_types || !table.reads_like(&fields) {
            Rebuild::KeyChanged
        } else if let Some(changes) = next.changes_since_in(state, table.types_read()) {
            match table.updated(&root, &fields, &changes) {
                Ok((updated, how)) => return Ok((index(shape, Arc::new(updated)), how)),
                Err(reason) => reason,
            }
        } else {
            Rebuild::Unrelated
        };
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
        Ok((index(&shape, Arc::new(table)), Update::Rebuilt(reason)))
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
            slots: Arc::new(slots.freeze()),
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

    /// The names of the types the table reads: the indexed type and the
    /// types its key paths cross.
    fn types_read(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.root.schema().name()).chain(
            self.fields
                .iter()
                .filter_map(FieldReader::path)
                .flat_map(|p| p.states().map(|s| s.schema().name())),
        )
    }

    /// Whether `fields` read the same fields of the same types as this
    /// table's readers (in another state).
    fn reads_like(&self, fields: &[FieldReader]) -> bool {
        fields.len() == self.fields.len()
            && fields
                .iter()
                .zip(&*self.fields)
                .all(|(a, b)| a.same_shape(b))
    }

    /// The table over `root` read through `fields`, bound to a state that
    /// descends from this table's by deltas with `changes` and that reads
    /// like it ([`reads_like`](Table::reads_like)): this table's buckets
    /// when the records it reads did not change, and otherwise a copy of
    /// them with the removed records taken out and the added ones put in.
    /// `Err` says why a build from scratch is the better, or the only
    /// correct, course.
    ///
    /// Only the indexed type's changes are applied, which is sound because
    /// the key of a record that did not change can change only when a
    /// record its key paths reach through a reference is replaced by
    /// another at the same ordinal:
    ///
    /// - a record is a value: one whose fields, references included,
    ///   change is another record, removed and added;
    /// - a removed record that is still referenced leaves its referrers
    ///   with a reference to an empty ordinal: no state holds that (a
    ///   producer removes a record only when nothing references it), so a
    ///   record whose reference led to a removed record was itself removed
    ///   in the same delta;
    /// - what is left is an ordinal that holds one record before and
    ///   another after. A producer reuses an ordinal only in a later cycle
    ///   than the one that freed it (Java's `ByteArrayOrdinalMap`), so a
    ///   single delta does not do this, but [`ReadState::changes_since`]
    ///   across several deltas cannot tell a freed and reused ordinal from
    ///   a replaced one, and lists either as removed and added: the table
    ///   is then rebuilt.
    fn updated(
        &self,
        root: &Arc<ObjectState>,
        fields: &[FieldReader],
        changes: &StateChanges,
    ) -> Result<(Table, Update), Rebuild> {
        let table = |slots: Arc<Packed>, count: usize, duplicates: OnceLock<bool>| Table {
            root: Arc::clone(root),
            fields: fields.into(),
            slots,
            size: self.size,
            fp_bits: self.fp_bits,
            fp_mask: self.fp_mask,
            count,
            duplicates,
        };
        if self.types_read().all(|t| changes.get(t).is_none()) {
            // The same records, in other type states (a delta that changed
            // nothing in them, or a reshard).
            let duplicates = match self.duplicates.get() {
                Some(&known) => OnceLock::from(known),
                None => OnceLock::new(),
            };
            let shared = table(Arc::clone(&self.slots), self.count, duplicates);
            return Ok((shared, Update::Rebound));
        }
        let ordinal_bits = bits_for(root.max_ordinal().map_or(0, |m| u64::from(m) + 1));
        if ordinal_bits + self.fp_bits != self.slots.width() {
            return Err(Rebuild::OrdinalWidth);
        }
        let replaced = fields
            .iter()
            .filter_map(FieldReader::path)
            // The records reached through a reference: those of every
            // state of the path but the first, the indexed type's.
            .flat_map(|p| p.states().skip(1))
            .filter_map(|s| changes.get(s.schema().name()))
            .any(|c| intersects(c.removed(), c.added()));
        if replaced {
            return Err(Rebuild::ReplacedReference);
        }
        let empty = OrdinalSet::default();
        let (removed, added) = changes
            .get(root.schema().name())
            .map_or((&empty, &empty), |c| (c.removed(), c.added()));
        if removed.len() as f64 > MAX_DELTA_REMOVED * self.count as f64 {
            return Err(Rebuild::ManyRemoved);
        }
        let count = self.count - removed.len() + added.len();
        let load = count as f64 / self.size as f64;
        if !(MIN_DELTA_LOAD..=MAX_DELTA_LOAD).contains(&load) {
            return Err(Rebuild::Load);
        }
        if !self.fits(count as u64, ordinal_bits) {
            return Err(Rebuild::Memory);
        }
        let costly = (removed.len() + added.len()) as f64 > MAX_DELTA_CHANGED * count as f64;
        if costly && !cost::ignored() {
            return Err(Rebuild::Costly);
        }
        let mut slots = self.slots.copy_mut();
        // An update reads keys at twice a rebuild's cost: past half as
        // many as a rebuild reads, it gives up. Long runs of duplicate keys
        // make each removal move, and each insertion pass, many records:
        // Title.name on the performance dataset, 30,000 of whose 40,000
        // records share 84 names, reads 7 million keys in 500 ms to update,
        // against 50 ms to rebuild.
        let mut reads = Reads {
            left: if cost::ignored() {
                usize::MAX
            } else {
                count / 2
            },
        };
        // Removals first, read in this table's state, which holds every
        // record the table does; then the additions, read in the new one,
        // which holds every record left in the table.
        for ordinal in removed {
            self.remove(&mut slots, ordinal, &mut reads)?;
        }
        for ordinal in added {
            self.insert(fields, &mut slots, ordinal, &mut reads)?;
        }
        let updated = table(Arc::new(slots.freeze()), count, OnceLock::new());
        Ok((updated, Update::Incremental))
    }

    /// Whether this table's buckets take no more memory than a table built
    /// from scratch for `n` records whose ordinals plus one take `w` bits
    /// may take: its own size, or Java's for the same records.
    fn fits(&self, n: u64, w: u32) -> bool {
        let (size, fp) = geometry(n, w);
        let fresh = size * u64::from(w + fp);
        let java = java_index_table_size(n) * u64::from(w);
        self.size * u64::from(self.slots.width()) <= fresh.max(java)
    }

    /// The bucket after `b`.
    #[inline]
    fn next_bucket(&self, b: u64) -> u64 {
        if b + 1 == self.size { 0 } else { b + 1 }
    }

    /// Takes the record at `ordinal`, read through this table's readers,
    /// out of `slots` (a copy of this table's buckets), and moves back the
    /// records after it that the hole would otherwise cut off from their
    /// home bucket (backward-shift deletion: Go's `remove`). Records keep
    /// their order along the probe sequence, so duplicates of one key stay
    /// in ascending ordinal order. [`Rebuild::Failed`] when the record is
    /// not there.
    fn remove(
        &self,
        slots: &mut PackedMut,
        ordinal: Ordinal,
        reads: &mut Reads,
    ) -> Result<(), Rebuild> {
        reads.spend()?;
        let h = record_hash(&self.fields, ordinal).ok_or(Rebuild::Failed)?;
        let target = (u64::from(ordinal) + 1) << self.fp_bits | h & self.fp_mask;
        let mut b = bucket_of(h, self.size);
        for probed in 0.. {
            let slot = slots.get(b);
            if slot == 0 || probed == self.size {
                return Err(Rebuild::Failed);
            }
            if slot == target {
                break;
            }
            b = self.next_bucket(b);
        }
        slots.set(b, 0);
        let mut hole = b;
        // Every bucket but the hole is visited once before the scan meets
        // an empty one (the hole, at the latest).
        loop {
            b = self.next_bucket(b);
            let slot = slots.get(b);
            if slot == 0 {
                return Ok(());
            }
            reads.spend()?;
            let h = self
                .ordinal_of(slot)
                .and_then(|o| record_hash(&self.fields, o))
                .ok_or(Rebuild::Failed)?;
            let home = bucket_of(h, self.size);
            // The record stays unless the hole lies between its home
            // bucket and it, cyclically: home in (hole, b] means the hole
            // is not on its probe sequence.
            if !cyclically_between(hole, b, home) {
                slots.set(hole, slot);
                slots.set(b, 0);
                hole = b;
            }
        }
    }

    /// Puts the record at `ordinal`, read through `fields`, into `slots`
    /// (laid out as this table). Records with equal keys stay in ascending
    /// ordinal order along their probe sequence, as a build from scratch
    /// leaves them, so that a lookup of a duplicate key finds the lowest
    /// ordinal either way. [`Rebuild::Failed`] when a key path crosses a
    /// null reference (a build reports it) or the table is full.
    fn insert(
        &self,
        fields: &[FieldReader],
        slots: &mut PackedMut,
        ordinal: Ordinal,
        reads: &mut Reads,
    ) -> Result<(), Rebuild> {
        reads.spend()?;
        let h = record_hash(fields, ordinal).ok_or(Rebuild::Failed)?;
        let mut carried = (
            ordinal,
            (u64::from(ordinal) + 1) << self.fp_bits | h & self.fp_mask,
        );
        let mut b = bucket_of(h, self.size);
        for _ in 0..self.size {
            let slot = slots.get(b);
            if slot == 0 {
                slots.set(b, carried.1);
                return Ok(());
            }
            if slot & self.fp_mask == carried.1 & self.fp_mask {
                let other = self.ordinal_of(slot).ok_or(Rebuild::Failed)?;
                if other > carried.0 {
                    reads.spend()?;
                    if same_key(fields, other, carried.0) {
                        // The lower ordinal takes the bucket; the other,
                        // with the same key and so the same home, moves on.
                        slots.set(b, carried.1);
                        carried = (other, slot);
                    }
                }
            }
            b = self.next_bucket(b);
        }
        Err(Rebuild::Failed)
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
        same_key(&self.fields, a, b)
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

/// Whether the records at `a` and `b` have equal keys, read through
/// `fields`.
fn same_key(fields: &[FieldReader], a: Ordinal, b: Ordinal) -> bool {
    fields
        .iter()
        .all(|f| matches!((f.read(a), f.read(b)), (Some(x), Some(y)) if x == y))
}

/// Whether updates on this thread ignore what they cost: for the
/// measurements that compare an incremental update with a rebuild.
pub(super) mod cost {
    #[cfg(test)]
    thread_local! {
        static IGNORED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Whether the cost rules are off on this thread.
    #[inline]
    pub(super) fn ignored() -> bool {
        #[cfg(test)]
        return IGNORED.with(std::cell::Cell::get);
        #[cfg(not(test))]
        false
    }

    /// Turns the cost rules off (or on again) on this thread.
    #[cfg(test)]
    pub(crate) fn ignore(ignored: bool) {
        IGNORED.with(|c| c.set(ignored));
    }
}

/// The key reads an incremental update has left before a rebuild would
/// have been cheaper.
struct Reads {
    left: usize,
}

impl Reads {
    /// Counts one more record whose key is read; [`Rebuild::Costly`] when
    /// none is left.
    #[inline]
    fn spend(&mut self) -> Result<(), Rebuild> {
        self.left = self.left.checked_sub(1).ok_or(Rebuild::Costly)?;
        Ok(())
    }
}

/// Whether two sets share an ordinal.
fn intersects(a: &OrdinalSet, b: &OrdinalSet) -> bool {
    a.words().iter().zip(b.words()).any(|(x, y)| x & y != 0)
}

/// Whether `x` lies in the cyclic interval `(from, to]`.
fn cyclically_between(from: u64, to: u64, x: u64) -> bool {
    if to > from {
        x > from && x <= to
    } else {
        x > from || x <= to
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
