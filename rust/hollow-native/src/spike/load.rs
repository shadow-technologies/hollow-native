// SPDX-License-Identifier: Apache-2.0

//! Reading a snapshot into a [`ReadState`].
//!
//! Everything a later read relies on is checked here, once: widths, shard
//! counts, that the fixed-length data holds every record, that offsets and
//! pointers never decrease and stay within their data, and that every
//! populated ordinal has a record (the checks of Go's `read/load.go`,
//! `input.go` and `populated.go`). Corrupt or truncated data is a
//! [`DecodeError`], never a panic, and no memory is allocated ahead of the
//! data for a length read from the blob beyond
//! [`EAGER_ALLOC_LIMIT`](crate::encoding::EAGER_ALLOC_LIMIT).

use std::collections::HashSet;
use std::io::Read;

use super::collection::{CollShard, CollState, ListState, MapState, SetState};
use super::object::{FieldKind, FieldLayout, ObjectShard, ObjectState};
use super::populated::{self, Populated};
use super::{ReadState, TypeState};
use crate::blob::{BlobHeader, DecodeError};
use crate::encoding::{BlobInput, EAGER_ALLOC_LIMIT};
use crate::packed::PackedArray;
use crate::schema::{ObjectSchema, Schema};

/// The widest fixed-length field and collection pointer or size.
const MAX_FIELD_BITS: u32 = 64;
/// The widest list element, set element, map key or map value: ordinals
/// are 31-bit.
const MAX_ELEMENT_BITS: u32 = 32;
/// The most entries reserved ahead of the data for a count read from it.
const EAGER_ENTRIES: usize = 1024;

/// Reads a snapshot blob.
pub(crate) fn read_snapshot<R: Read>(reader: R) -> Result<ReadState, DecodeError> {
    let mut input = BlobInput::new(reader);
    let header = BlobHeader::decode(&mut input)?;
    let count = input.read_count("negative type count")?;
    let mut types = Vec::with_capacity(count.min(EAGER_ENTRIES));
    let mut names = HashSet::with_capacity(count.min(EAGER_ENTRIES));
    for _ in 0..count {
        let schema = Schema::decode(&mut input)?;
        if !names.insert(schema.name().to_owned()) {
            return Err(DecodeError::Corrupt("a type appears twice"));
        }
        let shards = read_shard_count(&mut input)?;
        types.push(read_type(&mut input, schema, shards)?);
    }
    Ok(ReadState::new(header, types.into_boxed_slice()))
}

/// Reads a type's shard count, a power of two.
fn read_shard_count<R: Read>(input: &mut BlobInput<R>) -> Result<usize, DecodeError> {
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
fn read_max_ordinal<R: Read>(input: &mut BlobInput<R>) -> Result<Option<u32>, DecodeError> {
    match input.read_vint()? {
        -1 => Ok(None),
        n => u32::try_from(n)
            .map(Some)
            .map_err(|_| DecodeError::Corrupt("max ordinal below -1")),
    }
}

/// The number of records up to `max_ordinal`.
fn record_count(max_ordinal: Option<u32>) -> u64 {
    max_ordinal.map_or(0, |m| u64::from(m) + 1)
}

/// Reads a width in bits, at most `limit`.
fn read_width<R: Read>(input: &mut BlobInput<R>, limit: u32) -> Result<u32, DecodeError> {
    match u32::try_from(input.read_vint()?) {
        Ok(w) if w <= limit => Ok(w),
        _ => Err(DecodeError::Corrupt("bit width out of range")),
    }
}

/// Reads a non-negative varint `long`.
fn read_length<R: Read>(input: &mut BlobInput<R>) -> Result<u64, DecodeError> {
    u64::try_from(input.read_vlong()?).map_err(|_| DecodeError::Corrupt("negative length"))
}

/// Reads the shards and populated ordinals of one type.
fn read_type<R: Read>(
    input: &mut BlobInput<R>,
    schema: Schema,
    shard_count: usize,
) -> Result<TypeState, DecodeError> {
    let type_max = if shard_count > 1 {
        Some(read_max_ordinal(input)?)
    } else {
        None
    };
    // Shards are added as their data arrives: the count is unchecked.
    let mut shard_max = Vec::with_capacity(shard_count.min(EAGER_ENTRIES));
    let state = match schema {
        Schema::Object(schema) => {
            let mut shards = Vec::with_capacity(shard_count.min(EAGER_ENTRIES));
            for _ in 0..shard_count {
                let (max, shard) = read_object_shard(input, &schema)?;
                shard_max.push(max);
                shards.push(shard);
            }
            let populated = read_populated(input, type_max, &shard_max)?;
            TypeState::Object(ObjectState::new(schema, shards.into(), populated))
        }
        schema => {
            let mut shards = Vec::with_capacity(shard_count.min(EAGER_ENTRIES));
            for _ in 0..shard_count {
                let (max, shard) = read_coll_shard(input, &schema)?;
                shard_max.push(max);
                shards.push(shard);
            }
            let populated = read_populated(input, type_max, &shard_max)?;
            let coll = CollState::new(shards.into(), populated);
            match schema {
                Schema::List(s) => TypeState::List(ListState::new(s, coll)),
                Schema::Set(s) => TypeState::Set(SetState::new(s, coll)),
                Schema::Map(s) => TypeState::Map(MapState::new(s, coll)),
                Schema::Object(_) => unreachable!("handled above"),
            }
        }
    };
    Ok(state)
}

/// Reads one object shard and returns its max ordinal with it.
fn read_object_shard<R: Read>(
    input: &mut BlobInput<R>,
    schema: &ObjectSchema,
) -> Result<(Option<u32>, ObjectShard), DecodeError> {
    let max = read_max_ordinal(input)?;
    let records = record_count(max);
    let mut fields = Vec::with_capacity(schema.fields().len());
    let mut bits_per_record = 0u64;
    for field in schema.fields() {
        let width = read_width(input, MAX_FIELD_BITS)?;
        let kind = FieldKind::of(field.field_type());
        fields.push(FieldLayout::new(kind, bits_per_record, width));
        bits_per_record += u64::from(width);
    }
    let fixed = PackedArray::read_from(input)?;
    // At most 2^31 records of at most 64 * 2^15 bits: no overflow.
    if records * bits_per_record > fixed.bit_len() {
        return Err(DecodeError::Corrupt(
            "fixed-length data shorter than its records",
        ));
    }
    let mut var_data = Vec::with_capacity(fields.len());
    for layout in &fields {
        let n = read_length(input)?;
        if layout.kind.is_var() {
            let n = usize::try_from(n)
                .map_err(|_| DecodeError::Corrupt("variable-length data too large"))?;
            var_data.push(input.read_bytes(n)?.into_boxed_slice());
        } else {
            // Java writes no bytes for these; it accepts and drops them.
            input.skip(n)?;
            var_data.push(Box::default());
        }
    }
    let shard = ObjectShard {
        bits_per_record,
        fields: fields.into(),
        fixed,
        var_data: var_data.into(),
    };
    check_var_offsets(&shard, records)?;
    Ok((max, shard))
}

/// Checks that the end offsets of every variable-length field never
/// decrease and stay within the field's bytes, which the reads rely on.
fn check_var_offsets(shard: &ObjectShard, records: u64) -> Result<(), DecodeError> {
    for (layout, data) in shard.fields.iter().zip(&shard.var_data) {
        if !layout.kind.is_var() {
            continue;
        }
        let limit = data.len() as u64;
        let mut prev = 0;
        let mut off = layout.offset;
        for _ in 0..records {
            let end = shard.fixed.get(off, layout.width) & !layout.null_bit;
            if end < prev || end > limit {
                return Err(DecodeError::Corrupt(
                    "variable-length offsets out of order or beyond the data",
                ));
            }
            prev = end;
            off += shard.bits_per_record;
        }
    }
    Ok(())
}

/// Reads one list, set or map shard and returns its max ordinal with it.
fn read_coll_shard<R: Read>(
    input: &mut BlobInput<R>,
    schema: &Schema,
) -> Result<(Option<u32>, CollShard), DecodeError> {
    let max = read_max_ordinal(input)?;
    let records = record_count(max);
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
    if ptr_bits + size_bits > 64 {
        return Err(DecodeError::Corrupt("collection header wider than 64 bits"));
    }
    let total_units = read_length(input)?;
    let shard = CollShard {
        ptr_bits,
        size_bits,
        unit_bits,
        key_bits,
        headers: PackedArray::read_from(input)?,
        units: PackedArray::read_from(input)?,
    };
    let header_bits = u64::from(ptr_bits + size_bits);
    if records * header_bits > shard.headers.bit_len() {
        return Err(DecodeError::Corrupt(
            "collection headers shorter than their records",
        ));
    }
    // The pointers must not decrease and must stay within the units; the
    // declared total describes this shard's data.
    let mut limit = shard.units.bit_len();
    if unit_bits > 0 {
        limit /= u64::from(unit_bits);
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
        prev = end;
    }
    Ok((max, shard))
}

/// Reads the populated ordinals that end a type's snapshot: a 4-byte word
/// count, then the words. Bits above the type's max ordinal are cleared;
/// every bit left must have a record in its shard.
fn read_populated<R: Read>(
    input: &mut BlobInput<R>,
    type_max: Option<Option<u32>>,
    shard_max: &[Option<u32>],
) -> Result<Populated, DecodeError> {
    let n = input.read_i32()? as u32 as usize;
    let mut words = Vec::with_capacity(n.min(EAGER_ALLOC_LIMIT / 8));
    input.read_words(n, &mut words)?;
    // A single shard's max ordinal is the type's.
    let max = type_max.unwrap_or(shard_max[0]);
    let populated = Populated::from_words(populated::trim(words, max));
    let mask = shard_max.len() as u32 - 1;
    let shift = shard_max.len().trailing_zeros();
    for ordinal in &populated {
        let shard_ordinal = ordinal >> shift;
        if shard_max[(ordinal & mask) as usize].is_none_or(|m| shard_ordinal > m) {
            return Err(DecodeError::Corrupt("a populated ordinal has no record"));
        }
    }
    Ok(populated)
}
