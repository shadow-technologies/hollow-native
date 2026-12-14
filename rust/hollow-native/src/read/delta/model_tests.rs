// SPDX-License-Identifier: Apache-2.0

//! Rebuilding shards against naive models of their records (Go's
//! `delta_model_test.go`): random shards and random deltas with width
//! changes in both directions (the slow path), end offsets declared too
//! narrow for the bytes, fields a delta does not carry, shards that grow
//! and shrink, ordinals removed and reused in one delta, holes past the
//! last populated ordinal, and resharding between every pair of shard
//! counts. Java-written chains (`super::java`) cover what Java produces;
//! these cover what it may.

use std::sync::Arc;

use super::parse::{Changed, CollDelta, ObjectDelta};
use super::{bits_needed, collection, object};
use crate::packed::{PackedArrayMut, width_mask};
use crate::read::collection::{CollShard, CollState};
use crate::read::load::check_var_ends;
use crate::read::object::{FieldKind, FieldLayout, ObjectShard, ObjectState};
use crate::read::{Ordinal, OrdinalSet};
use crate::schema::{ObjectSchema, Schema};
use crate::test_util::Rng;

/// A field value of the model.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Value {
    Null,
    /// A fixed-length field's bits.
    Raw(u64),
    /// A variable-length field's bytes.
    Bytes(Vec<u8>),
}

/// A record of the model; `None` is an ordinal without a record.
type Record = Option<Vec<Value>>;

/// A shard holding `records`, with `widths` (variable-length fields are
/// widened to fit their bytes), written as Java writes one: a hole's end
/// offsets repeat the previous record's.
fn encode_object(kinds: &[FieldKind], widths: &[u32], records: &[Record]) -> ObjectShard {
    let mut totals = vec![0u64; kinds.len()];
    for r in records.iter().flatten() {
        for (t, v) in totals.iter_mut().zip(r) {
            if let Value::Bytes(b) = v {
                *t += b.len() as u64;
            }
        }
    }
    let mut fields = Vec::new();
    let mut offset = 0;
    for (f, &kind) in kinds.iter().enumerate() {
        let mut width = widths[f];
        if kind.is_var() {
            width = width.max(bits_needed(totals[f]) + 1);
        }
        fields.push(FieldLayout::new(kind, offset, width));
        offset += u64::from(width);
    }
    let mut fixed = PackedArrayMut::new(offset * records.len() as u64);
    let mut var_data = vec![Vec::new(); kinds.len()];
    for (o, r) in records.iter().enumerate() {
        for (f, l) in fields.iter().enumerate() {
            let at = o as u64 * offset + l.offset;
            let value = r.as_ref().map(|r| &r[f]);
            if l.kind.is_var() {
                let v = match value {
                    Some(Value::Bytes(b)) => {
                        var_data[f].extend_from_slice(b);
                        var_data[f].len() as u64
                    }
                    _ => l.null_bit | var_data[f].len() as u64,
                };
                fixed.set(at, l.width, v);
            } else {
                match value {
                    Some(Value::Raw(v)) => fixed.set(at, l.width, *v),
                    Some(_) => fixed.set(at, l.width, l.mask),
                    None => {}
                }
            }
        }
    }
    ObjectShard {
        records: records.len() as u32,
        bits_per_record: offset,
        fields: fields.into(),
        fixed: fixed.freeze(),
        var_data: var_data.into_iter().map(Vec::into_boxed_slice).collect(),
    }
}

/// Record `o` of `shard`, read back into the model.
fn decode_object(shard: &ObjectShard, o: Ordinal) -> Vec<Value> {
    let base = u64::from(o) * shard.bits_per_record;
    shard
        .fields
        .iter()
        .enumerate()
        .map(|(f, l)| {
            let raw = shard.fixed.get(base + l.offset, l.width);
            if l.kind.is_var() {
                if raw & l.null_bit != 0 {
                    return Value::Null;
                }
                let start = if o == 0 {
                    0
                } else {
                    shard
                        .fixed
                        .get(base - shard.bits_per_record + l.offset, l.width)
                        & !l.null_bit
                };
                Value::Bytes(shard.var_data[f][start as usize..raw as usize].to_vec())
            } else if raw == l.mask {
                Value::Null
            } else {
                Value::Raw(raw)
            }
        })
        .collect()
}

/// Checks what the readers rely on: the fixed-length data holds every
/// record and no more than a word beyond, and every end offset is in order
/// and within its bytes.
fn check_object_shard(shard: &ObjectShard) {
    let bits = u64::from(shard.records) * shard.bits_per_record;
    assert!(shard.fixed.bit_len() >= bits && shard.fixed.bit_len() < bits + 64);
    for (l, data) in shard.fields.iter().zip(&shard.var_data) {
        check_var_ends(
            &shard.fixed,
            shard.bits_per_record,
            l,
            data,
            u64::from(shard.records),
        )
        .expect("end offsets in order and within the bytes");
    }
}

fn random_record(rng: &mut Rng, kinds: &[FieldKind], value_bits: &[u32]) -> Vec<Value> {
    kinds
        .iter()
        .zip(value_bits)
        .map(|(kind, &bits)| {
            if rng.one_in(6) {
                Value::Null
            } else if kind.is_var() {
                {
                    let magnitude = 1 << rng.below(20);
                    Value::Bytes(rng.below(magnitude).to_string().into_bytes())
                }
            } else {
                // Below all ones, which reads as null.
                Value::Raw(rng.below(width_mask(bits)))
            }
        })
        .collect()
}

/// The ordinals removed and added by a random delta from `from` to a
/// state of `to` records, the added records, and the records expected
/// after it, by ordinal. Ordinals may be removed and added again in the
/// same delta (Hollow reuses ordinals).
struct RandomDelta<T> {
    removed: Vec<u32>,
    added: Vec<u32>,
    added_records: Vec<T>,
    want: Vec<Option<T>>,
}

fn random_delta<T: Clone>(
    rng: &mut Rng,
    from: &[Option<T>],
    to: usize,
    mut new_record: impl FnMut(&mut Rng) -> T,
) -> RandomDelta<T> {
    let mut d = RandomDelta {
        removed: Vec::new(),
        added: Vec::new(),
        added_records: Vec::new(),
        want: vec![None; to],
    };
    for o in 0..from.len().max(to) {
        let mut populated = from.get(o).is_some_and(Option::is_some);
        if populated && (o >= to || rng.one_in(5)) {
            d.removed.push(o as u32);
            populated = false;
        }
        if o < to && !populated && rng.one_in(3) {
            let r = new_record(rng);
            d.added.push(o as u32);
            d.added_records.push(r.clone());
            d.want[o] = Some(r);
        } else if populated {
            d.want[o] = from[o].clone();
        }
    }
    d
}

/// The number of records up to the last populated one.
fn cover<T>(records: &[Option<T>]) -> u32 {
    records
        .iter()
        .rposition(Option::is_some)
        .map_or(0, |i| i as u32 + 1)
}

// Replacement at ordinal zero moves the remaining end offsets together.
// Exercise both signs, nulls in either half of a pair, and an odd tail.
#[test]
fn string_table_offsets_move_without_changing_nulls() {
    let bytes = |n| Some(vec![Value::Bytes(vec![42; n])]);
    let null = Some(vec![Value::Null]);
    let kinds = [FieldKind::String];
    for width in 6..=29 {
        let from = [
            bytes(5),
            null.clone(),
            bytes(2),
            bytes(0),
            null.clone(),
            bytes(1),
        ];
        let old = Arc::new(encode_object(&kinds, &[width], &from));
        for n in [0, 5, 20] {
            let data = encode_object(&kinds, &[width], &[bytes(n)]);
            let delta = ObjectDelta {
                changed: Changed {
                    removed: Box::new([0]),
                    added: Box::new([0]),
                },
                records: old.records,
                bits_per_record: data.bits_per_record,
                fields: vec![Some(data.fields[0])].into(),
                fixed: data.fixed,
                var_data: data.var_data,
            };
            let out = object::apply(&old, &delta, old.records).unwrap();
            check_object_shard(&out);
            let mut want = from.clone();
            want[0] = bytes(n);
            for (i, record) in want.into_iter().enumerate() {
                assert_eq!(
                    Some(decode_object(&out, i as u32)),
                    record,
                    "width {width}, n {n}, record {i}"
                );
            }
        }
    }
}

#[test]
fn object_deltas_match_the_model() {
    let mut rng = Rng::new(711);
    let mut fast = 0;
    for case in 0..3000 {
        let fields = 1 + rng.index(5);
        let kinds: Vec<FieldKind> = (0..fields)
            .map(|_| match rng.below(4) {
                0 => FieldKind::String,
                1 => FieldKind::Bytes,
                _ => FieldKind::Long,
            })
            .collect();
        let value_bits: Vec<u32> = (0..fields).map(|_| 1 + rng.below(62) as u32).collect();
        let same_widths = rng.one_in(2);
        let from_widths: Vec<u32> = value_bits
            .iter()
            .map(|&b| b + rng.below(2) as u32)
            .collect();
        let delta_widths: Vec<u32> = (0..fields)
            .map(|f| {
                if kinds[f].is_var() {
                    // Raised to fit the delta's bytes, then perhaps widened
                    // for the result's.
                    if same_widths { 0 } else { rng.below(3) as u32 }
                } else if same_widths {
                    from_widths[f]
                } else {
                    value_bits[f] + rng.below(2) as u32
                }
            })
            .collect();

        let from: Vec<Record> = (0..rng.index(70))
            .map(|_| (!rng.one_in(4)).then(|| random_record(&mut rng, &kinds, &value_bits)))
            .collect();
        let to = (from.len() + rng.index(30)).saturating_sub(15);
        let mut d = random_delta(&mut rng, &from, to, |rng| {
            random_record(rng, &kinds, &value_bits)
        });
        // A field the delta does not carry (the data model changed): null
        // in the added records.
        let absent: Vec<bool> = (0..fields).map(|_| rng.one_in(8)).collect();
        let added_nulls: Vec<Vec<Value>> = d
            .added_records
            .iter()
            .map(|r| {
                r.iter()
                    .zip(&absent)
                    .map(|(v, &a)| if a { Value::Null } else { v.clone() })
                    .collect()
            })
            .collect();
        for (o, r) in d.added.iter().zip(&added_nulls) {
            d.want[*o as usize] = Some(r.clone());
        }

        let old = Arc::new(encode_object(&kinds, &from_widths, &from));
        let added: Vec<Record> = d.added_records.iter().cloned().map(Some).collect();
        let data = encode_object(&kinds, &delta_widths, &added);
        let delta = ObjectDelta {
            changed: Changed {
                removed: d.removed.into(),
                added: d.added.into(),
            },
            records: to as u32,
            bits_per_record: data.bits_per_record,
            fields: data
                .fields
                .iter()
                .zip(&absent)
                .map(|(l, &a)| (!a).then_some(*l))
                .collect(),
            fixed: data.fixed,
            var_data: data.var_data,
        };
        let out = object::apply(&old, &delta, cover(&from)).unwrap();
        check_object_shard(&out);
        assert_eq!(out.records as usize, to, "case {case}");
        for (o, want) in d.want.iter().enumerate() {
            if let Some(want) = want {
                assert_eq!(
                    &decode_object(&out, o as u32),
                    want,
                    "case {case}: ordinal {o}"
                );
            }
        }
        if delta.changed.events().is_empty() && to == from.len() {
            assert!(
                Arc::ptr_eq(&old, &out),
                "case {case}: an unchanged shard is shared"
            );
        }
        fast += usize::from(out.bits_per_record == old.bits_per_record);
    }
    // Both paths ran.
    assert!(fast > 100 && fast < 2900, "{fast} cases kept their widths");
}

/// An object schema of `kinds`, for a state to reshard.
fn object_schema(kinds: &[FieldKind]) -> ObjectSchema {
    let fields: Vec<String> = kinds
        .iter()
        .enumerate()
        .map(|(f, k)| format!("{} f{f};", if k.is_var() { "string" } else { "long" }))
        .collect();
    match Schema::parse(&format!("T {{ {} }}", fields.join(" "))).unwrap() {
        Schema::Object(s) => s,
        _ => unreachable!(),
    }
}

/// The populated ordinals of `records`.
fn populated<T>(records: &[Option<T>]) -> OrdinalSet {
    let ordinals: Vec<u32> = (0..records.len() as u32)
        .filter(|&o| records[o as usize].is_some())
        .collect();
    OrdinalSet::from_sorted(&ordinals)
}

/// The records of shard `s` of `n`: ordinals `s`, `s + n`, ...
fn shard_records<T: Clone>(records: &[Option<T>], s: usize, n: usize) -> Vec<Option<T>> {
    records.iter().skip(s).step_by(n).cloned().collect()
}

#[test]
fn resharded_objects_match_the_model() {
    let mut rng = Rng::new(35);
    for case in 0..300 {
        let fields = 1 + rng.index(4);
        let kinds: Vec<FieldKind> = (0..fields)
            .map(|_| {
                if rng.one_in(2) {
                    FieldKind::String
                } else {
                    FieldKind::Long
                }
            })
            .collect();
        let value_bits: Vec<u32> = (0..fields).map(|_| 1 + rng.below(40) as u32).collect();
        let (old_n, n) = (1 << rng.below(4), 1 << rng.below(4));
        let records: Vec<Record> = (0..rng.index(100))
            .map(|_| (!rng.one_in(4)).then(|| random_record(&mut rng, &kinds, &value_bits)))
            .collect();
        let shards: Vec<Arc<ObjectShard>> = (0..old_n)
            .map(|s| {
                // Each shard with widths of its own.
                let widths: Vec<u32> = value_bits
                    .iter()
                    .map(|&b| b + rng.below(3) as u32)
                    .collect();
                Arc::new(encode_object(
                    &kinds,
                    &widths,
                    &shard_records(&records, s, old_n),
                ))
            })
            .collect();
        let pop = populated(&records);
        let max = records.len().checked_sub(1).map(|m| m as u32);
        let state = ObjectState::new(object_schema(&kinds), shards.into(), pop.clone(), max);
        let out = object::reshard(&state, &pop, n).unwrap();
        assert_eq!(out.len(), n);
        for shard in &out {
            check_object_shard(shard);
        }
        for (o, want) in records.iter().enumerate() {
            if let Some(want) = want {
                let got = decode_object(&out[o % n], (o / n) as u32);
                assert_eq!(
                    &got, want,
                    "case {case} ({old_n} -> {n} shards): ordinal {o}"
                );
            }
        }
    }
}

/// A unit of a collection record: a list element, a set bucket or a map
/// bucket, empty or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    Empty { value: u64 },
    Full { key: u64, value: u64 },
}

/// A collection record of the model: its units and its stored size.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Coll {
    units: Vec<Unit>,
    size: u64,
}

/// The kinds of collection, by their unit layout.
#[derive(Clone, Copy, Debug)]
enum Kind {
    List,
    Set,
    Map,
}

/// A shard's widths: `(ptr, size, key, value)`; for a list, the key is the
/// element and there is no size; for a set, no value.
fn proto(rng: &mut Rng, kind: Kind, key_bits: u32, value_bits: u32, slack: u64) -> CollShard {
    let key_bits = key_bits + rng.below(slack) as u32;
    let value_bits = value_bits + rng.below(slack) as u32;
    let (size_bits, unit_bits, key) = match kind {
        Kind::List => (0, key_bits, 0),
        Kind::Set => (1 + rng.below(5) as u32, key_bits, key_bits),
        Kind::Map => (1 + rng.below(5) as u32, key_bits + value_bits, key_bits),
    };
    CollShard {
        records: 0,
        ptr_bits: 0,
        size_bits,
        unit_bits,
        key_bits: key,
        headers: Default::default(),
        units: Default::default(),
    }
}

fn encode_unit(shard: &CollShard, unit: Unit) -> u64 {
    match unit {
        Unit::Full { key, .. } if shard.key_bits == 0 => key,
        Unit::Full { key, value } => key | value << shard.key_bits,
        Unit::Empty { value } => width_mask(shard.key_bits) | value << shard.key_bits,
    }
}

fn encode_coll(proto: &CollShard, records: &[Option<Coll>]) -> CollShard {
    let total: u64 = records.iter().flatten().map(|r| r.units.len() as u64).sum();
    let ptr_bits = proto.ptr_bits.max(bits_needed(total));
    let header_bits = u64::from(ptr_bits + proto.size_bits);
    let mut headers = PackedArrayMut::new(header_bits * records.len() as u64);
    let mut units = PackedArrayMut::new(u64::from(proto.unit_bits) * total);
    let shape = CollShard {
        records: records.len() as u32,
        ptr_bits,
        size_bits: proto.size_bits,
        unit_bits: proto.unit_bits,
        key_bits: proto.key_bits,
        headers: Default::default(),
        units: Default::default(),
    };
    let mut written = 0u64;
    for (o, r) in records.iter().enumerate() {
        let at = o as u64 * header_bits;
        if let Some(r) = r {
            for &u in &r.units {
                let ub = u64::from(shape.unit_bits);
                units.set(written * ub, shape.unit_bits, encode_unit(&shape, u));
                written += 1;
            }
            headers.set(at + u64::from(ptr_bits), shape.size_bits, r.size);
        }
        headers.set(at, ptr_bits, written);
    }
    CollShard {
        headers: headers.freeze(),
        units: units.freeze(),
        ..shape
    }
}

fn decode_coll(shard: &CollShard, o: u32) -> Coll {
    let (start, count) = shard.span(o);
    let units = (start..start + count)
        .map(|i| {
            let v = shard
                .units
                .get(i * u64::from(shard.unit_bits), shard.unit_bits);
            let key_mask = width_mask(shard.key_bits);
            match shard.key_bits {
                0 => Unit::Full { key: v, value: 0 },
                k if v & key_mask == key_mask => Unit::Empty { value: v >> k },
                k => Unit::Full {
                    key: v & key_mask,
                    value: v >> k,
                },
            }
        })
        .collect();
    Coll {
        units,
        size: shard.size(o),
    }
}

fn random_coll(rng: &mut Rng, kind: Kind, key_bits: u32, value_bits: u32) -> Coll {
    let value = |rng: &mut Rng| match kind {
        Kind::Map => rng.below(width_mask(value_bits) + 1),
        _ => 0,
    };
    let units = (0..rng.below(6))
        .map(|_| {
            if !matches!(kind, Kind::List) && rng.one_in(3) {
                Unit::Empty { value: value(rng) }
            } else {
                Unit::Full {
                    key: rng.below(width_mask(key_bits)),
                    value: value(rng),
                }
            }
        })
        .collect();
    Coll {
        units,
        size: rng.below(8),
    }
}

fn random_kind(rng: &mut Rng) -> Kind {
    *rng.pick(&[Kind::List, Kind::Set, Kind::Map])
}

#[test]
fn collection_deltas_match_the_model() {
    let mut rng = Rng::new(1317);
    for case in 0..3000 {
        let kind = random_kind(&mut rng);
        let (key_bits, value_bits) = (1 + rng.below(20) as u32, 1 + rng.below(20) as u32);
        let from_proto = proto(&mut rng, kind, key_bits, value_bits, 2);
        let delta_proto = if rng.one_in(2) {
            let mut p = proto(&mut rng, kind, key_bits, value_bits, 2);
            p.size_bits = p.size_bits.max(from_proto.size_bits);
            p
        } else {
            proto_copy(&from_proto)
        };
        let from: Vec<Option<Coll>> = (0..rng.index(70))
            .map(|_| (!rng.one_in(4)).then(|| random_coll(&mut rng, kind, key_bits, value_bits)))
            .collect();
        let to = (from.len() + rng.index(30)).saturating_sub(15);
        let d = random_delta(&mut rng, &from, to, |rng| {
            random_coll(rng, kind, key_bits, value_bits)
        });
        let old = Arc::new(encode_coll(&from_proto, &from));
        let added: Vec<Option<Coll>> = d.added_records.iter().cloned().map(Some).collect();
        let delta = CollDelta {
            changed: Changed {
                removed: d.removed.into(),
                added: d.added.into(),
            },
            records: to as u32,
            data: encode_coll(&delta_proto, &added),
        };
        let out = collection::apply(&old, &delta, cover(&from)).unwrap();
        assert_eq!(out.records as usize, to);
        let size_mask = width_mask(from_proto.size_bits.min(out.size_bits));
        for (o, want) in d.want.iter().enumerate() {
            if let Some(want) = want {
                let mut got = decode_coll(&out, o as u32);
                got.size &= size_mask;
                let want = Coll {
                    size: want.size & size_mask,
                    ..want.clone()
                };
                assert_eq!(got, want, "case {case} ({kind:?}): ordinal {o}");
            }
        }
        if delta.changed.events().is_empty() && to == from.len() {
            assert!(Arc::ptr_eq(&old, &out));
        }
    }
}

/// A copy of a shard's widths.
fn proto_copy(p: &CollShard) -> CollShard {
    CollShard {
        records: 0,
        ptr_bits: p.ptr_bits,
        size_bits: p.size_bits,
        unit_bits: p.unit_bits,
        key_bits: p.key_bits,
        headers: Default::default(),
        units: Default::default(),
    }
}

#[test]
fn resharded_collections_match_the_model() {
    let mut rng = Rng::new(1923);
    for case in 0..300 {
        let kind = random_kind(&mut rng);
        let (key_bits, value_bits) = (1 + rng.below(20) as u32, 1 + rng.below(20) as u32);
        let records: Vec<Option<Coll>> = (0..rng.index(100))
            .map(|_| (!rng.one_in(4)).then(|| random_coll(&mut rng, kind, key_bits, value_bits)))
            .collect();
        let (old_n, n) = (1 << rng.below(4), 1 << rng.below(4));
        let shards: Vec<Arc<CollShard>> = (0..old_n)
            .map(|s| {
                let mut p = proto(&mut rng, kind, key_bits, value_bits, 3);
                p.size_bits = 3;
                Arc::new(encode_coll(&p, &shard_records(&records, s, old_n)))
            })
            .collect();
        let schema = match kind {
            Kind::List => "C List<E>;",
            Kind::Set => "C Set<E>;",
            Kind::Map => "C Map<E, E>;",
        };
        let pop = populated(&records);
        let max = records.len().checked_sub(1).map(|m| m as u32);
        let state = CollState::new(
            Schema::parse(schema).unwrap(),
            shards.into(),
            pop.clone(),
            max,
        );
        let out = collection::reshard(&state, &pop, n).unwrap();
        for (o, want) in records.iter().enumerate() {
            if let Some(want) = want {
                let mut want = want.clone();
                want.size &= 7;
                let got = decode_coll(&out[o % n], (o / n) as u32);
                assert_eq!(
                    got, want,
                    "case {case} ({kind:?}, {old_n} -> {n} shards): ordinal {o}"
                );
            }
        }
    }
}
