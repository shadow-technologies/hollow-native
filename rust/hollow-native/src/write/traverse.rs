// SPDX-License-Identifier: Apache-2.0

//! Traversals of the references between a state's records, by sets of
//! ordinals per type: Java's `TransitiveSetTraverser`, over the previous
//! cycle's records of a write state or over a read state.
//!
//! The incremental producer removes a deleted record together with what
//! only it referenced ([`add_transitive_matches`], then
//! [`remove_referenced_outside_closure`]); compaction rewrites every record
//! that refers to a moved one ([`add_referencing_outside_closure`]).

use std::collections::HashMap;

use crate::packed::bitset::BitSet;
use crate::read::{self, ReadState};
use crate::schema::Schema;

use super::flat::{for_each_slot, reference_slots};
use super::ordinal_map::RecordsView;
use super::types::TypeState;

/// The records of a state as a graph: types by index, each with the
/// indexes of the types its reference slots point at.
pub(super) trait Graph {
    /// The number of types.
    fn len(&self) -> usize;
    /// The name of type `t`.
    fn name(&self, t: usize) -> &str;
    /// The type each reference slot of `t` points at, `None` for a type the
    /// state lacks.
    fn slots(&self, t: usize) -> &[Option<usize>];
    /// The populated ordinals of `t`.
    fn populated(&self, t: usize) -> Vec<u32>;
    /// Calls `f` with the slot and ordinal of each non-null reference of the
    /// record `ordinal` of `t`.
    fn for_each_ref(&self, t: usize, ordinal: u32, f: &mut dyn FnMut(usize, u32));
}

/// Resolves each type's reference slots to type indexes.
fn resolve_slots<'s>(schemas: impl Iterator<Item = &'s Schema> + Clone) -> Vec<Vec<Option<usize>>> {
    let names: HashMap<&str, usize> = schemas
        .clone()
        .enumerate()
        .map(|(i, s)| (s.name(), i))
        .collect();
    schemas
        .map(|s| {
            reference_slots(s)
                .into_iter()
                .map(|target| names.get(target).copied())
                .collect()
        })
        .collect()
}

/// The previous cycle's records of a write state's types.
pub(super) struct WriteGraph<'a> {
    pub(super) types: Vec<(&'a TypeState, RecordsView<'a>)>,
    slots: Vec<Vec<Option<usize>>>,
    by_name: HashMap<&'a str, usize>,
}

impl<'a> WriteGraph<'a> {
    pub(super) fn new(types: Vec<(&'a TypeState, RecordsView<'a>)>) -> WriteGraph<'a> {
        let slots = resolve_slots(types.iter().map(|(t, _)| &t.info.schema));
        let by_name = types
            .iter()
            .enumerate()
            .map(|(i, (t, _))| (t.name(), i))
            .collect();
        WriteGraph {
            types,
            slots,
            by_name,
        }
    }

    /// The index of the type named `name`.
    pub(super) fn index(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied()
    }
}

impl Graph for WriteGraph<'_> {
    fn len(&self) -> usize {
        self.types.len()
    }

    fn name(&self, t: usize) -> &str {
        self.types[t].0.name()
    }

    fn slots(&self, t: usize) -> &[Option<usize>] {
        &self.slots[t]
    }

    fn populated(&self, t: usize) -> Vec<u32> {
        self.types[t].0.previous.iter().map(|o| o as u32).collect()
    }

    fn for_each_ref(&self, t: usize, ordinal: u32, f: &mut dyn FnMut(usize, u32)) {
        let (ts, view) = &self.types[t];
        if let Some(rec) = view.record(ordinal) {
            for_each_slot(&ts.info.schema, &ts.info.kinds, rec, f);
        }
    }
}

/// The records of a read state.
pub(super) struct ReadGraph<'a> {
    state: &'a ReadState,
    slots: Vec<Vec<Option<usize>>>,
    /// The field index of each reference slot of each object type.
    fields: Vec<Vec<usize>>,
}

impl<'a> ReadGraph<'a> {
    pub(super) fn new(state: &'a ReadState) -> ReadGraph<'a> {
        let types = state.types();
        let slots = resolve_slots(types.iter().map(read::TypeState::schema));
        let fields = types
            .iter()
            .map(|t| match t.schema() {
                Schema::Object(o) => o
                    .fields()
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| f.field_type().referenced_type().is_some())
                    .map(|(i, _)| i)
                    .collect(),
                _ => Vec::new(),
            })
            .collect();
        ReadGraph {
            state,
            slots,
            fields,
        }
    }
}

impl Graph for ReadGraph<'_> {
    fn len(&self) -> usize {
        self.state.types().len()
    }

    fn name(&self, t: usize) -> &str {
        self.state.types()[t].name()
    }

    fn slots(&self, t: usize) -> &[Option<usize>] {
        &self.slots[t]
    }

    fn populated(&self, t: usize) -> Vec<u32> {
        self.state.types()[t].populated_ordinals().iter().collect()
    }

    fn for_each_ref(&self, t: usize, ordinal: u32, f: &mut dyn FnMut(usize, u32)) {
        match &self.state.types()[t] {
            read::TypeState::Object(o) => {
                for (slot, &field) in self.fields[t].iter().enumerate() {
                    if let Some(r) = o.read_ref(ordinal, field) {
                        f(slot, r);
                    }
                }
            }
            read::TypeState::List(l) => {
                if let Some(rec) = l.record(ordinal) {
                    rec.iter().for_each(|e| f(0, e));
                }
            }
            read::TypeState::Set(s) => {
                if let Some(rec) = s.record(ordinal) {
                    rec.iter().for_each(|e| f(0, e));
                }
            }
            read::TypeState::Map(m) => {
                if let Some(rec) = m.record(ordinal) {
                    rec.iter().for_each(|(k, v)| {
                        f(0, k);
                        f(1, v);
                    });
                }
            }
        }
    }
}

/// The types with every type after the types it references, by name among
/// types that do not depend on each other (Java's
/// `HollowSchemaSorter.dependencyOrderedSchemaList`); reference cycles are
/// broken arbitrarily.
pub(super) fn dependency_order(g: &impl Graph) -> Vec<usize> {
    let mut by_name: Vec<usize> = (0..g.len()).collect();
    by_name.sort_by(|&a, &b| g.name(a).cmp(g.name(b)));
    let mut visited = vec![false; g.len()];
    let mut out = Vec::with_capacity(g.len());
    // A depth-first walk with an explicit stack of (type, next slot): the
    // types may come from a blob, and a chain of them as long as it may
    // declare must not grow the call stack.
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for root in by_name {
        if visited[root] {
            continue;
        }
        visited[root] = true;
        stack.push((root, 0));
        while let Some((t, next)) = stack.last_mut() {
            match g.slots(*t).get(*next) {
                Some(dep) => {
                    *next += 1;
                    if let Some(dep) = *dep {
                        if !visited[dep] {
                            visited[dep] = true;
                            stack.push((dep, 0));
                        }
                    }
                }
                None => {
                    out.push(*t);
                    stack.pop();
                }
            }
        }
    }
    out
}

/// Adds to `sets` every record that a record in `sets` references,
/// transitively (`TransitiveSetTraverser.addTransitiveMatches`).
pub(super) fn add_transitive_matches(g: &impl Graph, sets: &mut [BitSet]) {
    for &t in dependency_order(g).iter().rev() {
        let slots = g.slots(t);
        if slots.is_empty() || sets[t].count() == 0 {
            continue;
        }
        let mut pending: Vec<u32> = sets[t].iter().map(|o| o as u32).collect();
        while let Some(ordinal) = pending.pop() {
            g.for_each_ref(t, ordinal, &mut |slot, r| {
                if let Some(target) = slots[slot] {
                    if !sets[target].get(r as usize) {
                        sets[target].set(r as usize);
                        // A record of the same type reached anew is
                        // traversed too.
                        if target == t {
                            pending.push(r);
                        }
                    }
                }
            });
        }
    }
}

/// Removes from `sets` every record that a record outside `sets`
/// references (`TransitiveSetTraverser.removeReferencedOutsideClosure`). A
/// record's own type is not considered, as in Java.
pub(super) fn remove_referenced_outside_closure(g: &impl Graph, sets: &mut [BitSet]) {
    // Referencers come before what they reference, so a type's set is final
    // by the time its records are scanned.
    for &t in dependency_order(g).iter().rev() {
        let slots = g.slots(t);
        let relevant = slots
            .iter()
            .flatten()
            .any(|&target| target != t && sets[target].count() > 0);
        if !relevant {
            continue;
        }
        let mut clear = Vec::new();
        for ordinal in g.populated(t) {
            if sets[t].get(ordinal as usize) {
                continue;
            }
            g.for_each_ref(t, ordinal, &mut |slot, r| {
                if let Some(target) = slots[slot].filter(|&target| target != t) {
                    clear.push((target, r));
                }
            });
        }
        for (target, r) in clear {
            sets[target].clear(r as usize);
        }
    }
}

/// Adds to `sets` every record that references a record in `sets`,
/// transitively (`TransitiveSetTraverser.addReferencingOutsideClosure`).
pub(super) fn add_referencing_outside_closure(g: &impl Graph, sets: &mut [BitSet]) {
    for t in dependency_order(g) {
        let slots = g.slots(t);
        let relevant = slots
            .iter()
            .flatten()
            .any(|&target| target != t && sets[target].count() > 0);
        if !relevant {
            continue;
        }
        let mut add = Vec::new();
        for ordinal in g.populated(t) {
            if sets[t].get(ordinal as usize) {
                continue;
            }
            let mut found = false;
            g.for_each_ref(t, ordinal, &mut |slot, r| {
                if let Some(target) = slots[slot] {
                    found |= target != t && sets[target].get(r as usize);
                }
            });
            if found {
                add.push(ordinal);
            }
        }
        for ordinal in add {
            sets[t].set(ordinal as usize);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chain of types: `T{i}` refers to `T{i+1}`, and the last one to
    /// the first, so that every type is a root of the walk in name order.
    struct Chain(Vec<(String, Vec<Option<usize>>)>);

    impl Chain {
        fn new(n: usize) -> Chain {
            Chain(
                (0..n)
                    .map(|i| (format!("T{i:06}"), vec![Some((i + 1) % n)]))
                    .collect(),
            )
        }
    }

    impl Graph for Chain {
        fn len(&self) -> usize {
            self.0.len()
        }
        fn name(&self, t: usize) -> &str {
            &self.0[t].0
        }
        fn slots(&self, t: usize) -> &[Option<usize>] {
            &self.0[t].1
        }
        fn populated(&self, _: usize) -> Vec<u32> {
            Vec::new()
        }
        fn for_each_ref(&self, _: usize, _: u32, _: &mut dyn FnMut(usize, u32)) {}
    }

    #[test]
    fn dependencies_come_first_and_cycles_are_broken() {
        // T0 -> T1 -> T2 -> T0: the walk starts at T0, breaks the cycle
        // there, and puts each type after the one it references.
        assert_eq!(dependency_order(&Chain::new(3)), [2, 1, 0]);
    }

    /// The types come from a blob: a chain as long as one may declare is
    /// walked without recursion, on a small stack.
    #[test]
    fn long_chains_are_ordered_on_a_small_stack() {
        const N: usize = 100_000;
        let test = concat!(module_path!(), "::long_chains_are_ordered_on_a_small_stack");
        crate::test_util::on_small_stack(test, || {
            let order = dependency_order(&Chain::new(N));
            assert_eq!(order, (0..N).rev().collect::<Vec<_>>());
        });
    }
}
