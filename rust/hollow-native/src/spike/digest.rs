// SPDX-License-Identifier: Apache-2.0

//! The `read-all` digest of the parity suite (`parity/README.md`): every
//! field of every record folded into one number, which the Java, Go and
//! Rust drivers must agree on.

use super::{ReadState, TypeState};
use crate::schema::FieldType;

/// The value a null folds as.
const NULL: u64 = 7;

/// Reads every value of every populated record, for types by name and
/// ordinals ascending, folding `d = d * 31 + v` (wrapping) per value.
/// Returns the digest and the number of values read.
pub fn read_all(state: &ReadState) -> (u64, u64) {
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
                    let Some(r) = o.record(ordinal) else { continue };
                    for (f, field) in fields.iter().enumerate() {
                        let v = match field.field_type() {
                            FieldType::Int => r.read_int(f).map(|x| i64::from(x) as u64),
                            FieldType::Long => r.read_long(f).map(|x| x as u64),
                            FieldType::Reference(_) => r.read_reference(f).map(u64::from),
                            FieldType::Boolean => r.read_boolean(f).map(|x| if x { 1 } else { 2 }),
                            FieldType::Float => r.read_float(f).map(|x| u64::from(x.to_bits())),
                            FieldType::Double => r.read_double(f).map(f64::to_bits),
                            FieldType::String => {
                                r.read_string(f).map(|s| 1000 + s.code_point_count() as u64)
                            }
                            FieldType::Bytes => r.read_bytes(f).map(|b| 1000 + b.len() as u64),
                        };
                        d = fold(d, v.unwrap_or(NULL));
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
                    for e in list {
                        d = fold(d, u64::from(e));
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
                    for e in set {
                        size += 1;
                        sum = sum.wrapping_add(u64::from(e));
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
                    for (k, v) in map {
                        size += 1;
                        sum = sum.wrapping_add(fold(u64::from(k), u64::from(v)));
                    }
                    d = fold(fold(d, size), sum);
                    ops += size + 1;
                }
            }
        }
    }
    (d, ops)
}
