// SPDX-License-Identifier: Apache-2.0

//! Compaction (Java's `HollowCompactor`): a cycle that publishes the
//! previous state with the holes removed records left in the ordinals of
//! some types filled, so that consumers stop paying for them.
//!
//! The types compacted are the candidates whose holes cost more than a
//! number of bytes of fixed-length data and make up more than a percentage
//! of their ordinals, leaving out a candidate that depends, transitively,
//! on one chosen before it (its references would move under it). Each
//! moves its highest records into its lowest holes; the old ordinal keeps
//! its bytes for the reverse delta. Every record that refers to a moved
//! record, directly or not, is rewritten, and so moves too. With a byte
//! budget, one cycle compacts only the type with the costliest holes, and
//! moves only as many of its records as the delta's approximate size
//! allows (Go's `ApproxDeltaBytesPerCycle`): compaction then converges over
//! several cycles.

use std::collections::HashMap;

use super::flat;
use super::ordinal_map::Full;
use super::state::StateInner;
use super::traverse::{self, Graph, ReadGraph, WriteGraph};
use super::{CompactionConfig, Error, Ordinal};
use crate::packed::bitset::BitSet;
use crate::read::{self, ReadState};

/// How many records of each type to move, by name.
pub(super) type Plan = HashMap<String, usize>;

/// The previous cycle's records of `inner` as a graph.
fn write_graph(inner: &StateInner) -> WriteGraph<'_> {
    WriteGraph::new(
        inner
            .types
            .iter(inner.len())
            .map(|ts| (ts, ts.map.view()))
            .collect(),
    )
}

/// The types to compact and how many records of each to move.
pub(super) fn plan(inner: &StateInner, prior: &ReadState, config: &CompactionConfig) -> Plan {
    let budget = config.approx_delta_bytes_per_cycle.filter(|&b| b > 0);
    let mut targets = targets(prior, config);
    if budget.is_some() {
        // The costliest type alone.
        // The first of the costliest, in dependency order, as Go's
        // `focusOnCostliestType`.
        let mut best: Option<(String, u64)> = None;
        for (name, cost) in targets {
            if best.as_ref().is_none_or(|(_, c)| cost > *c) {
                best = Some((name, cost));
            }
        }
        targets = best.into_iter().collect();
    }
    let mut plan = Plan::new();
    let graph = budget.map(|_| write_graph(inner));
    for (name, _) in targets {
        let Some(t) = prior.type_state(&name) else {
            continue;
        };
        let populated = t.populated_ordinals();
        let mut n = misplaced(populated);
        if let (Some(budget), Some(graph)) = (budget, &graph) {
            n = within_budget(graph, prior, &name, populated, n, budget);
        }
        if n > 0 {
            plan.insert(name, n);
        }
    }
    plan
}

/// The candidates, in dependency order, without those that depend on a
/// candidate chosen before them, with the cost of their holes.
fn targets(prior: &ReadState, config: &CompactionConfig) -> Vec<(String, u64)> {
    let graph = ReadGraph::new(prior);
    let mut targets: Vec<(usize, u64)> = Vec::new();
    for t in traverse::dependency_order(&graph) {
        let ts = &prior.types()[t];
        let populated = ts.populated_ordinals();
        let length = populated.last().map_or(0, |o| o as u64 + 1);
        if length == 0 {
            continue;
        }
        let holes = length - populated.len() as u64;
        let percentage = holes as f64 / length as f64 * 100.0;
        let cost = hole_cost(ts);
        if percentage <= f64::from(config.min_candidate_hole_percentage)
            || cost <= config.min_candidate_hole_cost_in_bytes
        {
            continue;
        }
        if targets
            .iter()
            .all(|&(target, _)| !depends_on(&graph, t, target))
        {
            targets.push((t, cost));
        }
    }
    targets
        .into_iter()
        .map(|(t, cost)| (graph.name(t).to_owned(), cost))
        .collect()
}

/// Whether type `t` refers to `target`, transitively.
fn depends_on(graph: &ReadGraph<'_>, t: usize, target: usize) -> bool {
    let mut seen = vec![false; graph.len()];
    let mut stack = vec![t];
    while let Some(u) = stack.pop() {
        for &dep in graph.slots(u).iter().flatten() {
            if dep == target {
                return true;
            }
            if !seen[dep] {
                seen[dep] = true;
                stack.push(dep);
            }
        }
    }
    false
}

/// The populated ordinals at or above the type's record count: the records
/// that are not in the lowest ordinals.
fn misplaced(populated: &read::OrdinalSet) -> usize {
    let count = populated.len() as u32;
    populated.iter().filter(|&o| o >= count).count()
}

/// The `n` highest populated ordinals.
fn highest(populated: &read::OrdinalSet, n: usize) -> BitSet {
    let all: Vec<u32> = populated.iter().collect();
    let mut set = BitSet::new();
    for &o in all.iter().rev().take(n) {
        set.set(o as usize);
    }
    set
}

/// How many of the `n` records to move fit the byte budget: all of them,
/// none when moving the highest alone exceeds it, and otherwise the share
/// of them the budget covers (at least one).
fn within_budget(
    graph: &WriteGraph<'_>,
    prior: &ReadState,
    name: &str,
    populated: &read::OrdinalSet,
    n: usize,
    budget: u64,
) -> usize {
    let bytes = delta_bytes(graph, prior, name, highest(populated, n));
    if bytes <= budget {
        return n;
    }
    if delta_bytes(graph, prior, name, highest(populated, 1)) > budget {
        return 0;
    }
    ((n as u64).saturating_mul(budget) / bytes).max(1) as usize
}

/// The approximate size of the delta that moves `relocate` of type `name`:
/// the records moved and every record rewritten for referring to them,
/// each at its type's average size.
fn delta_bytes(graph: &WriteGraph<'_>, prior: &ReadState, name: &str, relocate: BitSet) -> u64 {
    let Some(t) = graph.index(name) else {
        return 0;
    };
    let mut sets = vec![BitSet::new(); graph.len()];
    sets[t] = relocate;
    traverse::add_referencing_outside_closure(graph, &mut sets);
    sets.iter()
        .enumerate()
        .map(|(i, set)| set.count() as u64 * record_size(prior, graph.name(i)))
        .sum()
}

/// The average size of a record of a type in bytes, at least 1; 0 for a
/// type without records.
fn record_size(prior: &ReadState, name: &str) -> u64 {
    let Some(t) = prior.type_state(name) else {
        return 0;
    };
    let n = t.populated_ordinals().len() as u64;
    if n == 0 {
        return 0;
    }
    (footprint(t) / n).max(1)
}

/// The bits of fixed-length data a record takes in each shard.
fn fixed_bits(t: &read::TypeState) -> Vec<u64> {
    match t {
        read::TypeState::Object(o) => o.shards().iter().map(|s| s.bits_per_record).collect(),
        read::TypeState::List(l) => l
            .coll()
            .shards()
            .iter()
            .map(|s| u64::from(s.ptr_bits))
            .collect(),
        read::TypeState::Set(s) => s
            .coll()
            .shards()
            .iter()
            .map(|s| u64::from(s.ptr_bits + s.size_bits))
            .collect(),
        read::TypeState::Map(m) => m
            .coll()
            .shards()
            .iter()
            .map(|s| u64::from(s.ptr_bits + s.size_bits))
            .collect(),
    }
}

/// The bytes of fixed-length data the holes of a type cost (Java's
/// `approximateHoleCostInBytes`).
fn hole_cost(t: &read::TypeState) -> u64 {
    let bits = fixed_bits(t);
    let Some(max) = t.max_ordinal() else {
        return 0;
    };
    if bits.is_empty() {
        return 0;
    }
    let populated = t.populated_ordinals();
    let mask = bits.len() as u32 - 1;
    let hole_bits: u64 = (0..=max)
        .filter(|&o| !populated.contains(o))
        .map(|o| bits[(o & mask) as usize])
        .sum();
    hole_bits >> 3
}

/// The approximate bytes a type's data takes (Java's
/// `approximateHeapFootprintInBytes`).
fn footprint(t: &read::TypeState) -> u64 {
    let coll = |shards: &[std::sync::Arc<read::CollShard>]| -> u64 {
        shards
            .iter()
            .map(|s| {
                let units = if s.records == 0 {
                    0
                } else {
                    s.end(s.records - 1)
                };
                (u64::from(s.records) * u64::from(s.ptr_bits + s.size_bits)
                    + units * u64::from(s.unit_bits))
                    / 8
            })
            .sum()
    };
    match t {
        read::TypeState::Object(o) => o
            .shards()
            .iter()
            .map(|s| {
                s.bits_per_record * u64::from(s.records) / 8
                    + s.var_data.iter().map(|v| v.len() as u64).sum::<u64>()
            })
            .sum(),
        read::TypeState::List(l) => coll(l.coll().shards()),
        read::TypeState::Set(s) => coll(s.coll().shards()),
        read::TypeState::Map(m) => coll(m.coll().shards()),
    }
}

/// Checks that `inner` is at the start of a cycle over `prior`: no record
/// added, and each type's previous records those of `prior`.
fn check_state(inner: &StateInner, prior: &ReadState) -> Result<(), Error> {
    if prior.is_filtered() {
        return Err(Error::FilteredState);
    }
    for ts in inner.types.iter(inner.len()) {
        if ts.current.count() != 0 {
            return Err(Error::PriorState {
                reason: format!("type {} has records in this cycle", ts.name()),
            });
        }
        let empty = read::OrdinalSet::default();
        let populated = prior
            .type_state(ts.name())
            .map_or(&empty, |t| t.populated_ordinals());
        let same = ts.previous.count() == populated.len()
            && populated.iter().all(|o| ts.previous.get(o as usize));
        if !same {
            return Err(Error::PriorState {
                reason: format!("type {} differs from the read state", ts.name()),
            });
        }
    }
    Ok(())
}

/// Compacts the previous state into this cycle (see the module
/// documentation); returns whether a record moved.
pub(super) fn compact(
    inner: &mut StateInner,
    prior: &ReadState,
    config: &CompactionConfig,
) -> Result<bool, Error> {
    check_state(inner, prior)?;
    let plan = plan(inner, prior, config);
    if plan.is_empty() {
        return Ok(false);
    }
    // The types compacted: their highest records move into their lowest
    // holes.
    let mut remap: HashMap<String, HashMap<Ordinal, Ordinal>> = HashMap::new();
    for ts in inner.types.iter_mut() {
        let Some(&n) = plan.get(ts.name()) else {
            continue;
        };
        let moves = relocations(&ts.previous, n);
        ts.map.relocate(&moves);
        ts.current.insert_all(&ts.previous);
        for &(from, to) in &moves {
            ts.current.remove(from);
            ts.current.insert(to);
        }
        remap.insert(ts.name().to_owned(), moves.into_iter().collect());
    }
    // The records that refer to a moved record, transitively.
    let (order, slots, mut relocated) = {
        let graph = write_graph(inner);
        let mut sets = vec![BitSet::new(); graph.len()];
        for (t, set) in sets.iter_mut().enumerate() {
            if let Some(moves) = remap.get(graph.name(t)) {
                for &from in moves.keys() {
                    set.set(from as usize);
                }
            }
        }
        traverse::add_referencing_outside_closure(&graph, &mut sets);
        let order = traverse::dependency_order(&graph);
        let slots: Vec<Vec<Option<String>>> = (0..graph.len())
            .map(|t| {
                graph
                    .slots(t)
                    .iter()
                    .map(|s| s.map(|i| graph.name(i).to_owned()))
                    .collect()
            })
            .collect();
        (order, slots, sets)
    };
    // Every other type keeps its records, those referring to a moved record
    // rewritten, in dependency order so that a rewritten record's own
    // references are final.
    let types: Vec<_> = inner.types.iter(inner.len()).collect();
    let mut buf = Vec::new();
    for t in order {
        let ts = types[t];
        if plan.contains_key(ts.name()) {
            continue;
        }
        ts.current.insert_all(&ts.previous);
        let set = std::mem::take(&mut relocated[t]);
        if set.count() == 0 {
            continue;
        }
        let rewritten: Vec<(Ordinal, Vec<u8>)> = {
            let view = ts.map.view();
            set.iter()
                .filter_map(|o| {
                    let rec = view.record(o as Ordinal)?;
                    buf.clear();
                    flat::remap(&ts.info.schema, &ts.info.kinds, rec, &mut buf, |slot, r| {
                        slots[t][slot]
                            .as_ref()
                            .and_then(|target| remap.get(target)?.get(&r).copied())
                            .unwrap_or(r)
                    });
                    Some((o as Ordinal, buf.clone()))
                })
                .collect()
        };
        let mut moved = HashMap::new();
        for (from, rec) in rewritten {
            let to = match ts.map.assign(&rec, &ts.current) {
                Ok((to, _)) => to,
                Err(Full) => {
                    return Err(Error::TooManyRecords {
                        type_name: ts.name().to_owned(),
                    });
                }
            };
            if to != from {
                ts.current.remove(from);
                moved.insert(from, to);
            }
        }
        if !moved.is_empty() {
            remap.insert(ts.name().to_owned(), moved);
        }
    }
    Ok(true)
}

/// The moves of up to `n` records from the highest populated ordinals into
/// the lowest holes.
fn relocations(populated: &BitSet, n: usize) -> Vec<(Ordinal, Ordinal)> {
    let mut moves = Vec::with_capacity(n);
    let mut from = populated.len_bits() as i64;
    let mut to: i64 = -1;
    for _ in 0..n {
        from -= 1;
        while from >= 0 && !populated.get(from as usize) {
            from -= 1;
        }
        to += 1;
        while populated.get(to as usize) {
            to += 1;
        }
        if from < 0 || to >= from {
            break;
        }
        moves.push((from as Ordinal, to as Ordinal));
    }
    moves
}
