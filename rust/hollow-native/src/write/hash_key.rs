// SPDX-License-Identifier: Apache-2.0

//! Where a set's elements and a map's keys go in their hash tables: by the
//! element's ordinal, or, for a type with a hash key, by Java's write-side
//! key hash (`HollowWriteStateEnginePrimaryKeyHasher`) over the serialized
//! values of the key's fields: `hash = hash * 31 ^ hashInt(fieldHash)` over
//! the key's paths. These hashes are visible in blobs: a consumer looks a
//! key up in the bucket its hash names.
//!
//! Key paths are resolved by the crate's one resolver
//! ([`crate::schema::path`]), here over the write state's schemas: a path
//! follows reference fields and, unless it ends in `!`, expands a final
//! reference into the referenced type's only field or its single-field
//! primary key. A path through a type that is not registered cannot be
//! bound; Java then falls back to ordinal hashing, and so does this. A
//! path whose expansion never ends (a type that refers to itself) is an
//! error, where Java overflows its stack.
//!
//! Java's hasher cannot hash a null `string`, `bytes` or reference field
//! (`parity/README.md`, "Upstream behaviour worth knowing"); here, as in
//! Go, they hash as 0.

use std::collections::HashMap;

use super::ordinal_map::Frozen;
use super::record::{self, Kind};
use super::types::TypeState;
use crate::encoding::hash::{hash_bytes, hash_int};
use crate::encoding::varint::NULL;
use crate::schema::Schema;
use crate::schema::path::{self, PathError, PathRules, StepKind};

/// One field of a bound key path: the records of the object type it is read
/// from, their field kinds, and the field's position.
struct Step<'a> {
    records: &'a Frozen,
    kinds: &'a [Kind],
    field: usize,
}

/// The key hasher of a hashed set or map type.
pub(super) struct KeyHasher<'a> {
    paths: Vec<Vec<Step<'a>>>,
}

/// Resolves the key path `path` from the type `root` over the schemas
/// `lookup` finds (of which there are `type_count`), by the rules of keys;
/// returns its steps as (type name, field position).
pub(super) fn resolve_key<'s>(
    lookup: impl Fn(&str) -> Option<&'s Schema>,
    type_count: usize,
    root: &str,
    path: &str,
) -> Result<Vec<(&'s str, usize)>, PathError> {
    if path.is_empty() || path == "!" {
        return Err(PathError::Invalid(format!("key {root}: empty field path")));
    }
    let steps =
        path::resolve(lookup, type_count, root, path, PathRules::KEY).map_err(|err| match err {
            PathError::Invalid(why) => PathError::Invalid(format!("key {root}.{path}: {why}")),
            not_bindable => not_bindable,
        })?;
    // Key paths have field steps only.
    Ok(steps
        .iter()
        .filter_map(|step| match step.kind {
            StepKind::Field(i) => Some((step.type_name(), i)),
            _ => None,
        })
        .collect())
}

impl<'a> KeyHasher<'a> {
    /// The hasher of the hash key `key` of a set or map whose elements (keys)
    /// are of type `element`, bound to the frozen `types`; `None` when the
    /// key is empty or cannot be bound.
    ///
    /// # Errors
    ///
    /// The reason a path is not valid.
    pub(super) fn new(
        types: &HashMap<&str, &'a TypeState>,
        element: &str,
        key: &[String],
    ) -> Result<Option<KeyHasher<'a>>, String> {
        if key.is_empty() {
            return Ok(None);
        }
        let lookup = |name: &str| types.get(name).map(|t| &t.info.schema);
        let mut paths = Vec::with_capacity(key.len());
        for path in key {
            let steps = match resolve_key(lookup, types.len(), element, path) {
                Ok(steps) => steps,
                Err(PathError::NotBindable(_)) => return Ok(None),
                Err(PathError::Invalid(why)) => return Err(why),
            };
            let mut bound = Vec::with_capacity(steps.len());
            for (type_name, field) in steps {
                let Some(t) = types.get(type_name) else {
                    return Ok(None);
                };
                let Some(records) = t.frozen.as_ref() else {
                    return Ok(None);
                };
                bound.push(Step {
                    records,
                    kinds: &t.info.kinds,
                    field,
                });
            }
            paths.push(bound);
        }
        Ok(Some(KeyHasher { paths }))
    }

    /// The key hash of the element record at `ordinal`.
    pub(super) fn hash(&self, ordinal: u32) -> i32 {
        let mut hash = 0i32;
        for path in &self.paths {
            hash = hash.wrapping_mul(31) ^ hash_path(path, ordinal);
        }
        hash
    }
}

/// The record holding a step's field, and the field's position in it.
fn field_at<'r>(step: &Step<'r>, ordinal: u32) -> Option<(&'r [u8], usize)> {
    let rec = step.records.record(ordinal)?;
    let pos = step.kinds[..step.field]
        .iter()
        .fold(0, |pos, &k| record::skip_field(rec, pos, k));
    Some((rec, pos))
}

fn hash_path(path: &[Step<'_>], mut ordinal: u32) -> i32 {
    let Some((last, through)) = path.split_last() else {
        return hash_int(0);
    };
    for step in through {
        match field_at(step, ordinal) {
            Some((rec, pos)) if rec[pos] != NULL => {
                ordinal = record::read_var(rec, &mut { pos }) as u32;
            }
            _ => return hash_int(0),
        }
    }
    match field_at(last, ordinal) {
        Some((rec, pos)) => hash_int(field_hash(last.kinds[last.field], rec, pos)),
        None => hash_int(0),
    }
}

/// The hash of one serialized field value, as Java's hasher computes it
/// (`HollowWriteStateEnginePrimaryKeyHasher.fieldHashCode`).
fn field_hash(kind: Kind, rec: &[u8], mut pos: usize) -> i32 {
    match kind {
        Kind::Boolean => match rec[pos] {
            NULL => 0,
            1 => 1231,
            _ => 1237,
        },
        Kind::Float => {
            let mut b = [0; 4];
            b.copy_from_slice(&rec[pos..pos + 4]);
            u32::from_be_bytes(b) as i32
        }
        Kind::Double => {
            let mut b = [0; 8];
            b.copy_from_slice(&rec[pos..pos + 8]);
            let bits = u64::from_be_bytes(b);
            (bits ^ (bits >> 32)) as i32
        }
        _ if rec[pos] == NULL => 0,
        Kind::Int => record::zigzag_decode_int(record::read_var(rec, &mut pos) as u32),
        Kind::Long => {
            let l = record::zigzag_decode_long(record::read_var(rec, &mut pos)) as u64;
            (l ^ (l >> 32)) as i32
        }
        Kind::String => {
            let n = record::read_var(rec, &mut pos) as usize;
            let (end, mut h) = (pos + n, 0i32);
            while pos < end {
                let unit = record::read_var(rec, &mut pos) as i32;
                h = h.wrapping_mul(31).wrapping_add(unit);
            }
            h
        }
        Kind::Bytes => {
            let n = record::read_var(rec, &mut pos) as usize;
            hash_bytes(&rec[pos..pos + n])
        }
        Kind::Reference => record::read_var(rec, &mut pos) as i32,
    }
}
