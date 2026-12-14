// SPDX-License-Identifier: Apache-2.0

//! Retain a bounded set of versions and compare records of an object type.
//!
//! [`diff_objects`] compares even unrelated snapshots. For all object types,
//! use [`crate::diff::objects`]. If you only need added and removed ordinals
//! on a single delta chain, [`ReadState::changes_since`] is cheaper.
//!
//! ```
//! use hollow_native::{history::History, read::ReadState};
//! use std::num::NonZeroUsize;
//!
//! # let blob = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/edge-dedup-snapshot-1.blob"));
//! # let state = ReadState::read_snapshot(&blob[..])?;
//! let mut versions = History::new(NonZeroUsize::new(5).unwrap());
//! versions.record(1, ReadState::empty());
//! versions.record(2, state.clone());
//! let movies = versions.diff_objects(1, 2, "Movie")?;
//! assert!(!movies.added.is_empty());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod content;

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::num::NonZeroUsize;

use crate::read::path::{self, KeyPath, PathRules};
use crate::read::{ObjectState, Ordinal, ReadState};
use content::{Content, Value};

/// A collection of states, ordered by insertion. Each retained state keeps
/// its data alive, including the shards it shares with other versions. This
/// is a bound on the number of versions, not on their memory footprint.
pub struct History {
    capacity: NonZeroUsize,
    states: VecDeque<(i64, ReadState)>,
}

impl History {
    /// Retain at most `capacity` distinct versions.
    pub fn new(capacity: NonZeroUsize) -> Self {
        Self {
            capacity,
            states: VecDeque::new(),
        }
    }

    /// Append a version, evicting the oldest when full. Recording an
    /// existing version replaces it and moves it to the back.
    pub fn record(&mut self, version: i64, state: ReadState) {
        if let Some(i) = self.states.iter().position(|(v, _)| *v == version) {
            self.states.remove(i);
        } else if self.states.len() == self.capacity.get() {
            self.states.pop_front();
        }
        self.states.push_back((version, state));
    }

    /// Retained versions in insertion order, oldest first.
    pub fn versions(&self) -> impl DoubleEndedIterator<Item = i64> + ExactSizeIterator + '_ {
        self.states.iter().map(|(v, _)| *v)
    }

    /// The retained state for a version, if present.
    pub fn get(&self, version: i64) -> Option<&ReadState> {
        self.states
            .iter()
            .find(|(v, _)| *v == version)
            .map(|(_, s)| s)
    }

    /// Compare one object type between two retained versions, in either
    /// direction. See [`diff_objects`] for the matching rules.
    pub fn diff_objects(
        &self,
        before: i64,
        after: i64,
        type_name: &str,
    ) -> Result<TypeChange, Error> {
        let state = |v| self.get(v).ok_or(Error::MissingVersion(v));
        diff_objects(state(before)?, state(after)?, type_name)
    }
}

/// A comparison could not be completed.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The requested version is not in this history.
    MissingVersion(i64),
    /// Neither state has the requested object type.
    MissingType(String),
    /// A referenced type or ordinal is unavailable, e.g. after filtering.
    MissingRecord(String, Ordinal),
    /// Following references encountered a record already on the path.
    Cycle(String, Ordinal),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingVersion(v) => write!(f, "version {v} is not retained"),
            Self::MissingType(t) => write!(f, "neither state has object type {t}"),
            Self::MissingRecord(t, o) => write!(f, "missing referenced record {t}({o})"),
            Self::Cycle(t, o) => write!(f, "cyclic reference to {t}({o})"),
        }
    }
}

impl std::error::Error for Error {}

/// Changes in the records of one object type.
#[derive(Debug, PartialEq, Eq)]
pub struct TypeChange {
    /// Object type compared.
    pub type_name: String,
    /// Primary-key paths used for matching, empty for content matching
    /// or when the type is present in just one state.
    pub matched_by: Vec<String>,
    /// Unmatched ordinals in the later state, in ascending order.
    pub added: Vec<Ordinal>,
    /// Unmatched ordinals in the earlier state, in ascending order.
    pub removed: Vec<Ordinal>,
    /// Records with the same key and differing contents, by earlier ordinal.
    pub modified: Vec<ModifiedRecord>,
}

impl TypeChange {
    /// Whether any records were added, removed or modified.
    pub fn changed(&self) -> bool {
        !(self.added.is_empty() && self.removed.is_empty() && self.modified.is_empty())
    }
}

/// A pair matched by primary key with differing contents.
#[derive(Debug, PartialEq, Eq)]
pub struct ModifiedRecord {
    /// Ordinal in the earlier state.
    pub before: Ordinal,
    /// Ordinal in the later state.
    pub after: Ordinal,
    /// Changed field names in the later schema's order, followed by
    /// dropped non-null fields in the earlier schema's order.
    pub fields: Vec<String>,
}

/// Compare an object type across two states. A type present in only one
/// state has all records added or removed. Otherwise, match by the later
/// schema's primary key (or the earlier one's if only it has a key). As
/// with an index, a path ending in `!` uses the referenced ordinal itself.
/// Duplicate keys are paired in ascending ordinal order.
///
/// With no key, unbindable paths, or a null intermediate reference on any
/// key path, match the entire type by content. A null leaf is a valid key
/// component. Unmatched records then appear only as additions and
/// removals. Fields are compared by name, with missing equivalent to null.
/// References compare by content, including list order but ignoring set
/// and map order. Encountering a cycle or unavailable referenced record
/// while comparing content returns an error.
pub fn diff_objects(
    before: &ReadState,
    after: &ReadState,
    type_name: &str,
) -> Result<TypeChange, Error> {
    Comparison::new(before, after).compare(type_name)
}

pub(crate) struct Comparison<'a> {
    states: [&'a ReadState; 2],
    content: Content<'a>,
}

impl<'a> Comparison<'a> {
    pub(crate) fn new(before: &'a ReadState, after: &'a ReadState) -> Self {
        Self {
            states: [before, after],
            content: Content::default(),
        }
    }

    pub(crate) fn compare(&mut self, name: &str) -> Result<TypeChange, Error> {
        let mut change = TypeChange {
            type_name: name.to_owned(),
            matched_by: Vec::new(),
            added: Vec::new(),
            removed: Vec::new(),
            modified: Vec::new(),
        };
        let objects = self.states.map(|s| s.object_type(name).map(AsRef::as_ref));
        match objects {
            [None, None] => return Err(Error::MissingType(name.to_owned())),
            [None, Some(a)] => change.added.extend(a.populated_ordinals()),
            [Some(b), None] => change.removed.extend(b.populated_ordinals()),
            [Some(b), Some(a)] => {
                let key = a
                    .schema()
                    .primary_key()
                    .or_else(|| b.schema().primary_key());
                let pairs = key.and_then(|paths| {
                    let [Some(left), Some(right)] = self.states.map(|s| bind(s, name, paths))
                    else {
                        return None;
                    };
                    let keys = [left, right];
                    pair(&mut change, [b, a], paths, |side, ord| {
                        key_values(&keys[side], ord).ok_or(())
                    })
                    .ok()
                });
                if let Some(pairs) = pairs {
                    self.modified(&mut change, b, a, pairs)?;
                    return Ok(change);
                }
                let names = [b.schema().name(), a.schema().name()];
                pair(&mut change, [b, a], &[], |side, ord| {
                    self.content.id(side, self.states[side], (names[side], ord))
                })?;
            }
        }
        Ok(change)
    }

    fn modified(
        &mut self,
        change: &mut TypeChange,
        before: &'a ObjectState,
        after: &'a ObjectState,
        pairs: Vec<(Ordinal, Ordinal)>,
    ) -> Result<(), Error> {
        // Bind the field positions once, even when schemas have changed order.
        let mut columns = Vec::new();
        for (i, f) in after.schema().fields().iter().enumerate() {
            columns.push((f.name(), before.field_index(f.name()), Some(i)));
        }
        for (i, f) in before.schema().fields().iter().enumerate() {
            if after.field_index(f.name()).is_none() {
                columns.push((f.name(), Some(i), None));
            }
        }
        for (b, a) in pairs {
            let mut fields = Vec::new();
            for &(name, left, right) in &columns {
                let old = match left {
                    Some(i) => self.content.field(0, self.states[0], before, b, i)?,
                    None => None,
                };
                let new = match right {
                    Some(i) => self.content.field(1, self.states[1], after, a, i)?,
                    None => None,
                };
                if old != new {
                    fields.push(name.to_owned());
                }
            }
            if !fields.is_empty() {
                change.modified.push(ModifiedRecord {
                    before: b,
                    after: a,
                    fields,
                });
            }
        }
        Ok(())
    }
}

fn bind(state: &ReadState, name: &str, paths: &[String]) -> Option<Vec<KeyPath>> {
    paths
        .iter()
        .map(|p| KeyPath::new(&path::resolve(state.types(), name, p, PathRules::KEY).ok()?))
        .collect()
}

// Avoid a heap allocation per record for the common single-column key.
#[derive(PartialEq, Eq, Hash)]
enum Key<'a> {
    Single(Option<Value<'a>>),
    Compound(Vec<Option<Value<'a>>>),
}

// An unreachable field prevents indexing the type. A reachable field
// whose value is null participates in key equality just like any other.
fn key_values(paths: &[KeyPath], ordinal: Ordinal) -> Option<Key<'_>> {
    fn at(path: &KeyPath, ordinal: Ordinal) -> Option<Option<Value<'_>>> {
        let (record, field) = path.reach(ordinal)?;
        Some(record.read_value(field).map(Value::from_field))
    }
    Some(match paths {
        [one] => Key::Single(at(one, ordinal)?),
        many => Key::Compound(many.iter().map(|p| at(p, ordinal)).collect::<Option<_>>()?),
    })
}

fn pair<K: Eq + std::hash::Hash, E>(
    change: &mut TypeChange,
    [before, after]: [&ObjectState; 2],
    paths: &[String],
    mut key: impl FnMut(usize, Ordinal) -> Result<K, E>,
) -> Result<Vec<(Ordinal, Ordinal)>, E> {
    // Chain only duplicate keys. Most keys are unique and need a single
    // ordinal, without a separate allocation for a queue for each key.
    let mut unmatched = HashMap::with_capacity(after.populated_ordinals().len());
    let mut duplicates = HashMap::<Ordinal, VecDeque<Ordinal>>::new();
    for a in after.populated_ordinals() {
        unmatched
            .entry(key(1, a)?)
            .and_modify(|first| duplicates.entry(*first).or_default().push_back(a))
            .or_insert(a);
    }
    // Commit results only once all keys on both sides have been read.
    // A late failure must not leak partial removals into content matching.
    let mut pairs = Vec::new();
    let mut removed = Vec::new();
    for b in before.populated_ordinals() {
        let Some((key, a)) = unmatched.remove_entry(&key(0, b)?) else {
            removed.push(b);
            continue;
        };
        if !duplicates.is_empty() {
            if let Some(mut rest) = duplicates.remove(&a) {
                let next = rest.pop_front().unwrap();
                unmatched.insert(key, next);
                if !rest.is_empty() {
                    duplicates.insert(next, rest);
                }
            }
        }
        if !paths.is_empty() {
            pairs.push((b, a));
        }
    }
    change.matched_by = paths.to_vec();
    change.removed = removed;
    change.added.extend(unmatched.into_values());
    change.added.extend(duplicates.into_values().flatten());
    change.added.sort_unstable();
    Ok(pairs)
}

#[cfg(test)]
mod tests;
