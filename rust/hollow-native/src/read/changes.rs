// SPDX-License-Identifier: Apache-2.0

//! What changed between two states of one delta chain
//! ([`ReadState::changes_since`]): the record each state keeps of the delta
//! applied to it, and the composition of those records over several
//! deltas. Java has no counterpart in its read engine, which changes in
//! place; its consumers learn of changes through populated-ordinal
//! listeners and `getPreviousOrdinals`, and its version diffs
//! (`HollowVersionDiff`) compare two whole states.
//!
//! # What is kept, by whom, and for how long
//!
//! Every state holds a *lineage node*. Applying a delta to state `s` stores
//! in `s`'s node a link to the new state's node, with the ordinals the
//! delta removed or added in each type it changed: one `u32` per ordinal
//! (plus the type's name), not the records. Links point forward only: from
//! `s`, every later node of the chain is reachable, and nothing points
//! back. So:
//!
//! - a state keeps alive the links of every delta applied after it, for as
//!   long as it is alive (or a clone of it is);
//! - when the oldest live state of a chain is dropped, the links up to the
//!   next live state are freed with it;
//! - a chain along which no older state is held (a consumer that keeps
//!   only its current state) keeps nothing: each state's node is empty
//!   until a delta is applied to it, and freed with it.
//!
//! # Several deltas applied to one state
//!
//! A node holds one forward link. Applying a delta to a state whose node
//! already has one links the new state as follows:
//!
//! - if the existing link leads to the same version (the same destination
//!   tag) with the same changes, the new state shares that link's node: it
//!   is the same version reached again, and later deltas recorded through
//!   either state serve both;
//! - if no state reachable through the existing link is alive any more,
//!   the link is replaced (its branch could never be asked about again);
//! - otherwise the new state is not linked: `changes_since` returns `None`
//!   for it and the older states, which is always a correct answer
//!   ("unknown") rather than a wrong one.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::{Ordinal, OrdinalSet, ReadState};

/// The lineage node of a state: its forward link, once a delta has been
/// applied to it.
#[derive(Default)]
pub(super) struct Lineage {
    next: Mutex<Option<Link>>,
}

/// A delta applied to the state that holds the node.
struct Link {
    /// The randomized tag of the state the delta led to.
    to_tag: i64,
    changes: Arc<DeltaChanges>,
    to: Arc<Lineage>,
}

/// The ordinals one delta removed or added, per type it changed.
#[derive(PartialEq, Eq)]
pub(super) struct DeltaChanges {
    /// Sorted by name; the ordinals ascending and distinct.
    types: Box<[Touched]>,
}

/// A type's name and the ordinals a delta removed or added in it.
pub(super) type Touched = (Box<str>, Box<[Ordinal]>);

impl DeltaChanges {
    /// The changes of `types`: `(name, ordinals)`, the ordinals ascending
    /// and distinct. Types without ordinals are left out.
    pub(super) fn new(mut types: Vec<Touched>) -> Self {
        types.retain(|(_, ordinals)| !ordinals.is_empty());
        types.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        DeltaChanges {
            types: types.into_boxed_slice(),
        }
    }
}

fn lock(m: &Mutex<Option<Link>>) -> MutexGuard<'_, Option<Link>> {
    // A panic while a link was being stored leaves the slot either empty
    // or holding a complete link: the data is never half written.
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Lineage {
    /// Records that a delta with `changes` led from the state holding
    /// `from` to a new state with randomized tag `to_tag`, and returns the
    /// new state's node (see the module's documentation for a node that
    /// already has a link).
    pub(super) fn record(from: &Arc<Lineage>, to_tag: i64, changes: DeltaChanges) -> Arc<Lineage> {
        let mut next = lock(&from.next);
        let replaced = match &*next {
            Some(link) if link.to_tag == to_tag && *link.changes == changes => {
                return Arc::clone(&link.to);
            }
            Some(link) if !is_dead(&link.to) => return Arc::default(),
            _ => next.take(),
        };
        let to = Arc::<Lineage>::default();
        *next = Some(Link {
            to_tag,
            changes: Arc::new(changes),
            to: Arc::clone(&to),
        });
        drop(next);
        // A dead branch is freed here, outside the lock.
        drop(replaced);
        to
    }
}

/// Whether no state is reachable through the node `first` any more: no
/// node from it on is held by anything but its predecessor's link.
fn is_dead(first: &Arc<Lineage>) -> bool {
    let mut node = Arc::clone(first);
    loop {
        // The link that leads here and `node` itself; anything more is a
        // state (or a walk of `changes_since`, which counts as alive).
        if Arc::strong_count(&node) > 2 {
            return false;
        }
        let next = lock(&node.next).as_ref().map(|l| Arc::clone(&l.to));
        match next {
            Some(next) => node = next,
            None => return true,
        }
    }
}

impl Drop for Lineage {
    /// Frees the chain of links one by one: a long chain held only by this
    /// node would otherwise be dropped recursively, one stack frame per
    /// delta.
    fn drop(&mut self) {
        let mut next = self
            .next
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        while let Some(link) = next {
            next = Arc::into_inner(link.to).and_then(|mut node| {
                node.next
                    .get_mut()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take()
            });
        }
    }
}

/// [`ReadState::changes_since`]: the deltas from `ancestor`'s node to
/// `state`'s, composed, for the types `wanted` accepts.
pub(super) fn changes_since(
    state: &ReadState,
    ancestor: &ReadState,
    wanted: impl Fn(&str) -> bool,
) -> Option<StateChanges> {
    let target = state.lineage();
    let mut node = Arc::clone(ancestor.lineage());
    if Arc::ptr_eq(&node, target) {
        return None;
    }
    let mut steps = Vec::new();
    loop {
        let (changes, to) = {
            let next = lock(&node.next);
            let link = next.as_ref()?;
            (Arc::clone(&link.changes), Arc::clone(&link.to))
        };
        steps.push(changes);
        node = to;
        if Arc::ptr_eq(&node, target) {
            break;
        }
    }
    // Per type, every ordinal some delta removed or added. Such an ordinal
    // is removed when the ancestor holds a record there (which the state
    // no longer holds, or holds another record at), and added when the
    // state holds one.
    let mut touched: BTreeMap<&str, Vec<Ordinal>> = BTreeMap::new();
    for step in &steps {
        for (name, ordinals) in step.types.iter().filter(|(name, _)| wanted(name)) {
            touched.entry(name).or_default().extend_from_slice(ordinals);
        }
    }
    let mut types = BTreeMap::new();
    for (name, mut ordinals) in touched {
        ordinals.sort_unstable();
        ordinals.dedup();
        let pick = |s: &ReadState| {
            let populated = s.type_state(name).map(|t| t.populated_ordinals());
            let kept: Vec<Ordinal> = ordinals
                .iter()
                .copied()
                .filter(|&o| populated.is_some_and(|p| p.contains(o)))
                .collect();
            OrdinalSet::from_sorted(&kept)
        };
        let changes = TypeChanges {
            removed: pick(ancestor),
            added: pick(state),
        };
        if !changes.removed.is_empty() || !changes.added.is_empty() {
            types.insert(name.to_owned(), changes);
        }
    }
    Some(StateChanges {
        types,
        delta_count: steps.len(),
    })
}

/// The records removed and added between two states of one delta chain
/// ([`ReadState::changes_since`]): what Java's `HollowVersionDiff` reports,
/// computed from the deltas rather than from the two states.
///
/// Only types with changes are listed. A type the two states share
/// ([`TypeState::ptr_eq`](super::TypeState::ptr_eq)) has none.
#[derive(Clone, Debug, Default)]
pub struct StateChanges {
    types: BTreeMap<String, TypeChanges>,
    delta_count: usize,
}

impl StateChanges {
    /// The number of deltas between the two states.
    pub fn delta_count(&self) -> usize {
        self.delta_count
    }

    /// The changes of the type named `type_name`, or `None` when it has
    /// none (or the states have no such type).
    pub fn get(&self, type_name: &str) -> Option<&TypeChanges> {
        self.types.get(type_name)
    }

    /// The types with changes, sorted by name, with their changes.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &TypeChanges)> {
        self.types
            .iter()
            .map(|(name, changes)| (name.as_str(), changes))
    }
}

/// The records of one type removed and added between two states.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TypeChanges {
    removed: OrdinalSet,
    added: OrdinalSet,
}

impl TypeChanges {
    /// The ordinals whose records in the older state the newer one no
    /// longer holds: removed, or replaced by another record at the same
    /// ordinal. They are ordinals of the older state: read them there.
    pub fn removed(&self) -> &OrdinalSet {
        &self.removed
    }

    /// The ordinals whose records in the newer state the older one does
    /// not hold: added, at a free ordinal or at one whose record was
    /// removed. They are ordinals of the newer state.
    pub fn added(&self) -> &OrdinalSet {
        &self.added
    }
}
