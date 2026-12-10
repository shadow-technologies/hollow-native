// SPDX-License-Identifier: Apache-2.0

//! TEMPORARY: variants of the read-all scan for the read path spike's
//! measurements. Each changes one thing against `digest::read_all`.

use hollow_native::__spike::{ReadState, TypeState};
use hollow_native::schema::FieldType;

/// `--spike-scan` values: `field` reads each field through the state (one
/// locate per field), `owned` decodes strings into a `String`, `indexed`
/// walks collections by index instead of with iterators.
pub(crate) fn scan(state: &ReadState, variant: &str) -> (u64, u64) {
    match variant {
        "field" => scan_with::<true, false, false>(state),
        "owned" => scan_with::<false, true, false>(state),
        "indexed" => scan_with::<false, false, true>(state),
        "record" => scan_with::<false, false, false>(state),
        _ => panic!("unknown --spike-scan {variant}"),
    }
}

fn scan_with<const PER_FIELD: bool, const OWNED: bool, const INDEXED: bool>(
    state: &ReadState,
) -> (u64, u64) {
    let mut types: Vec<&TypeState> = state.types().iter().collect();
    types.sort_by(|a, b| a.name().cmp(b.name()));
    let mut d = 0u64;
    let mut ops = 0u64;
    let fold = |d: u64, v: u64| d.wrapping_mul(31).wrapping_add(v);
    for t in types {
        match t {
            TypeState::Object(o) => {
                let fields = o.schema().fields();
                for ordinal in o.populated() {
                    let Some(r) = o.record(ordinal) else {
                        continue;
                    };
                    for (f, field) in fields.iter().enumerate() {
                        let v = if PER_FIELD {
                            match field.field_type() {
                                FieldType::Int => {
                                    o.read_int(ordinal, f).map(|x| i64::from(x) as u64)
                                }
                                FieldType::Long => o.read_long(ordinal, f).map(|x| x as u64),
                                FieldType::Reference(_) => {
                                    o.read_reference(ordinal, f).map(u64::from)
                                }
                                FieldType::Boolean => {
                                    o.read_boolean(ordinal, f).map(|x| if x { 1 } else { 2 })
                                }
                                FieldType::Float => {
                                    o.read_float(ordinal, f).map(|x| u64::from(x.to_bits()))
                                }
                                FieldType::Double => o.read_double(ordinal, f).map(f64::to_bits),
                                FieldType::String => o
                                    .read_string(ordinal, f)
                                    .map(|s| 1000 + s.code_point_count() as u64),
                                FieldType::Bytes => {
                                    o.read_bytes(ordinal, f).map(|b| 1000 + b.len() as u64)
                                }
                            }
                        } else {
                            match field.field_type() {
                                FieldType::Int => r.read_int(f).map(|x| i64::from(x) as u64),
                                FieldType::Long => r.read_long(f).map(|x| x as u64),
                                FieldType::Reference(_) => r.read_reference(f).map(u64::from),
                                FieldType::Boolean => {
                                    r.read_boolean(f).map(|x| if x { 1 } else { 2 })
                                }
                                FieldType::Float => r.read_float(f).map(|x| u64::from(x.to_bits())),
                                FieldType::Double => r.read_double(f).map(f64::to_bits),
                                FieldType::String if OWNED => r.read_string(f).map(|s| {
                                    let owned = s.to_owned_string();
                                    1000 + owned.chars().count() as u64
                                }),
                                FieldType::String => {
                                    r.read_string(f).map(|s| 1000 + s.code_point_count() as u64)
                                }
                                FieldType::Bytes => r.read_bytes(f).map(|b| 1000 + b.len() as u64),
                            }
                        };
                        d = fold(d, v.unwrap_or(7));
                    }
                    ops += fields.len() as u64;
                }
            }
            TypeState::List(l) => {
                for ordinal in l.populated() {
                    let Some(list) = l.record(ordinal) else {
                        continue;
                    };
                    d = fold(d, list.len() as u64);
                    if INDEXED {
                        for i in 0..list.len() {
                            d = fold(d, u64::from(list.get(i).unwrap_or(0)));
                        }
                    } else {
                        for e in list {
                            d = fold(d, u64::from(e));
                        }
                    }
                    ops += list.len() as u64 + 1;
                }
            }
            TypeState::Set(s) => {
                for ordinal in s.populated() {
                    let Some(set) = s.record(ordinal) else {
                        continue;
                    };
                    let (mut size, mut sum) = (0u64, 0u64);
                    if INDEXED {
                        for i in 0..set.bucket_count() {
                            if let Some(e) = set.bucket(i) {
                                size += 1;
                                sum = sum.wrapping_add(u64::from(e));
                            }
                        }
                    } else {
                        for e in set {
                            size += 1;
                            sum = sum.wrapping_add(u64::from(e));
                        }
                    }
                    d = fold(fold(d, size), sum);
                    ops += size + 1;
                }
            }
            TypeState::Map(m) => {
                for ordinal in m.populated() {
                    let Some(map) = m.record(ordinal) else {
                        continue;
                    };
                    let (mut size, mut sum) = (0u64, 0u64);
                    if INDEXED {
                        for i in 0..map.bucket_count() {
                            if let Some((k, v)) = map.bucket(i) {
                                size += 1;
                                sum = sum.wrapping_add(fold(u64::from(k), u64::from(v)));
                            }
                        }
                    } else {
                        for (k, v) in map {
                            size += 1;
                            sum = sum.wrapping_add(fold(u64::from(k), u64::from(v)));
                        }
                    }
                    d = fold(fold(d, size), sum);
                    ops += size + 1;
                }
            }
        }
    }
    (d, ops)
}
