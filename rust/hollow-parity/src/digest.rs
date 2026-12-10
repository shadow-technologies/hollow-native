// SPDX-License-Identifier: Apache-2.0

//! The `read-all` digest of the parity suite (`parity/README.md`): every
//! field of every record folded into one number, which the Java, Go and
//! Rust drivers must agree on.

use hollow_native::read::{ReadState, TypeState};
use hollow_native::schema::FieldType;

/// The value a null folds as.
const NULL: u64 = 7;

/// Folds one value into the digest.
#[inline]
fn fold(d: u64, v: u64) -> u64 {
    d.wrapping_mul(31).wrapping_add(v)
}

/// The field types of an object type, as the digest reads them.
#[derive(Clone, Copy)]
enum Kind {
    Int,
    Long,
    Reference,
    Boolean,
    Float,
    Double,
    String,
    Bytes,
}

impl Kind {
    fn of(t: &FieldType) -> Kind {
        match t {
            FieldType::Int => Kind::Int,
            FieldType::Long => Kind::Long,
            FieldType::Reference(_) => Kind::Reference,
            FieldType::Boolean => Kind::Boolean,
            FieldType::Float => Kind::Float,
            FieldType::Double => Kind::Double,
            FieldType::String => Kind::String,
            FieldType::Bytes => Kind::Bytes,
        }
    }
}

/// Reads every value of every populated record, for types by name and
/// ordinals ascending, folding `d = d * 31 + v` (wrapping) per value: null
/// is 7; int, long and reference ordinals are the value; boolean is 1 or
/// 2; float and double their raw bits; string 1000 plus its code point
/// count; bytes 1000 plus their length. A list folds its size, then each
/// element; a set its size, then the sum of its elements; a map its size,
/// then the sum of `key * 31 + value`. Returns the digest and the number of
/// values read.
pub(crate) fn read_all(state: &ReadState) -> (u64, u64) {
    let mut d = 0u64;
    let mut ops = 0u64;
    // A state's types are sorted by name.
    for t in state.types() {
        match t {
            TypeState::Object(objects) => {
                let kinds: Vec<Kind> = objects
                    .schema()
                    .fields()
                    .iter()
                    .map(|f| Kind::of(f.field_type()))
                    .collect();
                for record in objects.records() {
                    for (f, kind) in kinds.iter().enumerate() {
                        let v = match kind {
                            Kind::Int => record.read_int(f).map(|x| i64::from(x) as u64),
                            Kind::Long => record.read_long(f).map(|x| x as u64),
                            Kind::Reference => record.read_ref(f).map(u64::from),
                            Kind::Boolean => record.read_bool(f).map(|x| if x { 1 } else { 2 }),
                            Kind::Float => record.read_float(f).map(|x| u64::from(x.to_bits())),
                            Kind::Double => record.read_double(f).map(f64::to_bits),
                            Kind::String => record
                                .read_str(f)
                                .map(|s| 1000 + s.code_point_count() as u64),
                            Kind::Bytes => record.read_bytes(f).map(|b| 1000 + b.len() as u64),
                        };
                        d = fold(d, v.unwrap_or(NULL));
                    }
                    ops += kinds.len() as u64;
                }
            }
            TypeState::List(lists) => {
                for list in lists.records() {
                    d = fold(d, list.len() as u64);
                    for e in list {
                        d = fold(d, u64::from(e));
                    }
                    ops += list.len() as u64 + 1;
                }
            }
            TypeState::Set(sets) => {
                for set in sets.records() {
                    let (mut size, mut sum) = (0u64, 0u64);
                    for e in set {
                        size += 1;
                        sum = sum.wrapping_add(u64::from(e));
                    }
                    d = fold(fold(d, size), sum);
                    ops += size + 1;
                }
            }
            TypeState::Map(maps) => {
                for map in maps.records() {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn load(name: &str) -> ReadState {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../hollow-native/tests/data")
            .join(name);
        let file = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        ReadState::read_snapshot(file).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    /// The digests and value counts `bench --workload read-all` of the
    /// Java and Go drivers report for these snapshots.
    #[test]
    fn read_all_digest_matches_java_and_go() {
        for (name, digest, values) in [
            ("edge-dedup-snapshot-1.blob", 7_444_841_885_158_217_024, 21),
            (
                "spike-mixed-snapshot-1.blob",
                9_853_099_743_502_953_425,
                240,
            ),
        ] {
            assert_eq!(read_all(&load(name)), (digest, values), "{name}");
        }
    }
}
