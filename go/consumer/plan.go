// SPDX-License-Identifier: Apache-2.0

package consumer

import (
	"context"
	"math"
	"strings"
)

// UpdatePlan is the sequence of transitions a refresh applies: one snapshot
// followed by deltas, or deltas (forward or reverse) alone. It is Java's
// HollowUpdatePlan.
type UpdatePlan []Blob

// IsSnapshotPlan reports whether the plan starts with a snapshot.
func (p UpdatePlan) IsSnapshotPlan() bool { return len(p) > 0 && p[0].IsSnapshot() }

// Destination returns the version the plan ends at, or VersionNone for an
// empty plan.
func (p UpdatePlan) Destination() int64 {
	if len(p) == 0 {
		return VersionNone
	}
	return p[len(p)-1].ToVersion
}

// destinationFrom returns the version the plan ends at when applied to
// current: current itself for an empty plan.
func (p UpdatePlan) destinationFrom(current int64) int64 {
	if len(p) == 0 {
		return current
	}
	return p.Destination()
}

// String lists the transitions, as "snapshot-1, delta-1-2".
func (p UpdatePlan) String() string {
	names := make([]string, len(p))
	for i, b := range p {
		names[i] = b.String()
	}
	return strings.Join(names, ", ")
}

// planner is Java's HollowUpdatePlanner.
type planner struct {
	r         BlobRetriever
	maxDeltas int // per plan from an existing state, as DoubleSnapshotConfig sets
}

// planInitializing plans the load of desired into an empty consumer.
func (p planner) planInitializing(ctx context.Context, desired int64) (UpdatePlan, error) {
	return p.plan(ctx, VersionNone, desired, true)
}

// plan plans the update from current to desired. A snapshot plan is
// chosen when the deltas do not reach desired, snapshots are allowed, and
// the snapshot plan lands on desired or nearer to it below.
func (p planner) plan(ctx context.Context, current, desired int64, allowSnapshot bool) (UpdatePlan, error) {
	if desired == current {
		return nil, nil
	}
	if current == VersionNone {
		return p.snapshotPlan(ctx, desired)
	}
	deltas, err := p.deltaPlan(ctx, current, desired, p.maxDeltas, nil)
	if err != nil {
		return nil, err
	}
	deltaDest := deltas.destinationFrom(current)
	if deltaDest != desired && allowSnapshot {
		snap, err := p.snapshotPlan(ctx, desired)
		if err != nil {
			return nil, err
		}
		snapDest := snap.destinationFrom(current)
		if snapDest == desired ||
			(deltaDest > desired && snapDest < desired) ||
			(snapDest < desired && snapDest > deltaDest) {
			return snap, nil
		}
	}
	return deltas, nil
}

// A failed cycle can leave a snapshot on a dead branch. Bound the extra
// store lookups when the requested version really is missing.
const maxEarlierSnapshots = 32

// snapshotPlan starts from the nearest snapshot at or before desired. If
// that path stalls, an earlier snapshot may have a delta past the branch.
// Prefer the highest destination, breaking ties in favor of the newer
// snapshot. VersionLatest has no concrete goal to fall short of.
func (p planner) snapshotPlan(ctx context.Context, desired int64) (UpdatePlan, error) {
	var best UpdatePlan
	var visited map[int64]bool
	limit := desired
	for i := 0; i <= maxEarlierSnapshots && limit > VersionNone; i++ {
		if err := ctx.Err(); err != nil {
			return nil, err
		}
		snap, ok, err := p.r.SnapshotBlob(ctx, limit)
		if err != nil {
			return nil, err
		}
		if !ok || !snap.IsSnapshot() || snap.ToVersion > limit || snap.ToVersion == VersionNone {
			break
		}
		deltas, err := p.deltaPlan(ctx, snap.ToVersion, desired, math.MaxInt, visited)
		if err != nil {
			return nil, err
		}
		if deltas.destinationFrom(snap.ToVersion) > best.Destination() {
			best = append(UpdatePlan{snap}, deltas...)
		}
		if desired == VersionLatest || best.Destination() == desired {
			break
		}
		// Rejoining a path already explored cannot improve the plan.
		if visited == nil {
			visited = make(map[int64]bool)
		}
		visited[snap.ToVersion] = true
		for _, d := range deltas {
			visited[d.ToVersion] = true
		}
		limit = snap.ToVersion - 1
	}
	return best, nil
}

// deltaPlan follows at most maxDeltas deltas from current toward desired.
// Forward deltas stop before one that would pass desired; reverse deltas
// continue while above desired, so, as in Java, the last may land below it.
func (p planner) deltaPlan(ctx context.Context, current, desired int64, maxDeltas int, visited map[int64]bool) (UpdatePlan, error) {
	var plan UpdatePlan
	forward := current < desired
	for n := 0; n < maxDeltas && (forward && current < desired || !forward && current > desired); n++ {
		if err := ctx.Err(); err != nil {
			return nil, err
		}
		if visited[current] {
			break
		}
		var (
			b   Blob
			ok  bool
			err error
		)
		if forward {
			b, ok, err = p.r.DeltaBlob(ctx, current, desired)
		} else {
			b, ok, err = p.r.ReverseDeltaBlob(ctx, current, desired)
		}
		if err != nil {
			return nil, err
		}
		// A blob that does not move away from current in the right
		// direction is a retriever defect; treat it as no blob.
		if !ok || b.FromVersion != current || forward && b.ToVersion <= current || !forward && b.ToVersion >= current {
			break
		}
		if forward && b.ToVersion > desired {
			break
		}
		plan = append(plan, b)
		current = b.ToVersion
	}
	return plan, nil
}
