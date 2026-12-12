// SPDX-License-Identifier: Apache-2.0

//! The records of list, set and map types, read one record at a time
//! through record views.
//!
//! The three kinds share one layout ([`CollShard`]), Java's
//! `HollowListTypeDataElements` and its set and map counterparts: per shard
//! ordinal a header holding where the record's units end (and, for sets and
//! maps, its size), and one packed array of units for all records: list
//! elements, set buckets or map buckets. Sets and maps are open-addressed
//! hash tables; an empty bucket holds the all-ones value of its element
//! (set) or key (map), and iteration follows the buckets, as Java's does.

use std::fmt;
use std::iter::FusedIterator;
use std::sync::Arc;

use super::hash_key::Binding;
use super::{Key, Ordinal, OrdinalSet};
use crate::encoding::hash::hash_int;
use crate::packed::{PackedArray, width_mask};
use crate::schema::{FieldType, ListSchema, MapSchema, Schema, SetSchema};

/// One shard of a list, set or map type.
///
/// The loader has checked that the headers of every ordinal up to the
/// shard's max ordinal lie within `headers`, that their end pointers never
/// decrease and stay within `units`, and that the size of a set or map is
/// at most its number of buckets.
///
/// A header is `ptr_bits + size_bits` bits, and only each part is at most
/// 64 bits: the loader checks that the two fit in 64 bits in what it reads,
/// but a shard built by a delta or a reshard widens its pointers to hold
/// its unit count, and a reshard takes the widest pointer and size of the
/// old shards, so its headers may be wider. Read the pointer and the size
/// as two values ([`CollShard::end`], [`CollShard::size`]), never a header
/// as one.
#[derive(Debug)]
pub(crate) struct CollShard {
    /// The number of shard ordinals the shard has room for: its max
    /// ordinal plus one.
    pub(crate) records: u32,
    /// The width of an end pointer, the first part of a header.
    pub(crate) ptr_bits: u32,
    /// The width of a size, after the pointer (0 for lists).
    pub(crate) size_bits: u32,
    /// The width of a unit.
    pub(crate) unit_bits: u32,
    /// The width of the part of a unit that marks an empty bucket when all
    /// ones: 0 for lists, the whole unit for sets, the key for maps (never
    /// 0 for sets and maps: the loader refuses it).
    pub(crate) key_bits: u32,
    pub(crate) headers: PackedArray,
    pub(crate) units: PackedArray,
}

impl CollShard {
    fn header_bits(&self) -> u64 {
        u64::from(self.ptr_bits + self.size_bits)
    }

    /// The end unit of shard ordinal `o`.
    #[inline]
    pub(crate) fn end(&self, o: u32) -> u64 {
        self.headers
            .get(u64::from(o) * self.header_bits(), self.ptr_bits)
    }

    /// The units of shard ordinal `o`: its first unit and its unit count.
    #[inline]
    pub(crate) fn span(&self, o: u32) -> (u64, u64) {
        let end = self.end(o);
        let start = if o == 0 { 0 } else { self.end(o - 1) };
        (start, end.wrapping_sub(start))
    }

    /// The stored size of shard ordinal `o`.
    #[inline]
    pub(crate) fn size(&self, o: u32) -> u64 {
        let off = u64::from(o) * self.header_bits() + u64::from(self.ptr_bits);
        self.headers.get(off, self.size_bits)
    }
}

/// The shards and populated ordinals of a list, set or map type. A clone
/// shares the shards.
#[derive(Clone, Debug)]
pub(crate) struct CollState {
    /// A list, set or map schema, as the state's kind says.
    schema: Schema,
    shards: Box<[Arc<CollShard>]>,
    shard_mask: u32,
    shard_shift: u32,
    populated: OrdinalSet,
    max_ordinal: Option<Ordinal>,
}

impl CollState {
    /// Assembles a state from loaded and checked shards; `shards.len()` is
    /// a power of two.
    pub(crate) fn new(
        schema: Schema,
        shards: Box<[Arc<CollShard>]>,
        populated: OrdinalSet,
        max_ordinal: Option<Ordinal>,
    ) -> Self {
        debug_assert!(shards.len().is_power_of_two());
        CollState {
            schema,
            shard_mask: shards.len() as u32 - 1,
            shard_shift: shards.len().trailing_zeros(),
            shards,
            populated,
            max_ordinal,
        }
    }

    pub(crate) fn schema(&self) -> &Schema {
        &self.schema
    }

    pub(crate) fn populated(&self) -> &OrdinalSet {
        &self.populated
    }

    pub(crate) fn shards(&self) -> &[Arc<CollShard>] {
        &self.shards
    }

    pub(crate) fn shard_count(&self) -> u32 {
        self.shards.len() as u32
    }

    /// The units of a populated `ordinal`, and its shard; `None` when it is
    /// not populated.
    #[inline]
    fn locate(&self, ordinal: Ordinal) -> Option<(&CollShard, Units<'_>)> {
        if !self.populated.contains(ordinal) {
            return None;
        }
        Some(self.locate_any(ordinal))
    }

    /// The units of `ordinal`, which is populated, and its shard. The shard
    /// is always one of the state's, and the loader checked that every
    /// populated ordinal has its header.
    #[inline]
    fn locate_any(&self, ordinal: Ordinal) -> (&CollShard, Units<'_>) {
        let shard = &self.shards[(ordinal & self.shard_mask) as usize];
        let o = ordinal >> self.shard_shift;
        let (start, count) = shard.span(o);
        let units = Units {
            units: &shard.units,
            start: start * u64::from(shard.unit_bits),
            count,
            unit_bits: shard.unit_bits,
        };
        (shard, units)
    }

    fn debug(&self, kind: &str, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct(kind)
            .field("schema", &self.schema.to_string())
            .field("records", &self.populated.len())
            .field("shards", &self.shards.len())
            .finish()
    }
}

/// The units of one record: the part of a located record every kind has.
#[derive(Clone, Copy, Debug)]
struct Units<'a> {
    units: &'a PackedArray,
    /// The bit offset of the first unit.
    start: u64,
    count: u64,
    unit_bits: u32,
}

impl<'a> Units<'a> {
    /// The unit at `i`, which is below `count`, as `width` bits.
    #[inline]
    fn get(&self, i: u64, width: u32) -> u64 {
        self.units
            .get(self.start + i * u64::from(self.unit_bits), width)
    }
}

/// The records of a list type: Java's `HollowListTypeReadState`. Each
/// record is an ordered sequence of element ordinals, read through a
/// [`ListRecord`].
///
/// The state is immutable and `Send + Sync`.
pub struct ListState {
    coll: CollState,
}

impl ListState {
    pub(crate) fn new(coll: CollState) -> Self {
        debug_assert!(matches!(coll.schema, Schema::List(_)));
        ListState { coll }
    }

    pub(crate) fn coll(&self) -> &CollState {
        &self.coll
    }

    /// The type's schema.
    pub fn schema(&self) -> &ListSchema {
        match &self.coll.schema {
            Schema::List(schema) => schema,
            _ => unreachable!("a list state holds a list schema"),
        }
    }

    /// The ordinals that hold a record ([`TypeState::populated_ordinals`](super::TypeState::populated_ordinals)).
    pub fn populated_ordinals(&self) -> &OrdinalSet {
        &self.coll.populated
    }

    /// The highest ordinal the type has room for ([`TypeState::max_ordinal`](super::TypeState::max_ordinal)).
    pub fn max_ordinal(&self) -> Option<Ordinal> {
        self.coll.max_ordinal
    }

    /// The number of shards ([`TypeState::shard_count`](super::TypeState::shard_count)).
    pub fn shard_count(&self) -> u32 {
        self.coll.shard_count()
    }

    /// The list at `ordinal`, or `None` when `ordinal` holds no record. An
    /// empty list is a record: `Some` with no elements.
    #[inline]
    pub fn record(&self, ordinal: Ordinal) -> Option<ListRecord<'_>> {
        let (_, units) = self.coll.locate(ordinal)?;
        Some(ListRecord { units, ordinal })
    }

    /// Every list of the state, in ascending ordinal order.
    pub fn records(&self) -> impl ExactSizeIterator<Item = ListRecord<'_>> {
        self.populated_ordinals().iter().map(|ordinal| ListRecord {
            units: self.coll.locate_any(ordinal).1,
            ordinal,
        })
    }
}

impl fmt::Debug for ListState {
    /// A summary: the schema, the record count and the shard count.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.coll.debug("ListState", f)
    }
}

/// One list record (Java's `GenericHollowList` and generated `HollowList`):
/// a borrowed view, `Copy`, that locates the record once and then reads its
/// elements by index or in order.
#[derive(Clone, Copy)]
pub struct ListRecord<'a> {
    units: Units<'a>,
    ordinal: Ordinal,
}

impl<'a> ListRecord<'a> {
    /// The list's ordinal in its type.
    #[inline]
    pub fn ordinal(&self) -> Ordinal {
        self.ordinal
    }

    /// The number of elements (Java's `size`).
    #[inline]
    pub fn len(&self) -> usize {
        self.units.count as usize
    }

    /// Whether the list has no elements.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.units.count == 0
    }

    /// The element ordinal at `index` (Java's `getElementOrdinal`), or
    /// `None` when `index` is not below [`len`](ListRecord::len).
    #[inline]
    pub fn get(&self, index: usize) -> Option<Ordinal> {
        let i = index as u64;
        // Elements are at most 32 bits wide (checked at load).
        (i < self.units.count).then(|| self.units.get(i, self.units.unit_bits) as u32)
    }

    /// The element ordinals, in order.
    #[inline]
    pub fn iter(&self) -> ListIter<'a> {
        ListIter {
            units: self.units.units,
            off: self.units.start,
            remaining: self.units.count,
            unit_bits: self.units.unit_bits,
        }
    }
}

impl<'a> IntoIterator for ListRecord<'a> {
    type Item = Ordinal;
    type IntoIter = ListIter<'a>;

    fn into_iter(self) -> ListIter<'a> {
        self.iter()
    }
}

impl fmt::Debug for ListRecord<'_> {
    /// The ordinal and the element ordinals.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ListRecord")
            .field("ordinal", &self.ordinal)
            .field("elements", &DebugList(self.iter()))
            .finish()
    }
}

/// Prints the items of an iterator as a list.
struct DebugList<I>(I);

impl<I: Iterator + Clone> fmt::Debug for DebugList<I>
where
    I::Item: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.0.clone()).finish()
    }
}

/// The element ordinals of a list, in order, from either end. It allocates
/// nothing.
#[derive(Clone, Debug)]
pub struct ListIter<'a> {
    units: &'a PackedArray,
    /// The bit offset of the next element from the front.
    off: u64,
    remaining: u64,
    unit_bits: u32,
}

impl Iterator for ListIter<'_> {
    type Item = Ordinal;

    #[inline]
    fn next(&mut self) -> Option<Ordinal> {
        if self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        let v = self.units.get(self.off, self.unit_bits);
        self.off += u64::from(self.unit_bits);
        Some(v as u32)
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.remaining as usize;
        (n, Some(n))
    }
}

impl DoubleEndedIterator for ListIter<'_> {
    #[inline]
    fn next_back(&mut self) -> Option<Ordinal> {
        if self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        let off = self.off + self.remaining * u64::from(self.unit_bits);
        Some(self.units.get(off, self.unit_bits) as u32)
    }
}

impl ExactSizeIterator for ListIter<'_> {}

impl FusedIterator for ListIter<'_> {}

/// The records of a set type: Java's `HollowSetTypeReadState`. Each record
/// is a hash table of distinct element ordinals, read through a
/// [`SetRecord`].
///
/// A set type with a hash key places each element in the bucket its key
/// fields hash to; the state holds what it needs of the element type's
/// state (Java's `HollowPrimaryKeyValueDeriver`) to look elements up by key
/// ([`SetRecord::find`]) and by ordinal ([`SetRecord::contains`]).
///
/// The state is immutable and `Send + Sync`.
pub struct SetState {
    pub(super) coll: CollState,
    /// The hash key, bound by [`bind_hash_keys`](super::hash_key::bind_hash_keys).
    pub(super) binding: Binding,
}

impl SetState {
    /// A state of `coll`, whose hash key is not bound yet.
    pub(crate) fn new(coll: CollState) -> Self {
        debug_assert!(matches!(coll.schema, Schema::Set(_)));
        SetState {
            coll,
            binding: Binding::Pending,
        }
    }

    pub(crate) fn coll(&self) -> &CollState {
        &self.coll
    }

    /// The type's schema.
    pub fn schema(&self) -> &SetSchema {
        match &self.coll.schema {
            Schema::Set(schema) => schema,
            _ => unreachable!("a set state holds a set schema"),
        }
    }

    /// The ordinals that hold a record ([`TypeState::populated_ordinals`](super::TypeState::populated_ordinals)).
    pub fn populated_ordinals(&self) -> &OrdinalSet {
        &self.coll.populated
    }

    /// The highest ordinal the type has room for ([`TypeState::max_ordinal`](super::TypeState::max_ordinal)).
    pub fn max_ordinal(&self) -> Option<Ordinal> {
        self.coll.max_ordinal
    }

    /// The number of shards ([`TypeState::shard_count`](super::TypeState::shard_count)).
    pub fn shard_count(&self) -> u32 {
        self.coll.shard_count()
    }

    /// The types of the hash key's fields, in key order: the type of the
    /// field each key path ends at, or a reference for a path ending in `!`
    /// (Java's `getKeyDeriver().getFieldTypes()`).
    ///
    /// `None` when the type declares no hash key, or when the key cannot be
    /// bound to this state: a type on a key path is not in it (filtered
    /// out, or absent from the data model), where Java has no key deriver
    /// either, or a path does not resolve in it (a filter left out a field
    /// it reads), where Java's reader throws. [`SetRecord::find`] then
    /// finds nothing, and [`SetRecord::contains`] scans the set.
    pub fn hash_key_types(&self) -> Option<&[FieldType]> {
        self.binding.key().map(|key| key.types())
    }

    /// The set at `ordinal`, or `None` when `ordinal` holds no record.
    #[inline]
    pub fn record(&self, ordinal: Ordinal) -> Option<SetRecord<'_>> {
        let (shard, units) = self.coll.locate(ordinal)?;
        Some(self.set_record(ordinal, shard, units))
    }

    #[inline]
    fn set_record<'a>(
        &'a self,
        ordinal: Ordinal,
        shard: &CollShard,
        units: Units<'a>,
    ) -> SetRecord<'a> {
        SetRecord {
            state: self,
            units,
            size: shard.size(ordinal >> self.coll.shard_shift),
            ordinal,
        }
    }

    /// Every set of the state, in ascending ordinal order.
    pub fn records(&self) -> impl ExactSizeIterator<Item = SetRecord<'_>> {
        self.populated_ordinals().iter().map(|ordinal| {
            let (shard, units) = self.coll.locate_any(ordinal);
            self.set_record(ordinal, shard, units)
        })
    }
}

impl fmt::Debug for SetState {
    /// A summary: the schema, the record count and the shard count.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.coll.debug("SetState", f)
    }
}

/// One set record (Java's `GenericHollowSet` and generated `HollowSet`): a
/// borrowed view, `Copy`.
#[derive(Clone, Copy)]
pub struct SetRecord<'a> {
    state: &'a SetState,
    units: Units<'a>,
    /// The size the header records, at most the bucket count.
    size: u64,
    ordinal: Ordinal,
}

impl<'a> SetRecord<'a> {
    /// The set's ordinal in its type.
    #[inline]
    pub fn ordinal(&self) -> Ordinal {
        self.ordinal
    }

    /// The number of elements (Java's `size`).
    #[inline]
    pub fn len(&self) -> usize {
        self.size as usize
    }

    /// Whether the set has no elements.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The element ordinals in bucket order, the order Java iterates them
    /// in.
    #[inline]
    pub fn iter(&self) -> SetIter<'a> {
        SetIter {
            units: self.units.units,
            off: self.units.start,
            buckets: self.units.count,
            remaining: self.size as usize,
            unit_bits: self.units.unit_bits,
            empty: width_mask(self.units.unit_bits),
        }
    }

    /// Whether the set holds the record at `element` of the element type
    /// (Java's `contains`). The set is probed by the element's hash key, or
    /// by its ordinal for a type without one; when the declared key cannot
    /// be bound to the state ([`SetState::hash_key_types`] is `None`) the
    /// set is scanned.
    pub fn contains(&self, element: Ordinal) -> bool {
        let hash = match (self.state.binding.key(), self.state.schema().hash_key()) {
            (Some(key), _) => key.record_hash(element),
            (None, None) => hash_int(element as i32),
            (None, Some(_)) => return self.iter().any(|e| e == element),
        };
        self.probe(hash, |e| e == element).is_some()
    }

    /// Probes the set from the bucket `hash` selects for the first element
    /// `matches` accepts.
    #[inline]
    fn probe(&self, hash: i32, mut matches: impl FnMut(Ordinal) -> bool) -> Option<Ordinal> {
        let empty = width_mask(self.units.unit_bits);
        probe(&self.units, hash, |bucket| {
            let v = self.units.get(bucket, self.units.unit_bits);
            // Elements are at most 32 bits wide (checked at load).
            (v != empty).then(|| Some(v as u32).filter(|&e| matches(e)))
        })
    }

    /// The element whose hash key fields equal `key`, in key field order
    /// (Java's `findElement`), or `None`.
    ///
    /// The key is converted to the key fields' types as [`KeyValue`](super::KeyValue)
    /// describes, and the set probed from the bucket the key hashes to (with
    /// Java's `SetMapKeyHasher`, so that sets written by Java are found).
    /// It finds nothing, and never panics, when the type declares no hash
    /// key or it cannot be bound ([`SetState::hash_key_types`]), when the
    /// key has the wrong number of values or a value that does not convert,
    /// and when a value is [`Null`](super::KeyValue::Null) (Java throws).
    /// When several elements share a key, it returns the first in probe
    /// order.
    ///
    /// O(1) expected; no allocation for any key.
    pub fn find<K: Key>(&self, key: K) -> Option<Ordinal> {
        let hash_key = self.state.binding.key()?;
        let hash = hash_key.key_hash(&key)?;
        self.probe(hash, |e| hash_key.matches(&key, e))
    }
}

/// Probes the hash table of `units` from the bucket `hash` selects (Java's
/// `hash & (buckets - 1)`): `found` is asked about each bucket in turn until
/// it answers `None` (an empty bucket ends the search) or `Some(Some(_))`,
/// for at most as many buckets as there are, so that a table whose buckets
/// are all full (only in corrupt data) ends the search too. Java's tables
/// have a power of two of buckets; with any other count the probe still
/// stays among them.
#[inline]
fn probe<T>(
    units: &Units<'_>,
    hash: i32,
    mut found: impl FnMut(u64) -> Option<Option<T>>,
) -> Option<T> {
    let n = units.count;
    if n == 0 {
        return None;
    }
    let mask = n - 1;
    let mut bucket = u64::from(hash as u32) & mask;
    for _ in 0..n {
        if let Some(t) = found(bucket)? {
            return Some(t);
        }
        bucket = (bucket + 1) & mask;
    }
    None
}

impl<'a> IntoIterator for SetRecord<'a> {
    type Item = Ordinal;
    type IntoIter = SetIter<'a>;

    fn into_iter(self) -> SetIter<'a> {
        self.iter()
    }
}

impl fmt::Debug for SetRecord<'_> {
    /// The ordinal and the element ordinals in bucket order.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetRecord")
            .field("ordinal", &self.ordinal)
            .field("elements", &DebugList(self.iter()))
            .finish()
    }
}

/// The element ordinals of a set, in bucket order. It allocates nothing
/// and knows how many elements remain.
#[derive(Clone, Debug)]
pub struct SetIter<'a> {
    units: &'a PackedArray,
    /// The bit offset of the next bucket.
    off: u64,
    /// The buckets not yet visited.
    buckets: u64,
    /// The elements not yet returned, as the set's size says.
    remaining: usize,
    unit_bits: u32,
    /// The value of an empty bucket.
    empty: u64,
}

impl Iterator for SetIter<'_> {
    type Item = Ordinal;

    #[inline]
    fn next(&mut self) -> Option<Ordinal> {
        if self.remaining == 0 {
            return None;
        }
        while self.buckets > 0 {
            let v = self.units.get(self.off, self.unit_bits);
            self.off += u64::from(self.unit_bits);
            self.buckets -= 1;
            if v != self.empty {
                self.remaining -= 1;
                return Some(v as u32);
            }
        }
        // Fewer elements than the size says: only in corrupt data.
        self.remaining = 0;
        None
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl ExactSizeIterator for SetIter<'_> {}

impl FusedIterator for SetIter<'_> {}

/// The records of a map type: Java's `HollowMapTypeReadState`. Each record
/// is a hash table of key and value ordinals, read through a
/// [`MapRecord`]; keys are hashed by the type's hash key, as a set's
/// elements are (see [`SetState`]).
///
/// The state is immutable and `Send + Sync`.
pub struct MapState {
    pub(super) coll: CollState,
    /// The hash key, bound by [`bind_hash_keys`](super::hash_key::bind_hash_keys).
    pub(super) binding: Binding,
}

impl MapState {
    /// A state of `coll`, whose hash key is not bound yet.
    pub(crate) fn new(coll: CollState) -> Self {
        debug_assert!(matches!(coll.schema, Schema::Map(_)));
        MapState {
            coll,
            binding: Binding::Pending,
        }
    }

    pub(crate) fn coll(&self) -> &CollState {
        &self.coll
    }

    /// The type's schema.
    pub fn schema(&self) -> &MapSchema {
        match &self.coll.schema {
            Schema::Map(schema) => schema,
            _ => unreachable!("a map state holds a map schema"),
        }
    }

    /// The ordinals that hold a record ([`TypeState::populated_ordinals`](super::TypeState::populated_ordinals)).
    pub fn populated_ordinals(&self) -> &OrdinalSet {
        &self.coll.populated
    }

    /// The highest ordinal the type has room for ([`TypeState::max_ordinal`](super::TypeState::max_ordinal)).
    pub fn max_ordinal(&self) -> Option<Ordinal> {
        self.coll.max_ordinal
    }

    /// The number of shards ([`TypeState::shard_count`](super::TypeState::shard_count)).
    pub fn shard_count(&self) -> u32 {
        self.coll.shard_count()
    }

    /// The types of the hash key's fields (of the key type), as
    /// [`SetState::hash_key_types`] describes.
    pub fn hash_key_types(&self) -> Option<&[FieldType]> {
        self.binding.key().map(|key| key.types())
    }

    /// The map at `ordinal`, or `None` when `ordinal` holds no record.
    #[inline]
    pub fn record(&self, ordinal: Ordinal) -> Option<MapRecord<'_>> {
        let (shard, units) = self.coll.locate(ordinal)?;
        Some(self.map_record(ordinal, shard, units))
    }

    #[inline]
    fn map_record<'a>(
        &'a self,
        ordinal: Ordinal,
        shard: &CollShard,
        units: Units<'a>,
    ) -> MapRecord<'a> {
        MapRecord {
            state: self,
            units,
            size: shard.size(ordinal >> self.coll.shard_shift),
            key_bits: shard.key_bits,
            ordinal,
        }
    }

    /// Every map of the state, in ascending ordinal order.
    pub fn records(&self) -> impl ExactSizeIterator<Item = MapRecord<'_>> {
        self.populated_ordinals().iter().map(|ordinal| {
            let (shard, units) = self.coll.locate_any(ordinal);
            self.map_record(ordinal, shard, units)
        })
    }
}

impl fmt::Debug for MapState {
    /// A summary: the schema, the record count and the shard count.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.coll.debug("MapState", f)
    }
}

/// One map record (Java's `GenericHollowMap` and generated `HollowMap`): a
/// borrowed view, `Copy`. Entries are `(key ordinal, value ordinal)` pairs.
#[derive(Clone, Copy)]
pub struct MapRecord<'a> {
    state: &'a MapState,
    units: Units<'a>,
    /// The size the header records, at most the bucket count.
    size: u64,
    /// The width of the key, the first part of a bucket.
    key_bits: u32,
    ordinal: Ordinal,
}

impl<'a> MapRecord<'a> {
    /// The map's ordinal in its type.
    #[inline]
    pub fn ordinal(&self) -> Ordinal {
        self.ordinal
    }

    /// The number of entries (Java's `size`).
    #[inline]
    pub fn len(&self) -> usize {
        self.size as usize
    }

    /// Whether the map has no entries.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The entries, as `(key, value)` ordinals, in bucket order, the order
    /// Java iterates them in.
    #[inline]
    pub fn iter(&self) -> MapIter<'a> {
        MapIter {
            units: self.units.units,
            off: self.units.start,
            buckets: self.units.count,
            remaining: self.size as usize,
            unit_bits: self.units.unit_bits,
            key_bits: self.key_bits,
            empty: width_mask(self.key_bits),
        }
    }

    /// The value ordinal for the key record at `key` (Java's `get`), or
    /// `None`. The map is probed by the key record's hash key, or by its
    /// ordinal for a key type without one, and scanned when the declared
    /// key cannot be bound ([`MapState::hash_key_types`] is `None`).
    pub fn get(&self, key: Ordinal) -> Option<Ordinal> {
        let hash = match (self.state.binding.key(), self.state.schema().hash_key()) {
            (Some(hash_key), _) => hash_key.record_hash(key),
            (None, None) => hash_int(key as i32),
            (None, Some(_)) => return self.iter().find(|&(k, _)| k == key).map(|(_, v)| v),
        };
        self.probe(hash, |k| k == key).map(|(_, v)| v)
    }

    /// Probes the map from the bucket `hash` selects for the first entry
    /// whose key `matches` accepts.
    #[inline]
    fn probe(
        &self,
        hash: i32,
        mut matches: impl FnMut(Ordinal) -> bool,
    ) -> Option<(Ordinal, Ordinal)> {
        let empty = width_mask(self.key_bits);
        let value_bits = self.units.unit_bits - self.key_bits;
        probe(&self.units, hash, |bucket| {
            let k = self.units.get(bucket, self.key_bits);
            if k == empty {
                return None;
            }
            // Keys and values are at most 32 bits wide (checked at load).
            let k = k as u32;
            Some(matches(k).then(|| {
                let off = self.units.start
                    + bucket * u64::from(self.units.unit_bits)
                    + u64::from(self.key_bits);
                (k, self.units.units.get(off, value_bits) as u32)
            }))
        })
    }

    /// The entry whose key's hash key fields equal `key`, as `(key, value)`
    /// ordinals (Java's `findEntry`; `findKey` and `findValue` are its two
    /// halves). Keys convert, and the lookup finds nothing, as for
    /// [`SetRecord::find`].
    ///
    /// O(1) expected; no allocation for any key.
    pub fn find<K: Key>(&self, key: K) -> Option<(Ordinal, Ordinal)> {
        let hash_key = self.state.binding.key()?;
        let hash = hash_key.key_hash(&key)?;
        self.probe(hash, |k| hash_key.matches(&key, k))
    }
}

impl<'a> IntoIterator for MapRecord<'a> {
    type Item = (Ordinal, Ordinal);
    type IntoIter = MapIter<'a>;

    fn into_iter(self) -> MapIter<'a> {
        self.iter()
    }
}

impl fmt::Debug for MapRecord<'_> {
    /// The ordinal and the entries in bucket order.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MapRecord")
            .field("ordinal", &self.ordinal)
            .field("entries", &DebugList(self.iter()))
            .finish()
    }
}

/// The entries of a map, as `(key, value)` ordinals, in bucket order. It
/// allocates nothing and knows how many entries remain.
#[derive(Clone, Debug)]
pub struct MapIter<'a> {
    units: &'a PackedArray,
    /// The bit offset of the next bucket.
    off: u64,
    /// The buckets not yet visited.
    buckets: u64,
    /// The entries not yet returned, as the map's size says.
    remaining: usize,
    unit_bits: u32,
    key_bits: u32,
    /// The key of an empty bucket.
    empty: u64,
}

impl Iterator for MapIter<'_> {
    type Item = (Ordinal, Ordinal);

    #[inline]
    fn next(&mut self) -> Option<(Ordinal, Ordinal)> {
        if self.remaining == 0 {
            return None;
        }
        while self.buckets > 0 {
            let off = self.off;
            self.off += u64::from(self.unit_bits);
            self.buckets -= 1;
            let key = self.units.get(off, self.key_bits);
            if key != self.empty {
                self.remaining -= 1;
                let value = self.units.get(
                    off + u64::from(self.key_bits),
                    self.unit_bits - self.key_bits,
                );
                return Some((key as u32, value as u32));
            }
        }
        // Fewer entries than the size says: only in corrupt data.
        self.remaining = 0;
        None
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl ExactSizeIterator for MapIter<'_> {}

impl FusedIterator for MapIter<'_> {}
