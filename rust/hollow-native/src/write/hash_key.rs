// SPDX-License-Identifier: Apache-2.0

//! Where a set's elements and a map's keys go in their hash tables: by the
//! element's ordinal, or, for a type with a hash key, by Java's write-side
//! key hash (`HollowWriteStateEnginePrimaryKeyHasher`) over the serialized
//! values of the key's fields: `hash = hash * 31 ^ hashInt(fieldHash)` over
//! the key's paths. These hashes are visible in blobs: a consumer looks a
//! key up in the bucket its hash names.
//!
//! Key paths are bound with the rules of the read side's unique keys
//! ([`crate::read`], `path.rs`), here over the write state's schemas: a path
//! follows reference fields and, unless it ends in `!`, expands a final
//! reference into the referenced type's only field or its single-field
//! primary key. A path through a type that is not registered cannot be
//! bound; Java then falls back to ordinal hashing, and so does this.
//!
//! Java's hasher cannot hash a null `string`, `bytes` or reference field
//! (`parity/README.md`, "Upstream behaviour worth knowing"); here, as in
//! Go, they hash as 0.

use super::ordinal_map::Frozen;
use super::record::{self, Kind};
use super::types::TypeState;
use crate::encoding::hash::{hash_bytes, hash_int};
use crate::encoding::varint::NULL;
use crate::schema::{FieldType, Schema};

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

/// Why a key path cannot be bound.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum PathError {
    /// A type it crosses is not registered: Java falls back to ordinals.
    NotBindable,
    /// The path does not name a field, steps into a value, or cannot be
    /// expanded.
    Invalid(String),
}

/// Binds the key path `path` from the type `root`, returning its steps as
/// (type name, field position).
pub(super) fn resolve<'s>(
    lookup: &impl Fn(&str) -> Option<&'s Schema>,
    root: &str,
    path: &str,
) -> Result<Vec<(&'s str, usize)>, PathError> {
    let (path, auto_expand) = match path.strip_suffix('!') {
        Some(p) => (p, false),
        None => (path, true),
    };
    if path.is_empty() {
        return Err(PathError::Invalid(format!("key {root}: empty field path")));
    }
    let invalid = |why: String| PathError::Invalid(format!("key {root}.{path}: {why}"));
    let mut steps = Vec::new();
    let mut segment_type: &str = root;
    let segments: Vec<&str> = path.split('.').collect();
    let mut last_type: Option<&'s FieldType> = None;
    for (i, segment) in segments.iter().enumerate() {
        let schema = lookup(segment_type).ok_or(PathError::NotBindable)?;
        let Schema::Object(object) = schema else {
            return Err(invalid(format!("{segment_type} is not an object type")));
        };
        let Some(position) = object.fields().iter().position(|f| f.name() == *segment) else {
            return Err(invalid(format!(
                "type {segment_type} has no field {segment}"
            )));
        };
        let field = &object.fields()[position];
        steps.push((object.name(), position));
        last_type = Some(field.field_type());
        match field.field_type().referenced_type() {
            Some(target) => segment_type = target,
            None if i + 1 < segments.len() => {
                return Err(invalid(format!("field {segment} is not a reference")));
            }
            None => {}
        }
    }
    while auto_expand && matches!(last_type, Some(FieldType::Reference(_))) {
        let schema = lookup(segment_type).ok_or(PathError::NotBindable)?;
        let Schema::Object(object) = schema else {
            return Err(invalid(format!("cannot expand into {segment_type}")));
        };
        if object.fields().len() == 1 {
            let field = &object.fields()[0];
            steps.push((object.name(), 0));
            last_type = Some(field.field_type());
            if let Some(target) = field.field_type().referenced_type() {
                segment_type = target;
            }
        } else if let Some([key]) = object.primary_key() {
            steps.extend(resolve(lookup, object.name(), key)?);
            return Ok(steps);
        } else {
            return Err(invalid(format!("cannot expand into {segment_type}")));
        }
    }
    Ok(steps)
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
        types: &[&'a TypeState],
        element: &str,
        key: &[String],
    ) -> Result<Option<KeyHasher<'a>>, String> {
        if key.is_empty() {
            return Ok(None);
        }
        let find = |name: &str| types.iter().copied().find(|t| t.name() == name);
        let lookup = |name: &str| find(name).map(|t| &t.info.schema);
        let mut paths = Vec::with_capacity(key.len());
        for path in key {
            let steps = match resolve(&lookup, element, path) {
                Ok(steps) => steps,
                Err(PathError::NotBindable) => return Ok(None),
                Err(PathError::Invalid(why)) => return Err(why),
            };
            let mut bound = Vec::with_capacity(steps.len());
            for (type_name, field) in steps {
                let Some(t) = find(type_name) else {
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
        Kind::Int => record::unzigzag_int(record::read_var(rec, &mut pos) as u32),
        Kind::Long => {
            let l = record::unzigzag_long(record::read_var(rec, &mut pos)) as u64;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::parse_all;

    fn bind(text: &str, root: &str, path: &str) -> Result<Vec<(String, usize)>, PathError> {
        let schemas = parse_all(text).unwrap();
        let lookup = |name: &str| schemas.iter().find(|s| s.name() == name);
        resolve(&lookup, root, path)
            .map(|steps| steps.into_iter().map(|(t, f)| (t.to_owned(), f)).collect())
    }

    const MODEL: &str = "
        Movie @PrimaryKey(id) { long id; String title; Country country; }
        String { string value; }
        Country @PrimaryKey(code) { String code; int population; }
        Pair { int a; int b; }
        Holder { Pair pair; }
    ";

    #[test]
    fn paths_follow_references_and_expand() {
        let s = |t: &str, f| (t.to_owned(), f);
        assert_eq!(bind(MODEL, "Movie", "id"), Ok(vec![s("Movie", 0)]));
        // A reference expands into a single-field type.
        assert_eq!(
            bind(MODEL, "Movie", "title"),
            Ok(vec![s("Movie", 1), s("String", 0)])
        );
        // ... and into a single-field primary key, recursively.
        assert_eq!(
            bind(MODEL, "Movie", "country"),
            Ok(vec![s("Movie", 2), s("Country", 0), s("String", 0)])
        );
        // "!" stops the expansion.
        assert_eq!(bind(MODEL, "Movie", "title!"), Ok(vec![s("Movie", 1)]));
        assert_eq!(
            bind(MODEL, "Movie", "country.population"),
            Ok(vec![s("Movie", 2), s("Country", 1)])
        );
    }

    #[test]
    fn bad_paths() {
        assert!(matches!(
            bind(MODEL, "Movie", "nope"),
            Err(PathError::Invalid(_))
        ));
        assert!(matches!(
            bind(MODEL, "Movie", "id.x"),
            Err(PathError::Invalid(_))
        ));
        assert!(matches!(
            bind(MODEL, "Holder", "pair"),
            Err(PathError::Invalid(_))
        ));
        assert!(matches!(
            bind(MODEL, "Movie", ""),
            Err(PathError::Invalid(_))
        ));
        assert_eq!(bind(MODEL, "Nobody", "id"), Err(PathError::NotBindable));
        assert_eq!(
            bind("A { B b; }", "A", "b"),
            Err(PathError::NotBindable),
            "expanding into a type that is not registered"
        );
    }
}
