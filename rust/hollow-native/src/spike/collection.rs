// SPDX-License-Identifier: Apache-2.0

//! The records of list, set and map types.
//!
//! The three kinds share one layout ([`CollShard`]): per shard ordinal a
//! header holding where the record's units end (and, for sets and maps,
//! its size), and one array of units for all records: list elements, set
//! buckets or map buckets. Sets and maps are open-addressed hash tables;
//! an empty bucket holds the all-ones value of its element (set) or key
//! (map), and iteration follows the buckets, as Java's does.

use std::iter::FusedIterator;

use super::populated::Populated;
use crate::packed::{PackedArray, width_mask};
use crate::schema::{ListSchema, MapSchema, SetSchema};

/// One shard of a list, set or map type.
///
/// The loader has checked that the headers of every ordinal up to the
/// shard's max ordinal lie within `headers`, and that their end pointers
/// never decrease and stay within `units`.
#[derive(Debug)]
pub(crate) struct CollShard {
    /// The width of an end pointer, the first part of a header.
    pub(crate) ptr_bits: u32,
    /// The width of a size, after the pointer (0 for lists).
    pub(crate) size_bits: u32,
    /// The width of a unit.
    pub(crate) unit_bits: u32,
    /// The width of the part of a unit that marks an empty bucket when all
    /// ones: 0 for lists, the whole unit for sets, the key for maps.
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
    fn span(&self, o: u32) -> (u64, u64) {
        let end = self.end(o);
        let start = if o == 0 { 0 } else { self.end(o - 1) };
        (start, end - start)
    }

    /// The stored size of shard ordinal `o`.
    #[inline]
    fn size(&self, o: u32) -> u64 {
        let off = u64::from(o) * self.header_bits() + u64::from(self.ptr_bits);
        self.headers.get(off, self.size_bits)
    }
}

/// The shards and populated ordinals of a list, set or map type.
#[derive(Debug)]
pub(crate) struct CollState {
    shards: Box<[CollShard]>,
    shard_mask: u32,
    shard_shift: u32,
    populated: Populated,
}

impl CollState {
    /// Assembles a state from loaded and checked shards; `shards.len()` is
    /// a power of two.
    pub(crate) fn new(shards: Box<[CollShard]>, populated: Populated) -> Self {
        debug_assert!(shards.len().is_power_of_two());
        CollState {
            shard_mask: shards.len() as u32 - 1,
            shard_shift: shards.len().trailing_zeros(),
            shards,
            populated,
        }
    }

    /// The shard of a populated ordinal and its ordinal in the shard.
    #[inline]
    fn locate(&self, ordinal: u32) -> Option<(&CollShard, u32)> {
        if !self.populated.contains(ordinal) {
            return None;
        }
        #[cfg(any(spike_get = "unchecked", spike_get = "bytes56u"))]
        #[allow(unsafe_code)]
        // SAFETY: measurement only; the mask is below the shard count.
        let shard = unsafe {
            self.shards
                .get_unchecked((ordinal & self.shard_mask) as usize)
        };
        #[cfg(not(any(spike_get = "unchecked", spike_get = "bytes56u")))]
        let shard = &self.shards[(ordinal & self.shard_mask) as usize];
        Some((shard, ordinal >> self.shard_shift))
    }
}

/// The units of one record, the part of a located record every kind has.
#[derive(Clone, Copy, Debug)]
struct Units<'a> {
    units: &'a PackedArray,
    /// The bit offset of the first unit.
    start: u64,
    count: u64,
    unit_bits: u32,
}

impl<'a> Units<'a> {
    fn of(shard: &'a CollShard, o: u32) -> Self {
        let (start, count) = shard.span(o);
        Units {
            units: &shard.units,
            start: start * u64::from(shard.unit_bits),
            count,
            unit_bits: shard.unit_bits,
        }
    }

    /// The unit at `i`, which is below `count`.
    #[inline]
    fn get(&self, i: u64, width: u32) -> u64 {
        self.units
            .get(self.start + i * u64::from(self.unit_bits), width)
    }

    fn cursor(&self) -> Cursor<'a> {
        Cursor {
            units: self.units,
            off: self.start,
            remaining: self.count,
            unit_bits: self.unit_bits,
        }
    }
}

/// Walks the units of a record: the state every iterator here keeps.
#[derive(Clone, Debug)]
struct Cursor<'a> {
    units: &'a PackedArray,
    off: u64,
    remaining: u64,
    unit_bits: u32,
}

impl Cursor<'_> {
    /// The bit offset of the next unit, if any, and moves past it.
    #[inline]
    fn advance(&mut self) -> Option<u64> {
        if self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        let off = self.off;
        self.off += u64::from(self.unit_bits);
        Some(off)
    }
}

/// The records of a list type.
#[derive(Debug)]
pub struct ListState {
    schema: ListSchema,
    coll: CollState,
}

impl ListState {
    pub(crate) fn new(schema: ListSchema, coll: CollState) -> Self {
        ListState { schema, coll }
    }

    /// The type's schema.
    pub fn schema(&self) -> &ListSchema {
        &self.schema
    }

    /// The ordinals that hold a record.
    pub fn populated(&self) -> &Populated {
        &self.coll.populated
    }

    /// The number of shards.
    pub fn shard_count(&self) -> usize {
        self.coll.shards.len()
    }

    /// The list of `ordinal`, or `None` when it is not populated.
    #[inline]
    pub fn record(&self, ordinal: u32) -> Option<ListRef<'_>> {
        let (shard, o) = self.coll.locate(ordinal)?;
        Some(ListRef {
            units: Units::of(shard, o),
        })
    }
}

/// A populated list: its element ordinals in order.
#[derive(Clone, Copy, Debug)]
pub struct ListRef<'a> {
    units: Units<'a>,
}

impl<'a> ListRef<'a> {
    /// The number of elements.
    #[inline]
    pub fn len(&self) -> usize {
        self.units.count as usize
    }

    /// Reports whether the list has no element.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.units.count == 0
    }

    /// The element at `index`, or `None` beyond the end.
    #[inline]
    pub fn get(&self, index: usize) -> Option<u32> {
        let i = index as u64;
        // Elements are at most 32 bits wide (checked at load).
        (i < self.units.count).then(|| self.units.get(i, self.units.unit_bits) as u32)
    }

    /// The elements in order.
    #[inline]
    pub fn iter(&self) -> ListElements<'a> {
        ListElements {
            cursor: self.units.cursor(),
        }
    }
}

impl<'a> IntoIterator for ListRef<'a> {
    type Item = u32;
    type IntoIter = ListElements<'a>;

    fn into_iter(self) -> ListElements<'a> {
        self.iter()
    }
}

/// The element ordinals of a list, from [`ListRef::iter`].
#[derive(Clone, Debug)]
pub struct ListElements<'a> {
    cursor: Cursor<'a>,
}

impl Iterator for ListElements<'_> {
    type Item = u32;

    #[inline]
    fn next(&mut self) -> Option<u32> {
        let off = self.cursor.advance()?;
        Some(self.cursor.units.get(off, self.cursor.unit_bits) as u32)
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.cursor.remaining as usize;
        (n, Some(n))
    }
}

impl ExactSizeIterator for ListElements<'_> {}
impl FusedIterator for ListElements<'_> {}

/// The records of a set type.
#[derive(Debug)]
pub struct SetState {
    schema: SetSchema,
    coll: CollState,
}

impl SetState {
    pub(crate) fn new(schema: SetSchema, coll: CollState) -> Self {
        SetState { schema, coll }
    }

    /// The type's schema.
    pub fn schema(&self) -> &SetSchema {
        &self.schema
    }

    /// The ordinals that hold a record.
    pub fn populated(&self) -> &Populated {
        &self.coll.populated
    }

    /// The number of shards.
    pub fn shard_count(&self) -> usize {
        self.coll.shards.len()
    }

    /// The set of `ordinal`, or `None` when it is not populated.
    #[inline]
    pub fn record(&self, ordinal: u32) -> Option<SetRef<'_>> {
        let (shard, o) = self.coll.locate(ordinal)?;
        Some(SetRef {
            units: Units::of(shard, o),
            size: shard.size(o),
        })
    }
}

/// A populated set: a hash table of element ordinals.
#[derive(Clone, Copy, Debug)]
pub struct SetRef<'a> {
    units: Units<'a>,
    size: u64,
}

impl<'a> SetRef<'a> {
    /// The number of elements, as the set's header records it.
    #[inline]
    pub fn len(&self) -> usize {
        self.size as usize
    }

    /// Reports whether the set has no element.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.size == 0
    }

    /// The number of buckets of the set's hash table.
    #[inline]
    pub fn bucket_count(&self) -> usize {
        self.units.count as usize
    }

    /// The element in bucket `index`, or `None` for an empty bucket or
    /// beyond the last.
    #[inline]
    pub fn bucket(&self, index: usize) -> Option<u32> {
        let i = index as u64;
        if i >= self.units.count {
            return None;
        }
        let bits = self.units.unit_bits;
        let v = self.units.get(i, bits);
        (v != width_mask(bits)).then_some(v as u32)
    }

    /// The elements in bucket order, which is Java's iteration order.
    #[inline]
    pub fn iter(&self) -> SetElements<'a> {
        SetElements {
            cursor: self.units.cursor(),
            empty: width_mask(self.units.unit_bits),
        }
    }
}

impl<'a> IntoIterator for SetRef<'a> {
    type Item = u32;
    type IntoIter = SetElements<'a>;

    fn into_iter(self) -> SetElements<'a> {
        self.iter()
    }
}

/// The element ordinals of a set in bucket order, from [`SetRef::iter`].
#[derive(Clone, Debug)]
pub struct SetElements<'a> {
    cursor: Cursor<'a>,
    empty: u64,
}

impl Iterator for SetElements<'_> {
    type Item = u32;

    #[inline]
    fn next(&mut self) -> Option<u32> {
        loop {
            let off = self.cursor.advance()?;
            let v = self.cursor.units.get(off, self.cursor.unit_bits);
            if v != self.empty {
                return Some(v as u32);
            }
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.cursor.remaining as usize))
    }
}

impl FusedIterator for SetElements<'_> {}

/// The records of a map type.
#[derive(Debug)]
pub struct MapState {
    schema: MapSchema,
    coll: CollState,
}

impl MapState {
    pub(crate) fn new(schema: MapSchema, coll: CollState) -> Self {
        MapState { schema, coll }
    }

    /// The type's schema.
    pub fn schema(&self) -> &MapSchema {
        &self.schema
    }

    /// The ordinals that hold a record.
    pub fn populated(&self) -> &Populated {
        &self.coll.populated
    }

    /// The number of shards.
    pub fn shard_count(&self) -> usize {
        self.coll.shards.len()
    }

    /// The map of `ordinal`, or `None` when it is not populated.
    #[inline]
    pub fn record(&self, ordinal: u32) -> Option<MapRef<'_>> {
        let (shard, o) = self.coll.locate(ordinal)?;
        Some(MapRef {
            units: Units::of(shard, o),
            size: shard.size(o),
            key_bits: shard.key_bits,
        })
    }
}

/// A populated map: a hash table of key and value ordinals.
#[derive(Clone, Copy, Debug)]
pub struct MapRef<'a> {
    units: Units<'a>,
    size: u64,
    key_bits: u32,
}

impl<'a> MapRef<'a> {
    /// The number of entries, as the map's header records it.
    #[inline]
    pub fn len(&self) -> usize {
        self.size as usize
    }

    /// Reports whether the map has no entry.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.size == 0
    }

    /// The number of buckets of the map's hash table.
    #[inline]
    pub fn bucket_count(&self) -> usize {
        self.units.count as usize
    }

    /// The key and value ordinals in bucket `index`, or `None` for an empty
    /// bucket or beyond the last.
    #[inline]
    pub fn bucket(&self, index: usize) -> Option<(u32, u32)> {
        let i = index as u64;
        if i >= self.units.count {
            return None;
        }
        self.iter_from(self.units.start + i * u64::from(self.units.unit_bits), 1)
            .next()
    }

    /// The entries in bucket order, which is Java's iteration order.
    #[inline]
    pub fn iter(&self) -> MapEntries<'a> {
        self.iter_from(self.units.start, self.units.count)
    }

    fn iter_from(&self, off: u64, count: u64) -> MapEntries<'a> {
        MapEntries {
            cursor: Cursor {
                off,
                remaining: count,
                ..self.units.cursor()
            },
            key_bits: self.key_bits,
            value_bits: self.units.unit_bits - self.key_bits,
            empty: width_mask(self.key_bits),
        }
    }
}

impl<'a> IntoIterator for MapRef<'a> {
    type Item = (u32, u32);
    type IntoIter = MapEntries<'a>;

    fn into_iter(self) -> MapEntries<'a> {
        self.iter()
    }
}

/// The key and value ordinals of a map's entries in bucket order, from
/// [`MapRef::iter`].
#[derive(Clone, Debug)]
pub struct MapEntries<'a> {
    cursor: Cursor<'a>,
    key_bits: u32,
    value_bits: u32,
    empty: u64,
}

impl Iterator for MapEntries<'_> {
    type Item = (u32, u32);

    #[inline]
    fn next(&mut self) -> Option<(u32, u32)> {
        loop {
            let off = self.cursor.advance()?;
            let key = self.cursor.units.get(off, self.key_bits);
            if key != self.empty {
                let value = self
                    .cursor
                    .units
                    .get(off + u64::from(self.key_bits), self.value_bits);
                return Some((key as u32, value as u32));
            }
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.cursor.remaining as usize))
    }
}

impl FusedIterator for MapEntries<'_> {}
