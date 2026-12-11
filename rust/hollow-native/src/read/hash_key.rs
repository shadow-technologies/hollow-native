// SPDX-License-Identifier: Apache-2.0

//! The hash keys of set and map types, bound to the object states of one
//! state: Java's `HollowPrimaryKeyValueDeriver` as `HollowSetTypeReadState`
//! and `HollowMapTypeReadState` hold it, and the hashes of
//! `SetMapKeyHasher`.
//!
//! A set (map) type with a hash key places each element (entry) in the
//! bucket chosen by the hash of the element's (key's) key fields. Those
//! hashes are in the blob: a lookup must compute them bit for bit as Java's
//! producer did, or it probes the wrong buckets.
//!
//! [`bind_hash_keys`] binds the key of every set and map state of a state
//! to the object states its paths read, once per state.

use std::sync::Arc;

use super::object::{FieldKind, NULL_DOUBLE_BITS, NULL_FLOAT_BITS};
use super::path::{self, KeyPath, PathRules};
use super::{Converted, Key, MapState, ObjectRecord, Ordinal, SetState, TypeState};
use crate::encoding::hash::{hash_bytes, hash_int, java_string_hash};
use crate::schema::FieldType;

/// A hash key bound to the object states of one state.
#[derive(Clone, Debug)]
pub(crate) struct HashKey {
    /// One per key field, in key order.
    paths: Box<[KeyPath]>,
    /// The type of each key field.
    types: Box<[FieldType]>,
}

/// How the declared hash key of a set or map state is bound.
#[derive(Clone, Debug, Default)]
pub(crate) enum Binding {
    /// Not bound yet: the state was built and [`bind_hash_keys`] has not
    /// seen it, or its type declares no hash key. Lookups by key find
    /// nothing, and by ordinal scan.
    #[default]
    Pending,
    /// The key crosses a type the state does not hold, or does not resolve:
    /// Java has no key deriver either.
    Unbound,
    /// The key, bound.
    Bound(HashKey),
}

impl Binding {
    /// Binds the key `paths` of a set (map) whose elements (keys) are of
    /// type `keyed_type` to `types`, sorted by name.
    fn bind(types: &[TypeState], keyed_type: &str, paths: &[String]) -> Binding {
        let bound = paths
            .iter()
            .map(|p| {
                path::resolve(types, keyed_type, p, PathRules::KEY)
                    .ok()
                    .and_then(|segments| KeyPath::new(&segments))
            })
            .collect::<Option<Box<[KeyPath]>>>();
        match bound {
            Some(paths) => {
                let types = paths.iter().map(|p| p.field_type().clone()).collect();
                Binding::Bound(HashKey { paths, types })
            }
            None => Binding::Unbound,
        }
    }

    /// The key, when it is bound.
    #[inline]
    pub(crate) fn key(&self) -> Option<&HashKey> {
        match self {
            Binding::Bound(key) => Some(key),
            _ => None,
        }
    }

    /// Whether binding again to `types` would give this binding: every
    /// state the key reads is the state of its type in `types`. An unbound
    /// key is bound again, which is cheap: its paths stop at the first
    /// missing type.
    fn is_bound_to(&self, types: &[TypeState]) -> bool {
        match self {
            Binding::Bound(key) => key.paths.iter().all(|p| p.is_bound_to(types)),
            Binding::Pending | Binding::Unbound => false,
        }
    }
}

/// Binds the hash key of every set and map state of `types` (a state's
/// type states, sorted by name) to the object states of `types`, where it
/// is not bound to them yet; every other type state is left as it is,
/// pointer-identical.
///
/// A set or map state whose binding is missing or out of date (it reads an
/// object state that `types` no longer holds) is bound in place when
/// nothing else holds it, and otherwise replaced by a shallow copy that
/// shares its shards. Checking a bound key is a binary search and a pointer
/// comparison per object state its paths read: when nothing changed, this
/// allocates nothing.
///
/// The loader calls it once the type states of a snapshot are read; delta
/// application calls it once the type states of the new state are final,
/// before the state is built.
pub(crate) fn bind_hash_keys(types: &mut [TypeState]) {
    let mut rebound = Vec::new();
    for (i, t) in types.iter().enumerate() {
        let (current, keyed_type, paths) = match t {
            TypeState::Set(set) => (
                &set.binding,
                set.schema().element_type(),
                set.schema().hash_key(),
            ),
            TypeState::Map(map) => (
                &map.binding,
                map.schema().key_type(),
                map.schema().hash_key(),
            ),
            TypeState::Object(_) | TypeState::List(_) => continue,
        };
        let Some(paths) = paths else { continue };
        if current.is_bound_to(types) {
            continue;
        }
        let binding = Binding::bind(types, keyed_type, paths);
        if matches!((current, &binding), (Binding::Unbound, Binding::Unbound)) {
            continue;
        }
        rebound.push((i, binding));
    }
    for (i, binding) in rebound {
        match &mut types[i] {
            TypeState::Set(set) => match Arc::get_mut(set) {
                Some(set) => set.binding = binding,
                None => *set = Arc::new(set.with_binding(binding)),
            },
            TypeState::Map(map) => match Arc::get_mut(map) {
                Some(map) => map.binding = binding,
                None => *map = Arc::new(map.with_binding(binding)),
            },
            TypeState::Object(_) | TypeState::List(_) => {}
        }
    }
}

/// The hash of a key field's value before Java's final mix, as
/// `SetMapKeyHasher` takes it: the value's Java `hashCode`.
mod field_hash {
    pub(super) fn long(v: i64) -> i32 {
        (v ^ ((v as u64) >> 32) as i64) as i32
    }

    pub(super) fn boolean(v: bool) -> i32 {
        if v { 1231 } else { 1237 }
    }

    pub(super) fn float_bits(bits: u32) -> i32 {
        bits as i32
    }

    pub(super) fn double_bits(bits: u64) -> i32 {
        long(bits as i64)
    }
}

/// Folds a key field's hash into a key's hash, as `SetMapKeyHasher` does.
#[inline]
fn fold(h: i32, field_hash: i32) -> i32 {
    h.wrapping_mul(31) ^ hash_int(field_hash)
}

impl HashKey {
    /// The types of the key fields.
    pub(crate) fn types(&self) -> &[FieldType] {
        &self.types
    }

    /// The hash of a lookup key, as Java's `SetMapKeyHasher` hashes the
    /// values given to `findElement`; `None` when the key cannot match: the
    /// wrong number of values, a value that does not convert, or a null.
    #[inline]
    pub(crate) fn key_hash<K: Key + ?Sized>(&self, key: &K) -> Option<i32> {
        if key.field_count() != self.paths.len() {
            return None;
        }
        let mut h = 0;
        for (i, path) in self.paths.iter().enumerate() {
            let field_hash = match key.field(i).convert(FieldKind::of(path.field_type()))? {
                Converted::Int(v) | Converted::Ref(v) => v,
                Converted::Long(v) => field_hash::long(v),
                Converted::Bool(v) => field_hash::boolean(v),
                Converted::Float(v) => field_hash::float_bits(v.to_bits()),
                Converted::Double(v) => field_hash::double_bits(v.to_bits()),
                Converted::Str(s) => java_string_hash(s),
                Converted::Bytes(b) => hash_bytes(b),
                Converted::Null => return None,
            };
            h = fold(h, field_hash);
        }
        Some(h)
    }

    /// Whether the key fields of the record at `ordinal` (an element, or a
    /// map key) equal `key`, as Java's `keyMatches` compares them:
    /// integers and references by value, a null `int`, `long` or reference
    /// field reading as `i32::MIN`, `i64::MIN` or -1 (a quirk Java has);
    /// `float` and `double` with `==` (NaN and null match nothing, -0
    /// equals 0); a null `boolean`, `string` or `bytes` field matches
    /// nothing, nor does a field behind a null reference. `key` has as many
    /// values as the key has fields.
    #[inline]
    pub(crate) fn matches<K: Key + ?Sized>(&self, key: &K, ordinal: Ordinal) -> bool {
        self.paths.iter().enumerate().all(|(i, path)| {
            let kind = FieldKind::of(path.field_type());
            let Some(want) = key.field(i).convert(kind) else {
                return false;
            };
            path.reach(ordinal)
                .is_some_and(|(record, field)| field_matches(record, field, want))
        })
    }

    /// The bucket hash of the record at `ordinal` (an element, or a map
    /// key): its key fields hashed as Java's producer hashes them
    /// (`HollowWriteStateEnginePrimaryKeyHasher`). A null field, or one
    /// behind a null reference, hashes as 0, but for a null `float` or
    /// `double`, which hashes its null bits.
    pub(crate) fn record_hash(&self, ordinal: Ordinal) -> i32 {
        self.paths.iter().fold(0, |h, path| {
            let field_hash = path
                .reach(ordinal)
                .map_or(0, |(record, field)| stored_field_hash(record, field, path));
            fold(h, field_hash)
        })
    }
}

/// Whether field `field` of `record` matches the lookup value `want`.
#[inline]
fn field_matches(record: ObjectRecord<'_>, field: usize, want: Converted<'_>) -> bool {
    match want {
        Converted::Int(v) => record.read_int(field).unwrap_or(i32::MIN) == v,
        Converted::Long(v) => record.read_long(field).unwrap_or(i64::MIN) == v,
        Converted::Ref(v) => record.read_ref(field).map_or(-1, |o| o as i32) == v,
        Converted::Bool(v) => record.read_bool(field) == Some(v),
        Converted::Float(v) => record.read_float(field).is_some_and(|f| f == v),
        Converted::Double(v) => record.read_double(field).is_some_and(|d| d == v),
        Converted::Str(s) => record.read_str(field).is_some_and(|stored| stored == *s),
        Converted::Bytes(b) => record.read_bytes(field) == Some(b),
        Converted::Null => false,
    }
}

/// The producer's hash of a stored key field, before the final mix.
fn stored_field_hash(record: ObjectRecord<'_>, field: usize, path: &KeyPath) -> i32 {
    match path.field_type() {
        FieldType::Int => record.read_int(field).unwrap_or(0),
        FieldType::Long => record.read_long(field).map_or(0, field_hash::long),
        FieldType::Boolean => record.read_bool(field).map_or(0, field_hash::boolean),
        FieldType::Float => field_hash::float_bits(
            record
                .read_float(field)
                .map_or(NULL_FLOAT_BITS, f32::to_bits),
        ),
        FieldType::Double => field_hash::double_bits(
            record
                .read_double(field)
                .map_or(NULL_DOUBLE_BITS, f64::to_bits),
        ),
        FieldType::String => record
            .read_str(field)
            .map_or(0, |s| java_string_hash_units(s.code_units())),
        FieldType::Bytes => record.read_bytes(field).map_or(0, hash_bytes),
        FieldType::Reference(_) => record.read_ref(field).map_or(0, |o| o as i32),
    }
}

/// Java's `String.hashCode` over UTF-16 code units.
fn java_string_hash_units(units: impl Iterator<Item = u16>) -> i32 {
    units.fold(0i32, |h, unit| {
        h.wrapping_mul(31).wrapping_add(i32::from(unit))
    })
}

impl SetState {
    /// A copy of this state, sharing its shards, with another binding.
    fn with_binding(&self, binding: Binding) -> SetState {
        SetState {
            coll: self.coll.clone(),
            binding,
        }
    }
}

impl MapState {
    /// A copy of this state, sharing its shards, with another binding.
    fn with_binding(&self, binding: Binding) -> MapState {
        MapState {
            coll: self.coll.clone(),
            binding,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `java_string_hash` over a `&str` and over stored code units agree,
    /// surrogate pairs included.
    #[test]
    fn string_hashes_agree() {
        for s in ["", "a", "Best Actor", "héllo", "日本語", "emoji 😀"] {
            assert_eq!(
                java_string_hash(s),
                java_string_hash_units(s.encode_utf16())
            );
        }
    }

    /// `Long.hashCode`, `Double.hashCode` by bits, `Boolean.hashCode`.
    #[test]
    fn field_hashes_are_javas() {
        assert_eq!(field_hash::long(1), 1);
        assert_eq!(field_hash::long(-1), 0);
        assert_eq!(field_hash::long(1 << 32), 1);
        assert_eq!(field_hash::long(i64::MIN), i32::MIN);
        assert_eq!(field_hash::double_bits(1.5f64.to_bits()), 1_073_217_536);
        assert_eq!(field_hash::boolean(true), 1231);
        assert_eq!(field_hash::boolean(false), 1237);
    }
}
