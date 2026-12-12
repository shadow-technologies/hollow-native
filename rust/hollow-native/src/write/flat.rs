// SPDX-License-Identifier: Apache-2.0

//! Flat records (Java's `FlatRecord`): a record together with every record
//! it refers to, encoded independently of any write state, which a
//! [`Mutations`](super::Mutations) carries until it is applied. A
//! [`Writer`](super::Writer) builds one when it writes for a mutation
//! rather than into a state; its ordinals are then positions in the flat
//! record, which adding it to the state remaps.

use std::sync::Arc;

use super::record::{self, Kind};
use super::types::TypeInfo;
use super::{Error, Ordinal};
use crate::schema::Schema;

/// One record of a flat record: its type and where its bytes are.
pub(super) struct FlatEntry {
    pub(super) info: Arc<TypeInfo>,
    start: usize,
    end: usize,
}

/// A record and the records it refers to, each referenced record before
/// the records that refer to it; references are positions in the flat
/// record.
pub(super) struct FlatRecord {
    entries: Box<[FlatEntry]>,
    data: Box<[u8]>,
    /// The position of the record the mutation changes.
    top: usize,
}

impl FlatRecord {
    /// The records, in the order they were added.
    pub(super) fn entries(&self) -> &[FlatEntry] {
        &self.entries
    }

    /// The bytes of the record at `position`.
    pub(super) fn record(&self, position: usize) -> &[u8] {
        let e = &self.entries[position];
        &self.data[e.start..e.end]
    }

    /// The position of the record the mutation changes.
    pub(super) fn top(&self) -> usize {
        self.top
    }

    /// The bytes of the record at `position` if it is a record of
    /// `type_name`.
    pub(super) fn record_of(&self, type_name: &str, position: u32) -> Option<&[u8]> {
        let e = self.entries.get(position as usize)?;
        (e.info.name() == type_name).then(|| &self.data[e.start..e.end])
    }
}

/// The records a writer added for a mutation so far.
#[derive(Default)]
pub(super) struct FlatBuilder {
    entries: Vec<FlatEntry>,
    data: Vec<u8>,
}

impl FlatBuilder {
    /// Appends a serialized record of the type `info` and returns its
    /// position, after checking that every reference names a record added
    /// before of the referenced type.
    pub(super) fn add(&mut self, info: &Arc<TypeInfo>, rec: &[u8]) -> Result<Ordinal, Error> {
        let mut bad = None;
        for_each_reference(&info.schema, &info.kinds, rec, |target, ordinal| {
            let ok = self
                .entries
                .get(ordinal as usize)
                .is_some_and(|e| e.info.name() == target);
            if !ok && bad.is_none() {
                bad = Some(ordinal);
            }
        });
        if let Some(ordinal) = bad {
            return Err(Error::MutationReference {
                type_name: info.name().to_owned(),
                ordinal,
            });
        }
        let start = self.data.len();
        self.data.extend_from_slice(rec);
        self.entries.push(FlatEntry {
            info: info.clone(),
            start,
            end: self.data.len(),
        });
        Ok((self.entries.len() - 1) as Ordinal)
    }

    /// The flat record whose changed record is at `top`.
    pub(super) fn finish(self, top: Ordinal) -> Result<FlatRecord, Error> {
        let Some(entry) = self.entries.get(top as usize) else {
            return Err(Error::MutationReference {
                type_name: "(mutation)".to_owned(),
                ordinal: top,
            });
        };
        if !matches!(entry.info.schema, Schema::Object(_)) {
            return Err(Error::WrongKind {
                type_name: entry.info.name().to_owned(),
                expected: crate::schema::SchemaKind::Object,
                found: entry.info.schema.kind(),
            });
        }
        Ok(self.reachable_from(top as usize))
    }

    /// The flat record of the records `top` reaches, itself included, in
    /// their order, with references renumbered: a record the writer added
    /// beside the changed one, or after it, belongs to no key, and adding
    /// it to the state would leave a record nothing removes. References
    /// point backwards only ([`add`](Self::add) checks it), so one pass
    /// from `top` down finds them.
    fn reachable_from(self, top: usize) -> FlatRecord {
        let mut reached = vec![false; top + 1];
        reached[top] = true;
        for i in (0..=top).rev() {
            if !reached[i] {
                continue;
            }
            let e = &self.entries[i];
            for_each_reference(
                &e.info.schema,
                &e.info.kinds,
                &self.data[e.start..e.end],
                |_, o| reached[o as usize] = true,
            );
        }
        if self.entries.len() == top + 1 && reached.iter().all(|&r| r) {
            return FlatRecord {
                entries: self.entries.into_boxed_slice(),
                data: self.data.into_boxed_slice(),
                top,
            };
        }
        let mut position = vec![0 as Ordinal; top + 1];
        let mut entries = Vec::with_capacity(top + 1);
        let mut data = Vec::with_capacity(self.data.len());
        for (i, e) in self.entries.iter().enumerate().take(top + 1) {
            if !reached[i] {
                continue;
            }
            position[i] = entries.len() as Ordinal;
            let start = data.len();
            remap(
                &e.info.schema,
                &e.info.kinds,
                &self.data[e.start..e.end],
                &mut data,
                |_, o| position[o as usize],
            );
            entries.push(FlatEntry {
                info: e.info.clone(),
                start,
                end: data.len(),
            });
        }
        let top = entries.len() - 1;
        FlatRecord {
            entries: entries.into_boxed_slice(),
            data: data.into_boxed_slice(),
            top,
        }
    }
}

/// The types a type's records point at, one per reference slot: each
/// reference field of an object, the element of a list or set, the key and
/// the value of a map.
pub(super) fn reference_slots(schema: &Schema) -> Vec<&str> {
    match schema {
        Schema::Object(o) => o
            .fields()
            .iter()
            .filter_map(|f| f.field_type().referenced_type())
            .collect(),
        Schema::List(l) => vec![l.element_type()],
        Schema::Set(s) => vec![s.element_type()],
        Schema::Map(m) => vec![m.key_type(), m.value_type()],
    }
}

/// Calls `f` with the referenced type's name and the ordinal of every
/// non-null reference of a serialized record.
pub(super) fn for_each_reference<'s>(
    schema: &'s Schema,
    kinds: &[Kind],
    rec: &[u8],
    mut f: impl FnMut(&'s str, Ordinal),
) {
    for_each_slot(schema, kinds, rec, |slot, ordinal| {
        let target = match schema {
            Schema::Object(o) => o
                .fields()
                .iter()
                .filter_map(|f| f.field_type().referenced_type())
                .nth(slot),
            Schema::List(l) => Some(l.element_type()),
            Schema::Set(s) => Some(s.element_type()),
            Schema::Map(m) => Some(if slot == 0 {
                m.key_type()
            } else {
                m.value_type()
            }),
        };
        if let Some(target) = target {
            f(target, ordinal);
        }
    });
}

/// Calls `f` with the slot (see [`reference_slots`]) and the ordinal of
/// every non-null reference of a serialized record.
pub(super) fn for_each_slot(
    schema: &Schema,
    kinds: &[Kind],
    rec: &[u8],
    mut f: impl FnMut(usize, Ordinal),
) {
    match schema {
        Schema::Object(_) => {
            let (mut pos, mut slot) = (0, 0);
            for &kind in kinds {
                if kind == Kind::Reference {
                    if rec[pos] != crate::encoding::varint::NULL {
                        let mut p = pos;
                        f(slot, record::read_var(rec, &mut p) as Ordinal);
                    }
                    slot += 1;
                }
                pos = record::skip_field(rec, pos, kind);
            }
        }
        Schema::List(_) => record::list_elements(rec).for_each(|e| f(0, e)),
        Schema::Set(_) => record::set_elements(rec).for_each(|e| f(0, e)),
        Schema::Map(_) => record::map_entries(rec).for_each(|(k, v)| {
            f(0, k);
            f(1, v);
        }),
    }
}

/// Appends `rec` to `out` with each reference replaced by `lookup(slot,
/// ordinal)`, re-sorting sets and maps, which are stored in ordinal order;
/// returns whether a reference changed.
pub(super) fn remap(
    schema: &Schema,
    kinds: &[Kind],
    rec: &[u8],
    out: &mut Vec<u8>,
    mut lookup: impl FnMut(usize, Ordinal) -> Ordinal,
) -> bool {
    let mut changed = false;
    let mut map = |slot: usize, ordinal: Ordinal| {
        let to = lookup(slot, ordinal);
        changed |= to != ordinal;
        to
    };
    match schema {
        Schema::Object(_) => {
            let (mut pos, mut slot) = (0, 0);
            for &kind in kinds {
                let end = record::skip_field(rec, pos, kind);
                if kind == Kind::Reference {
                    if rec[pos] == crate::encoding::varint::NULL {
                        out.push(crate::encoding::varint::NULL);
                    } else {
                        let mut p = pos;
                        let ordinal = record::read_var(rec, &mut p) as Ordinal;
                        record::push_var(out, u64::from(map(slot, ordinal)));
                    }
                    slot += 1;
                } else {
                    out.extend_from_slice(&rec[pos..end]);
                }
                pos = end;
            }
        }
        Schema::List(_) => {
            let elements: Vec<Ordinal> = record::list_elements(rec).map(|e| map(0, e)).collect();
            record::push_list(out, &elements);
        }
        Schema::Set(_) => {
            let mut elements: Vec<Ordinal> = record::set_elements(rec).map(|e| map(0, e)).collect();
            record::push_set(out, &mut elements);
        }
        Schema::Map(_) => {
            let mut entries: Vec<(Ordinal, Ordinal)> = record::map_entries(rec)
                .map(|(k, v)| (map(0, k), map(1, v)))
                .collect();
            record::push_map(out, &mut entries);
        }
    }
    changed
}
