// SPDX-License-Identifier: Apache-2.0

//! Reading a snapshot into a [`ReadState`] (Java's
//! `HollowBlobReader.readSnapshot`).
//!
//! A snapshot is its header, then the number of type states, then each
//! type: its schema, its shard count, and per shard the max ordinal and the
//! packed data; a type ends with its populated ordinals.
//!
//! Everything a later read relies on is checked here, once: widths, shard
//! counts, that the fixed-length data holds every record, that offsets and
//! pointers never decrease and stay within their data, that a set or map
//! holds no more elements than buckets, and that every populated ordinal
//! has a record (the checks of Go's `read/load.go`, `input.go` and
//! `populated.go`). Corrupt or truncated data is a [`DecodeError`], never a
//! panic, and no memory is allocated ahead of the data for a length read
//! from the blob beyond [`EAGER_ALLOC_LIMIT`].
//!
//! A [`TypeFilter`](super::TypeFilter) is applied as the data streams by:
//! the types it excludes are skipped without being stored, and the fields
//! it excludes from a kept object type are dropped from its records.

use std::collections::HashSet;
use std::io::Read;
use std::sync::Arc;

use super::collection::{CollShard, CollState, ListState, MapState, SetState};
use super::filter::Resolved;
use super::object::{FieldKind, FieldLayout, ObjectShard, ObjectState};
use super::ordinals::{self, OrdinalSet};
use super::{Ordinal, ReadOptions, ReadState, TypeState};
use crate::blob::{BlobHeader, DecodeError};
use crate::encoding::{BlobInput, EAGER_ALLOC_LIMIT};
use crate::packed::{PackedArray, PackedArrayMut};
use crate::schema::{ObjectSchema, Schema, SchemaKind};

/// The widest fixed-length field and collection pointer or size.
pub(super) const MAX_FIELD_BITS: u32 = 64;
/// The widest list element, set element, map key or map value: ordinals
/// are 31-bit.
const MAX_ELEMENT_BITS: u32 = 32;
/// The most entries reserved ahead of the data for a count read from it.
pub(super) const EAGER_ENTRIES: usize = 1024;

/// Reads a snapshot blob with `options`.
pub(crate) fn read_snapshot<R: Read>(
    reader: R,
    options: &ReadOptions,
) -> Result<ReadState, DecodeError> {
    let mut input = BlobInput::new(reader);
    let header = BlobHeader::decode(&mut input)?;
    let filter = options.type_filter().resolve(&header.schemas);
    let limit = options.ordinal_limit(&header.tags);
    let count = input.read_count("negative type count")?;
    let mut types = Vec::with_capacity(count.min(EAGER_ENTRIES));
    let mut names = HashSet::with_capacity(count.min(EAGER_ENTRIES));
    let mut filtered = false;
    for _ in 0..count {
        let schema = Schema::decode(&mut input)?;
        if !names.insert(schema.name().to_owned()) {
            return Err(DecodeError::Corrupt("a type appears twice"));
        }
        let shards =
            read_shard_count(&mut input).map_err(|err| err.in_type(schema.name(), None))?;
        if filter
            .as_ref()
            .is_some_and(|f| !f.includes_type(schema.name()))
        {
            filtered = true;
            skip_type(&mut input, &schema, shards, Blob::Snapshot)
                .map_err(|err| err.in_type(schema.name(), None))?;
        } else {
            let (state, dropped) = read_type(&mut input, schema, shards, filter.as_ref(), limit)?;
            filtered |= dropped;
            types.push(state);
        }
    }
    types.sort_unstable_by(|a, b| a.name().cmp(b.name()));
    super::bind_hash_keys(&mut types);
    Ok(ReadState::new(
        header,
        types.into_boxed_slice(),
        options.clone(),
        filtered,
    ))
}

/// Reads a type's shard count, a power of two.
pub(super) fn read_shard_count<R: Read>(input: &mut BlobInput<R>) -> Result<usize, DecodeError> {
    // Written before sharding existed: always one shard.
    if input.read_vint()? == 0 {
        return Ok(1);
    }
    let skip = input.read_count("negative forward-compatibility byte count")?;
    input.skip(skip as u64)?;
    let n = input.read_vint()?;
    match usize::try_from(n) {
        Ok(n) if n.is_power_of_two() => Ok(n),
        _ => Err(DecodeError::Corrupt("shard count is not a power of two")),
    }
}

/// Reads a max ordinal: `None` (-1) for no record.
pub(super) fn read_max_ordinal<R: Read>(
    input: &mut BlobInput<R>,
) -> Result<Option<Ordinal>, DecodeError> {
    match input.read_vint()? {
        -1 => Ok(None),
        n => u32::try_from(n)
            .map(Some)
            .map_err(|_| DecodeError::Corrupt("max ordinal below -1")),
    }
}

/// Checks the max ordinal `max` of a type, or of the shard `shard` of
/// `shard_count`, against the reader's `limit` on the type's max ordinal.
pub(super) fn check_ordinal_limit(
    max: Option<Ordinal>,
    shard: usize,
    shard_count: usize,
    limit: u32,
) -> Result<(), DecodeError> {
    let Some(max) = max else {
        return Ok(());
    };
    // The type's ordinal of the shard's last record: at most 2^31 - 1
    // shifted, which fits in a u64.
    let global = u64::from(max) << shard_count.trailing_zeros() | shard as u64;
    if global > u64::from(limit) {
        return Err(DecodeError::MaxOrdinalLimit {
            max_ordinal: u32::try_from(global).unwrap_or(u32::MAX),
            limit,
        });
    }
    Ok(())
}

/// The number of records up to `max_ordinal`: at most 2^31.
pub(super) fn record_count(max_ordinal: Option<Ordinal>) -> u32 {
    max_ordinal.map_or(0, |m| m + 1)
}

/// Reads a width in bits, at most `limit`.
pub(super) fn read_width<R: Read>(
    input: &mut BlobInput<R>,
    limit: u32,
) -> Result<u32, DecodeError> {
    match u32::try_from(input.read_vint()?) {
        Ok(w) if w <= limit => Ok(w),
        _ => Err(DecodeError::Corrupt("bit width out of range")),
    }
}

/// Reads a non-negative varint `long`.
pub(super) fn read_length<R: Read>(input: &mut BlobInput<R>) -> Result<u64, DecodeError> {
    u64::try_from(input.read_vlong()?).map_err(|_| DecodeError::Corrupt("negative length"))
}

/// Reads the shards and populated ordinals of one type; the flag is set
/// when the filter dropped fields of it.
///
/// Errors name the type, and the shard when the failure is in a shard's
/// data; the context is built only on failure.
fn read_type<R: Read>(
    input: &mut BlobInput<R>,
    schema: Schema,
    shard_count: usize,
    filter: Option<&Resolved>,
    limit: u32,
) -> Result<(TypeState, bool), DecodeError> {
    let in_type = |shard: Option<usize>| {
        let name = schema.name();
        move |err: DecodeError| err.in_type(name, shard.map(|s| s as u32))
    };
    let type_max = if shard_count > 1 {
        let max = read_max_ordinal(input).map_err(in_type(None))?;
        check_ordinal_limit(max, 0, 1, limit).map_err(in_type(None))?;
        Some(max)
    } else {
        None
    };
    let read_shard_max = |input: &mut BlobInput<R>, i: usize| {
        let max = read_max_ordinal(input)?;
        check_ordinal_limit(max, i, shard_count, limit)?;
        Ok::<_, DecodeError>(max)
    };
    // Shards are added as their data arrives: the count is unchecked.
    let mut shard_max = Vec::with_capacity(shard_count.min(EAGER_ENTRIES));
    let mut dropped = false;
    let state = match &schema {
        Schema::Object(object) => {
            let kept = kept_fields(object, filter);
            dropped = kept.is_some();
            let target = filtered_schema(object, kept.as_deref()).map_err(in_type(None))?;
            let mut shards = Vec::with_capacity(shard_count.min(EAGER_ENTRIES));
            for i in 0..shard_count {
                let max = read_shard_max(input, i).map_err(in_type(Some(i)))?;
                let shard = read_object_shard(input, object, max, kept.as_deref())
                    .map_err(in_type(Some(i)))?;
                shard_max.push(max);
                shards.push(Arc::new(shard));
            }
            let (populated, max) =
                read_populated(input, type_max, &shard_max).map_err(in_type(None))?;
            TypeState::Object(Arc::new(ObjectState::new(
                target,
                shards.into(),
                populated,
                max,
            )))
        }
        _ => {
            let mut shards = Vec::with_capacity(shard_count.min(EAGER_ENTRIES));
            for i in 0..shard_count {
                let max = read_shard_max(input, i).map_err(in_type(Some(i)))?;
                let shard = read_coll_shard(input, &schema, max).map_err(in_type(Some(i)))?;
                shard_max.push(max);
                shards.push(Arc::new(shard));
            }
            let (populated, max) =
                read_populated(input, type_max, &shard_max).map_err(in_type(None))?;
            let kind = schema.kind();
            let coll = CollState::new(schema, shards.into(), populated, max);
            match kind {
                SchemaKind::List => TypeState::List(Arc::new(ListState::new(coll))),
                SchemaKind::Set => TypeState::Set(Arc::new(SetState::new(coll))),
                SchemaKind::Map => TypeState::Map(Arc::new(MapState::new(coll))),
                SchemaKind::Object => unreachable!("handled above"),
            }
        }
    };
    Ok((state, dropped))
}

/// Which fields of an object type the filter keeps, in schema order, or
/// `None` when it keeps them all.
fn kept_fields(schema: &ObjectSchema, filter: Option<&Resolved>) -> Option<Vec<bool>> {
    let filter = filter?;
    let kept: Vec<bool> = schema
        .fields()
        .iter()
        .map(|f| filter.includes_field(schema.name(), f.name()))
        .collect();
    (!kept.iter().all(|&k| k)).then_some(kept)
}

/// The schema of the state: the blob's, without the fields `kept` drops.
/// The primary key stays, as in Java and Go.
fn filtered_schema(
    schema: &ObjectSchema,
    kept: Option<&[bool]>,
) -> Result<ObjectSchema, DecodeError> {
    let Some(kept) = kept else {
        return Ok(schema.clone());
    };
    let fields = schema
        .fields()
        .iter()
        .zip(kept)
        .filter(|(_, k)| **k)
        .map(|(f, _)| f.clone())
        .collect();
    let key: Vec<&str> = schema
        .primary_key()
        .unwrap_or_default()
        .iter()
        .map(String::as_str)
        .collect();
    // A subset of a valid schema's fields is valid.
    ObjectSchema::new(schema.name(), fields, &key).map_err(DecodeError::InvalidSchema)
}

/// Reads one object shard, whose max ordinal is `max`, keeping the
/// fields `kept` keeps (all when `None`).
fn read_object_shard<R: Read>(
    input: &mut BlobInput<R>,
    schema: &ObjectSchema,
    max: Option<Ordinal>,
    kept: Option<&[bool]>,
) -> Result<ObjectShard, DecodeError> {
    let records = u64::from(record_count(max));
    let fields = schema.fields();
    let mut widths = Vec::with_capacity(fields.len());
    for _ in fields {
        widths.push(read_width(input, MAX_FIELD_BITS)?);
    }
    let blob_bits: u64 = widths.iter().map(|&w| u64::from(w)).sum();
    let fixed = PackedArray::read_from(input)?;
    // At most 2^31 records of at most 64 * 2^15 bits: no overflow.
    if records * blob_bits > fixed.bit_len() {
        return Err(DecodeError::Corrupt(
            "fixed-length data shorter than its records",
        ));
    }
    let is_kept = |i: usize| kept.is_none_or(|k| k[i]);
    let mut layouts = Vec::with_capacity(fields.len());
    let mut var_data = Vec::with_capacity(fields.len());
    let mut bits_per_record = 0u64;
    for (i, (field, &width)) in fields.iter().zip(&widths).enumerate() {
        let kind = FieldKind::of(field.field_type());
        let n = read_length(input)?;
        if !is_kept(i) {
            input.skip(n)?;
            continue;
        }
        layouts.push(FieldLayout::new(kind, bits_per_record, width));
        bits_per_record += u64::from(width);
        if kind.is_var() {
            let n = usize::try_from(n)
                .map_err(|_| DecodeError::Corrupt("variable-length data too large"))?;
            var_data.push(input.read_bytes(n)?.into_boxed_slice());
        } else {
            // Java writes no bytes for these; it accepts and drops them.
            input.skip(n)?;
            var_data.push(Box::default());
        }
    }
    let fixed = match kept {
        Some(kept) => drop_fields(&fixed, &widths, kept, records, bits_per_record),
        None => fixed,
    };
    let shard = ObjectShard {
        records: record_count(max),
        bits_per_record,
        fields: layouts.into(),
        fixed,
        var_data: var_data.into(),
    };
    check_var_offsets(&shard, records)?;
    Ok(shard)
}

/// Rewrites the fixed-length records keeping only the fields `kept` keeps,
/// as Java does when a filter excludes fields: the kept fields of each
/// record, in order, `kept_bits` per record.
fn drop_fields(
    fixed: &PackedArray,
    widths: &[u32],
    kept: &[bool],
    records: u64,
    kept_bits: u64,
) -> PackedArray {
    // Runs of adjacent kept fields: (offset in the blob's record, bits).
    let mut runs: Vec<(u64, u64)> = Vec::new();
    let mut offset = 0;
    let mut previous_kept = false;
    for (&width, &k) in widths.iter().zip(kept) {
        let width = u64::from(width);
        match runs.last_mut() {
            Some(run) if k && previous_kept => run.1 += width,
            _ if k => runs.push((offset, width)),
            _ => {}
        }
        previous_kept = k;
        offset += width;
    }
    let blob_bits = offset;
    let mut out = PackedArrayMut::new(records * kept_bits);
    if kept_bits == 0 {
        // Nothing to copy, however many records there are.
        return out.freeze();
    }
    let mut dst = 0;
    for r in 0..records {
        for &(off, bits) in &runs {
            out.copy_bits(fixed, r * blob_bits + off, dst, bits);
            dst += bits;
        }
    }
    out.freeze()
}

/// Checks that the end offsets of every variable-length field never
/// decrease and stay within the field's bytes, which the reads rely on.
fn check_var_offsets(shard: &ObjectShard, records: u64) -> Result<(), DecodeError> {
    for (layout, data) in shard.fields.iter().zip(&shard.var_data) {
        check_var_ends(&shard.fixed, shard.bits_per_record, layout, data, records)?;
    }
    Ok(())
}

/// Checks the end offsets of one field of `records` records of
/// `bits_per_record` bits in `fixed`, when it is a variable-length field
/// whose bytes are `data`: they never decrease and stay within the bytes.
pub(super) fn check_var_ends(
    fixed: &PackedArray,
    bits_per_record: u64,
    layout: &FieldLayout,
    data: &[u8],
    records: u64,
) -> Result<(), DecodeError> {
    // A field of width 0 ends every value at 0, which is always valid;
    // skipping it also keeps this loop bounded by the data when records are
    // 0 bits wide, where a max ordinal costs no data.
    if !layout.kind.is_var() || layout.width == 0 {
        return Ok(());
    }
    let limit = data.len() as u64;
    let mut prev = 0;
    let mut off = layout.offset;
    for _ in 0..records {
        let end = fixed.get(off, layout.width) & !layout.null_bit;
        if end < prev || end > limit {
            return Err(DecodeError::Corrupt(
                "variable-length offsets out of order or beyond the data",
            ));
        }
        prev = end;
        off += bits_per_record;
    }
    Ok(())
}

/// The widths of a collection shard's header and units.
pub(super) struct CollWidths {
    pub(super) ptr_bits: u32,
    pub(super) size_bits: u32,
    pub(super) unit_bits: u32,
    pub(super) key_bits: u32,
}

/// Reads the widths of a list, set or map shard.
pub(super) fn read_coll_widths<R: Read>(
    input: &mut BlobInput<R>,
    schema: &Schema,
) -> Result<CollWidths, DecodeError> {
    let ptr_bits = read_width(input, MAX_FIELD_BITS)?;
    let (size_bits, unit_bits, key_bits) = match schema {
        Schema::List(_) => (0, read_width(input, MAX_ELEMENT_BITS)?, 0),
        Schema::Set(_) => {
            let size = read_width(input, MAX_FIELD_BITS)?;
            let element = read_width(input, MAX_ELEMENT_BITS)?;
            (size, element, element)
        }
        Schema::Map(_) => {
            let size = read_width(input, MAX_FIELD_BITS)?;
            let key = read_width(input, MAX_ELEMENT_BITS)?;
            let value = read_width(input, MAX_ELEMENT_BITS)?;
            (size, key + value, key)
        }
        Schema::Object(_) => unreachable!("objects are read by read_object_shard"),
    };
    // A set element or map key of 0 bits has no all-ones value to mark an
    // empty bucket apart from an element, and the delta path tells a list
    // (key width 0) from a set or map by it. Java's writers never write it:
    // their widths are `64 - numberOfLeadingZeros(maxOrdinal + 1)`, at least
    // 1, even for a type without records.
    if !matches!(schema, Schema::List(_)) && key_bits == 0 {
        return Err(DecodeError::Corrupt("a set element or map key width of 0"));
    }
    if ptr_bits + size_bits > 64 {
        return Err(DecodeError::Corrupt("collection header wider than 64 bits"));
    }
    Ok(CollWidths {
        ptr_bits,
        size_bits,
        unit_bits,
        key_bits,
    })
}

/// Reads one list, set or map shard, whose max ordinal is `max`.
fn read_coll_shard<R: Read>(
    input: &mut BlobInput<R>,
    schema: &Schema,
    max: Option<Ordinal>,
) -> Result<CollShard, DecodeError> {
    let records = u64::from(record_count(max));
    let w = read_coll_widths(input, schema)?;
    let total_units = read_length(input)?;
    let shard = CollShard {
        records: record_count(max),
        ptr_bits: w.ptr_bits,
        size_bits: w.size_bits,
        unit_bits: w.unit_bits,
        key_bits: w.key_bits,
        headers: PackedArray::read_from(input)?,
        units: PackedArray::read_from(input)?,
    };
    let header_bits = u64::from(w.ptr_bits + w.size_bits);
    if records * header_bits > shard.headers.bit_len() {
        return Err(DecodeError::Corrupt(
            "collection headers shorter than their records",
        ));
    }
    // Headers of 0 bits hold only empty records, valid however many there
    // are: their count costs no data, so it must not cost a loop either.
    if header_bits == 0 {
        return Ok(shard);
    }
    // The pointers must not decrease and must stay within the units; the
    // declared total describes this shard's data.
    let mut limit = shard.units.bit_len();
    if w.unit_bits > 0 {
        limit /= u64::from(w.unit_bits);
    }
    let limit = limit.min(total_units);
    let mut prev = 0;
    for o in 0..records {
        // records is at most 2^31.
        let end = shard.end(o as u32);
        if end < prev || end > limit {
            return Err(DecodeError::Corrupt(
                "collection pointers out of order or beyond the data",
            ));
        }
        // A set or map holds at most one element per bucket.
        if w.size_bits > 0 && shard.size(o as u32) > end - prev {
            return Err(DecodeError::Corrupt(
                "a set or map holds more elements than buckets",
            ));
        }
        prev = end;
    }
    Ok(shard)
}

/// Reads the populated ordinals that end a type's snapshot: a 4-byte word
/// count, then the words. Bits above the type's max ordinal are cleared;
/// every bit left must have a record in its shard. Returns them with the
/// type's max ordinal.
fn read_populated<R: Read>(
    input: &mut BlobInput<R>,
    type_max: Option<Option<Ordinal>>,
    shard_max: &[Option<Ordinal>],
) -> Result<(OrdinalSet, Option<Ordinal>), DecodeError> {
    let n = input.read_i32()? as u32 as usize;
    let mut words = Vec::with_capacity(n.min(EAGER_ALLOC_LIMIT / 8));
    input.read_words(n, &mut words)?;
    // A single shard's max ordinal is the type's.
    let max = type_max.unwrap_or(shard_max[0]);
    let populated = OrdinalSet::from_words(ordinals::trim(words, max));
    let records: Vec<u32> = shard_max.iter().map(|&m| record_count(m)).collect();
    check_shard_bounds(&populated, &records)?;
    Ok((populated, max))
}

/// Checks that every ordinal of `populated` has a record in its shard,
/// whose record counts are `shard_records` (a power of two of them), so
/// that the reads of a populated record stay within its shard's data.
///
/// Every ordinal up to the smallest of the shards' last global ordinals is
/// within its shard: only the ordinals above it are checked one by one
/// (Go's `checkShardBounds`), which keeps the check of a delta's result
/// O(changed shards' tails), not O(records).
pub(super) fn check_shard_bounds(
    populated: &OrdinalSet,
    shard_records: &[u32],
) -> Result<(), DecodeError> {
    let mask = shard_records.len() as u32 - 1;
    let shift = shard_records.len().trailing_zeros();
    // An ordinal is within its shard when its shard ordinal is below the
    // shard's record count; every ordinal up to `safe` is.
    let safe = shard_records
        .iter()
        .enumerate()
        .map(|(i, &n)| match n.checked_sub(1) {
            // The ordinal of the shard's last record: at most 2^31 - 1
            // shifted, which fits in a u64.
            Some(last) => (u64::from(last) << shift | i as u64) as i64,
            None => -1,
        })
        .min()
        .unwrap_or(-1);
    let first_word = usize::try_from((safe + 1) >> 6).unwrap_or(0);
    let words = populated.words();
    for (w, &word) in words.iter().enumerate().skip(first_word) {
        let mut bits = word;
        while bits != 0 {
            let ordinal = (w as u32) << 6 | bits.trailing_zeros();
            bits &= bits - 1;
            if i64::from(ordinal) > safe
                && ordinal >> shift >= shard_records[(ordinal & mask) as usize]
            {
                return Err(DecodeError::Corrupt("a populated ordinal has no record"));
            }
        }
    }
    Ok(())
}

/// Which kind of blob a type's data is read from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Blob {
    /// A snapshot: each shard holds its records, and the type ends with its
    /// populated ordinals.
    Snapshot,
    /// A delta or reverse delta: each shard starts with the ordinals it
    /// removes and adds, holds the added records, and nothing follows.
    Delta,
}

/// Skips the data of a type the state does not keep (a filter excluded it,
/// or a delta brings a type the state does not hold), storing nothing.
pub(super) fn skip_type<R: Read>(
    input: &mut BlobInput<R>,
    schema: &Schema,
    shard_count: usize,
    blob: Blob,
) -> Result<(), DecodeError> {
    if shard_count > 1 {
        read_max_ordinal(input)?;
    }
    for _ in 0..shard_count {
        read_max_ordinal(input)?;
        if blob == Blob::Delta {
            // The removed and added ordinals: a byte count, then the bytes.
            for _ in 0..2 {
                let n = read_length(input)?;
                input.skip(n)?;
            }
        }
        match schema {
            Schema::Object(object) => {
                for _ in object.fields() {
                    read_width(input, MAX_FIELD_BITS)?;
                }
                skip_packed(input)?;
                for _ in object.fields() {
                    let n = read_length(input)?;
                    input.skip(n)?;
                }
            }
            _ => {
                read_coll_widths(input, schema)?;
                read_length(input)?;
                skip_packed(input)?;
                skip_packed(input)?;
            }
        }
    }
    if blob == Blob::Delta {
        return Ok(());
    }
    let words = input.read_i32()? as u32;
    input.skip(u64::from(words) * 8)
}

/// Skips a packed array: its word count, then the words.
fn skip_packed<R: Read>(input: &mut BlobInput<R>) -> Result<(), DecodeError> {
    let words = read_length(input)?;
    let bytes = words
        .checked_mul(8)
        .ok_or(DecodeError::Corrupt("fixed-length word count too large"))?;
    input.skip(bytes)
}
