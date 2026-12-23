// SPDX-License-Identifier: Apache-2.0

//! Update planning: which blobs take a consumer from its version to the
//! one requested. Follows Java's `HollowUpdatePlanner` on a single chain,
//! with a fallback for snapshots left on a rejected branch.

use std::collections::HashSet;

use super::{Blob, BlobRetriever, CancelToken, Error, LATEST_VERSION};

/// The version of a consumer with no state (Java's
/// `HollowConstants.VERSION_NONE`), in the planner's arithmetic.
pub(super) const VERSION_NONE: i64 = i64::MIN;

/// Bound speculative work when a snapshot belongs to a stalled branch.
const MAX_OLDER_SNAPSHOTS: usize = 32;

/// A plan: a snapshot followed by deltas, or deltas (forward or reverse)
/// alone; empty when nothing gets closer.
pub(crate) type Plan = Vec<Blob>;

/// Whether `plan` starts with a snapshot.
pub(super) fn is_snapshot_plan(plan: &[Blob]) -> bool {
    matches!(plan.first(), Some(Blob::Snapshot { .. }))
}

/// The version `plan` ends at when applied to `current`.
pub(crate) fn destination(plan: &[Blob], current: i64) -> i64 {
    plan.last().map_or(current, |b| b.to_version())
}

/// Plans with a retriever's lookups, as Java's `HollowUpdatePlanner` does.
pub(crate) struct Planner<'a> {
    pub(crate) retriever: &'a dyn BlobRetriever,
    /// The most deltas of a plan from an existing state.
    pub(crate) max_deltas: usize,
    pub(crate) cancel: &'a CancelToken,
}

impl Planner<'_> {
    /// The plan from `current` to `desired`. From no state, a snapshot plan.
    /// Otherwise the delta plan, unless it does not reach `desired`,
    /// snapshots are allowed, and the snapshot plan lands on `desired`, or
    /// below it but nearer than the delta plan (or the delta plan overshoots
    /// it, moving down).
    pub(super) fn plan(
        &self,
        current: i64,
        desired: i64,
        allow_snapshot: bool,
    ) -> Result<Plan, Error> {
        if desired == current {
            return Ok(Plan::new());
        }
        if current == VERSION_NONE {
            return self.snapshot_plan(desired);
        }
        let deltas = self.delta_plan(current, desired, self.max_deltas, |_| true)?;
        let delta_dest = destination(&deltas, current);
        if delta_dest != desired && allow_snapshot {
            let snapshot = self.snapshot_plan(desired)?;
            let snapshot_dest = destination(&snapshot, current);
            if snapshot_dest == desired
                || (delta_dest > desired && snapshot_dest < desired)
                || (snapshot_dest < desired && snapshot_dest > delta_dest)
            {
                return Ok(snapshot);
            }
        }
        Ok(deltas)
    }

    /// Try the nearest snapshot first. A rejected cycle can leave a
    /// snapshot with no way forward, so for a concrete target try older
    /// snapshots too. Keep the nearest landing, breaking ties in favour
    /// of the newer snapshot. A latest-version poll normally stops short
    /// of the sentinel and should never scan the history for it.
    pub(crate) fn snapshot_plan(&self, desired: i64) -> Result<Plan, Error> {
        let mut best = Plan::new();
        let mut tried = HashSet::new();
        let mut limit = desired;
        for _ in 0..=MAX_OLDER_SNAPSHOTS {
            if limit == VERSION_NONE {
                break;
            }
            self.check_cancelled()?;
            let snapshot = match self.retriever.snapshot(limit).map_err(Error::Retriever)? {
                Some(blob @ Blob::Snapshot { version })
                    if version > VERSION_NONE && version <= limit =>
                {
                    blob
                }
                _ => break,
            };
            let version = snapshot.to_version();
            let mut plan = vec![snapshot];
            // Once two paths meet they share the rest of the chain.
            plan.extend(self.delta_plan(version, desired, usize::MAX, |v| !tried.contains(&v))?);
            let reached = destination(&plan, version);
            if reached == desired || desired == LATEST_VERSION {
                return Ok(plan);
            }
            tried.extend(plan.iter().map(|b| b.to_version()));
            if reached > destination(&best, VERSION_NONE) {
                best = plan;
            }
            limit = version - 1;
        }
        Ok(best)
    }

    /// At most `max_deltas` deltas from `current` toward `desired`. Forward
    /// deltas stop before one that would pass `desired`; reverse deltas go
    /// on while above it, so the last may land below it, as in Java.
    fn delta_plan(
        &self,
        mut current: i64,
        desired: i64,
        max_deltas: usize,
        untried: impl Fn(i64) -> bool,
    ) -> Result<Plan, Error> {
        let mut plan = Plan::new();
        let forward = current < desired;
        while plan.len() < max_deltas
            && current != desired
            && (current < desired) == forward
            && untried(current)
        {
            self.check_cancelled()?;
            let found = if forward {
                self.retriever.delta(current, desired)
            } else {
                self.retriever.reverse_delta(current, desired)
            }
            .map_err(Error::Retriever)?;
            // A blob that does not move away from `current` in the right
            // direction is a retriever defect: no blob.
            let blob = match found {
                Some(blob @ Blob::Delta { from, to })
                    if forward && from == current && to > current =>
                {
                    blob
                }
                Some(blob @ Blob::ReverseDelta { from, to })
                    if !forward && from == current && to < current =>
                {
                    blob
                }
                _ => break,
            };
            if forward && blob.to_version() > desired {
                break;
            }
            plan.push(blob);
            current = blob.to_version();
        }
        Ok(plan)
    }

    fn check_cancelled(&self) -> Result<(), Error> {
        if self.cancel.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{self, Read};

    use super::*;
    use crate::consumer::choose_delta;

    /// A blob store that holds names only: enough to plan with.
    pub(crate) struct Inventory(Vec<Blob>);

    impl Inventory {
        pub(crate) fn of(names: &[&str]) -> Inventory {
            Inventory(
                names
                    .iter()
                    .map(|n| Blob::from_local_name(n).unwrap_or_else(|| panic!("{n}")))
                    .collect(),
            )
        }

        fn deltas(&self, current: i64, desired: i64, reverse: bool) -> Option<Blob> {
            let candidates: Vec<Blob> = self
                .0
                .iter()
                .copied()
                .filter(|b| {
                    b.from_version() == Some(current)
                        && matches!(b, Blob::ReverseDelta { .. }) == reverse
                })
                .collect();
            choose_delta(&candidates, desired)
        }
    }

    impl BlobRetriever for Inventory {
        fn snapshot(&self, desired: i64) -> io::Result<Option<Blob>> {
            Ok(self
                .0
                .iter()
                .copied()
                .filter(|b| matches!(b, Blob::Snapshot { version } if *version <= desired))
                .max_by_key(|b| b.to_version()))
        }

        fn delta(&self, current: i64, desired: i64) -> io::Result<Option<Blob>> {
            Ok(self.deltas(current, desired, false))
        }

        fn reverse_delta(&self, current: i64, desired: i64) -> io::Result<Option<Blob>> {
            Ok(self.deltas(current, desired, true))
        }

        fn open(&self, _: &Blob) -> io::Result<Box<dyn Read + Send>> {
            Err(io::ErrorKind::Unsupported.into())
        }
    }

    fn names(plan: &[Blob]) -> String {
        plan.iter()
            .map(Blob::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    }

    const NONE: i64 = VERSION_NONE;
    const LATEST: i64 = crate::consumer::LATEST_VERSION;

    #[test]
    fn older_snapshots_are_tried_only_when_they_improve_a_concrete_target() {
        let inventory = Inventory::of(&[
            "snapshot-1",
            "snapshot-2",
            "snapshot-3",
            "delta-3-4",
            "delta-2-5",
            "delta-1-5",
        ]);
        let cancel = CancelToken::new();
        let planner = Planner {
            retriever: &inventory,
            max_deltas: 32,
            cancel: &cancel,
        };
        assert_eq!(
            names(&planner.snapshot_plan(6).unwrap()),
            "snapshot-2, delta-2-5"
        );
        assert_eq!(
            names(&planner.snapshot_plan(LATEST).unwrap()),
            "snapshot-3, delta-3-4"
        );

        let inventory = Inventory(
            (1..=35)
                .map(|version| Blob::Snapshot { version })
                .chain([
                    Blob::Delta { from: 2, to: 36 },
                    Blob::Delta { from: 3, to: 37 },
                ])
                .collect(),
        );
        let planner = Planner {
            retriever: &inventory,
            ..planner
        };
        assert_eq!(names(&planner.snapshot_plan(36).unwrap()), "snapshot-35");
        assert_eq!(
            names(&planner.snapshot_plan(37).unwrap()),
            "snapshot-3, delta-3-37"
        );
    }

    /// Planning follows Java's `HollowUpdatePlanner` over a blob inventory
    /// (the cases of Go's planner table, which match Java's behaviour).
    #[test]
    fn plans_as_javas_update_planner() {
        let chain5 = [
            "snapshot-1",
            "delta-1-2",
            "delta-2-3",
            "delta-3-4",
            "delta-4-5",
            "reversedelta-5-4",
            "reversedelta-4-3",
            "reversedelta-3-2",
            "reversedelta-2-1",
        ];
        let with = |extra: &[&'static str]| -> Vec<&'static str> {
            extra.iter().copied().chain(chain5).collect()
        };
        // (name, blobs, current, desired, max deltas, snapshots allowed, plan)
        type Case = (
            &'static str,
            Vec<&'static str>,
            i64,
            i64,
            usize,
            bool,
            &'static str,
        );
        let cases: Vec<Case> = vec![
            (
                "initial load of an exact snapshot",
                vec!["snapshot-1", "snapshot-3"],
                NONE,
                3,
                0,
                false,
                "snapshot-3",
            ),
            (
                "initial load: nearest snapshot before, then deltas",
                with(&["snapshot-5"]),
                NONE,
                4,
                0,
                false,
                "snapshot-1, delta-1-2, delta-2-3, delta-3-4",
            ),
            (
                "initial load past the last version stops at the last",
                with(&[]),
                NONE,
                9,
                0,
                false,
                "snapshot-1, delta-1-2, delta-2-3, delta-3-4, delta-4-5",
            ),
            (
                "initial load of the latest version",
                with(&["snapshot-3"]),
                NONE,
                LATEST,
                0,
                false,
                "snapshot-3, delta-3-4, delta-4-5",
            ),
            (
                "initial load before every snapshot",
                vec!["snapshot-3", "delta-3-4"],
                NONE,
                2,
                0,
                false,
                "",
            ),
            ("already there", with(&[]), 3, 3, 32, true, ""),
            ("one delta", with(&[]), 1, 2, 32, true, "delta-1-2"),
            (
                "multi-hop forward",
                with(&[]),
                1,
                5,
                32,
                true,
                "delta-1-2, delta-2-3, delta-3-4, delta-4-5",
            ),
            (
                "multi-hop backward",
                with(&[]),
                5,
                2,
                32,
                true,
                "reversedelta-5-4, reversedelta-4-3, reversedelta-3-2",
            ),
            (
                "a forward delta past the requested version is not taken",
                vec!["snapshot-1", "delta-1-3"],
                1,
                2,
                32,
                true,
                "",
            ),
            (
                "a reverse delta below the requested version is taken",
                vec!["snapshot-1", "reversedelta-5-3", "reversedelta-3-1"],
                5,
                2,
                32,
                true,
                "reversedelta-5-3, reversedelta-3-1",
            ),
            (
                "missing delta: double snapshot",
                vec!["snapshot-1", "snapshot-3", "delta-1-2", "delta-3-4"],
                1,
                4,
                32,
                true,
                "snapshot-3, delta-3-4",
            ),
            (
                "missing delta, double snapshot not allowed: as far as deltas go",
                vec!["snapshot-1", "snapshot-3", "delta-1-2", "delta-3-4"],
                1,
                4,
                32,
                false,
                "delta-1-2",
            ),
            (
                "too many deltas: double snapshot",
                with(&["snapshot-4"]),
                1,
                5,
                2,
                true,
                "snapshot-4, delta-4-5",
            ),
            (
                "too many deltas: a snapshot plan may start from the same snapshot",
                with(&[]),
                1,
                5,
                2,
                true,
                "snapshot-1, delta-1-2, delta-2-3, delta-3-4, delta-4-5",
            ),
            (
                "too many deltas, double snapshot not allowed: deltas",
                with(&[]),
                1,
                5,
                2,
                false,
                "delta-1-2, delta-2-3",
            ),
            (
                "zero deltas allowed: always a snapshot",
                with(&["snapshot-2"]),
                1,
                2,
                0,
                true,
                "snapshot-2",
            ),
            (
                "snapshot below the delta plan's landing is not taken",
                vec!["snapshot-1", "delta-1-2", "delta-2-3", "snapshot-0"],
                1,
                5,
                32,
                true,
                "delta-1-2, delta-2-3",
            ),
            (
                "snapshot nearer than the delta plan's landing is taken",
                vec!["snapshot-1", "delta-1-2", "snapshot-4"],
                1,
                5,
                32,
                true,
                "snapshot-4",
            ),
            (
                "reverse deltas overshoot, snapshot lands exactly",
                vec!["snapshot-2", "reversedelta-5-1"],
                5,
                2,
                32,
                true,
                "snapshot-2",
            ),
            (
                "no delta and no reachable snapshot: empty",
                vec!["snapshot-1", "delta-1-2", "delta-2-3"],
                3,
                5,
                32,
                true,
                "",
            ),
            (
                "latest from an existing state",
                with(&[]),
                2,
                LATEST,
                32,
                true,
                "delta-2-3, delta-3-4, delta-4-5",
            ),
            // A failed cycle left delta-1-2; the producer then published
            // delta-1-3 from the same version.
            (
                "of two deltas from one version, the one that reaches the version",
                vec!["snapshot-1", "delta-1-2", "delta-1-3", "delta-3-4"],
                1,
                4,
                32,
                true,
                "delta-1-3, delta-3-4",
            ),
            (
                "of two deltas from one version, never one past the version",
                vec!["snapshot-1", "delta-1-2", "delta-1-3"],
                1,
                2,
                32,
                true,
                "delta-1-2",
            ),
        ];
        for (name, blobs, current, desired, max_deltas, allow, want) in cases {
            let inventory = Inventory::of(&blobs);
            let cancel = CancelToken::new();
            let planner = Planner {
                retriever: &inventory,
                max_deltas,
                cancel: &cancel,
            };
            let plan = planner.plan(current, desired, allow).unwrap();
            assert_eq!(names(&plan), want, "{name}");
        }
    }

    /// A retriever that returns blobs going nowhere must not make the
    /// planner loop.
    #[test]
    fn blobs_that_do_not_move_are_ignored() {
        struct Defective;
        impl BlobRetriever for Defective {
            fn snapshot(&self, _: i64) -> io::Result<Option<Blob>> {
                Ok(Some(Blob::Delta { from: 0, to: 1 }))
            }
            fn delta(&self, current: i64, _: i64) -> io::Result<Option<Blob>> {
                Ok(Some(Blob::Delta {
                    from: current,
                    to: current,
                }))
            }
            fn reverse_delta(&self, current: i64, _: i64) -> io::Result<Option<Blob>> {
                Ok(Some(Blob::ReverseDelta {
                    from: current,
                    to: current + 1,
                }))
            }
            fn open(&self, _: &Blob) -> io::Result<Box<dyn Read + Send>> {
                Err(io::ErrorKind::Unsupported.into())
            }
        }
        let cancel = CancelToken::new();
        let planner = Planner {
            retriever: &Defective,
            max_deltas: usize::MAX,
            cancel: &cancel,
        };
        assert!(planner.plan(1, 3, true).unwrap().is_empty());
        assert!(planner.plan(3, 1, true).unwrap().is_empty());
        assert!(planner.plan(NONE, 3, true).unwrap().is_empty());
    }

    #[test]
    fn a_cancelled_token_stops_planning() {
        let inventory = Inventory::of(&["snapshot-1", "delta-1-2"]);
        let cancel = CancelToken::new();
        cancel.cancel();
        let planner = Planner {
            retriever: &inventory,
            max_deltas: 32,
            cancel: &cancel,
        };
        assert!(matches!(planner.plan(1, 2, true), Err(Error::Cancelled)));
        assert!(matches!(planner.plan(NONE, 2, true), Err(Error::Cancelled)));
    }

    #[test]
    fn plan_accessors() {
        let plan = [
            Blob::Snapshot { version: 3 },
            Blob::Delta { from: 3, to: 4 },
        ];
        assert!(is_snapshot_plan(&plan));
        assert_eq!(destination(&plan, 1), 4);
        assert!(!is_snapshot_plan(&[]));
        assert_eq!(destination(&[], 7), 7);
    }
}
