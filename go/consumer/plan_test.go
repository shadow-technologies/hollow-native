// SPDX-License-Identifier: Apache-2.0

package consumer

import (
	"context"
	"math"
	"testing"
)

// Planning follows Java's HollowUpdatePlanner over a blob inventory.
func TestPlanner(t *testing.T) {
	chain5 := []string{"snapshot-1", "delta-1-2", "delta-2-3", "delta-3-4", "delta-4-5",
		"reversedelta-5-4", "reversedelta-4-3", "reversedelta-3-2", "reversedelta-2-1"}
	tests := []struct {
		name          string
		blobs         []string
		current       int64
		desired       int64
		maxDeltas     int
		allowSnapshot bool
		want          string
	}{
		{name: "initial load of an exact snapshot", blobs: []string{"snapshot-1", "snapshot-3"},
			current: VersionNone, desired: 3, want: "snapshot-3"},
		{name: "initial load: nearest snapshot before, then deltas", blobs: append([]string{"snapshot-5"}, chain5...),
			current: VersionNone, desired: 4, want: "snapshot-1, delta-1-2, delta-2-3, delta-3-4"},
		{name: "initial load past the last version stops at the last", blobs: chain5,
			current: VersionNone, desired: 9, want: "snapshot-1, delta-1-2, delta-2-3, delta-3-4, delta-4-5"},
		{name: "earlier snapshot gets closer to a missing version", blobs: []string{"snapshot-1", "snapshot-3", "delta-1-4"},
			current: VersionNone, desired: 5, want: "snapshot-1, delta-1-4"},
		{name: "keep nearer snapshot on a tie", blobs: []string{"snapshot-1", "snapshot-3", "delta-1-3", "delta-3-4"},
			current: VersionNone, desired: 5, want: "snapshot-3, delta-3-4"},
		{name: "initial load of the latest version", blobs: append([]string{"snapshot-3"}, chain5...),
			current: VersionNone, desired: VersionLatest, want: "snapshot-3, delta-3-4, delta-4-5"},
		{name: "initial load before every snapshot", blobs: []string{"snapshot-3", "delta-3-4"},
			current: VersionNone, desired: 2, want: ""},
		{name: "already there", blobs: chain5, current: 3, desired: 3, want: ""},
		{name: "one delta", blobs: chain5, current: 1, desired: 2, maxDeltas: 32, allowSnapshot: true,
			want: "delta-1-2"},
		{name: "multi-hop forward", blobs: chain5, current: 1, desired: 5, maxDeltas: 32, allowSnapshot: true,
			want: "delta-1-2, delta-2-3, delta-3-4, delta-4-5"},
		{name: "multi-hop backward", blobs: chain5, current: 5, desired: 2, maxDeltas: 32, allowSnapshot: true,
			want: "reversedelta-5-4, reversedelta-4-3, reversedelta-3-2"},
		{name: "a forward delta past the requested version is not taken", blobs: []string{"snapshot-1", "delta-1-3"},
			current: 1, desired: 2, maxDeltas: 32, allowSnapshot: true, want: ""},
		{name: "a reverse delta below the requested version is taken", blobs: []string{"snapshot-1", "reversedelta-5-3", "reversedelta-3-1"},
			current: 5, desired: 2, maxDeltas: 32, allowSnapshot: true, want: "reversedelta-5-3, reversedelta-3-1"},
		{name: "missing delta: double snapshot", blobs: []string{"snapshot-1", "snapshot-3", "delta-1-2", "delta-3-4"},
			current: 1, desired: 4, maxDeltas: 32, allowSnapshot: true, want: "snapshot-3, delta-3-4"},
		{name: "missing delta, double snapshot not allowed: as far as deltas go", blobs: []string{"snapshot-1", "snapshot-3", "delta-1-2", "delta-3-4"},
			current: 1, desired: 4, maxDeltas: 32, allowSnapshot: false, want: "delta-1-2"},
		{name: "too many deltas: double snapshot", blobs: append([]string{"snapshot-4"}, chain5...),
			current: 1, desired: 5, maxDeltas: 2, allowSnapshot: true, want: "snapshot-4, delta-4-5"},
		{name: "too many deltas: a snapshot plan may start from the same snapshot", blobs: chain5,
			current: 1, desired: 5, maxDeltas: 2, allowSnapshot: true, want: "snapshot-1, delta-1-2, delta-2-3, delta-3-4, delta-4-5"},
		{name: "too many deltas, double snapshot not allowed: deltas", blobs: chain5,
			current: 1, desired: 5, maxDeltas: 2, allowSnapshot: false, want: "delta-1-2, delta-2-3"},
		{name: "zero deltas allowed: always a snapshot", blobs: append([]string{"snapshot-2"}, chain5...),
			current: 1, desired: 2, maxDeltas: 0, allowSnapshot: true, want: "snapshot-2"},
		{name: "snapshot below the delta plan's landing is not taken", blobs: []string{"snapshot-1", "delta-1-2", "delta-2-3", "snapshot-0"},
			current: 1, desired: 5, maxDeltas: 32, allowSnapshot: true, want: "delta-1-2, delta-2-3"},
		{name: "snapshot nearer than the delta plan's landing is taken", blobs: []string{"snapshot-1", "delta-1-2", "snapshot-4"},
			current: 1, desired: 5, maxDeltas: 32, allowSnapshot: true, want: "snapshot-4"},
		{name: "reverse deltas overshoot, snapshot lands exactly", blobs: []string{"snapshot-2", "reversedelta-5-1"},
			current: 5, desired: 2, maxDeltas: 32, allowSnapshot: true, want: "snapshot-2"},
		{name: "no delta and no reachable snapshot: empty", blobs: []string{"snapshot-1", "delta-1-2", "delta-2-3"},
			current: 3, desired: 5, maxDeltas: 32, allowSnapshot: true, want: ""},
		{name: "latest from an existing state", blobs: chain5, current: 2, desired: VersionLatest, maxDeltas: 32, allowSnapshot: true,
			want: "delta-2-3, delta-3-4, delta-4-5"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			p := planner{r: inventoryOf(tt.blobs...), maxDeltas: tt.maxDeltas}
			plan, err := p.plan(context.Background(), tt.current, tt.desired, tt.allowSnapshot)
			if err != nil {
				t.Fatalf("plan() error = %v", err)
			}
			if got := plan.String(); got != tt.want {
				t.Fatalf("plan(%s -> %s) = %q, want %q", ver(tt.current), ver(tt.desired), got, tt.want)
			}
		})
	}
}

type countingSnapshots struct {
	inventory
	lookups int
}

func (r *countingSnapshots) SnapshotBlob(_ context.Context, desired int64) (Blob, bool, error) {
	r.lookups++
	return SnapshotOf(desired - 1), true, nil
}

func TestEarlierSnapshotSearchIsBounded(t *testing.T) {
	r := &countingSnapshots{}
	p := planner{r: r}
	plan, err := p.snapshotPlan(context.Background(), 100)
	if err != nil || plan.Destination() != 99 || r.lookups != 1+maxEarlierSnapshots {
		t.Fatalf("plan = %v, %v after %d lookups", plan, err, r.lookups)
	}
	r.lookups = 0
	plan, err = p.snapshotPlan(context.Background(), VersionLatest)
	if err != nil || plan.Destination() != VersionLatest-1 || r.lookups != 1 {
		t.Fatalf("latest plan = %v, %v after %d lookups", plan, err, r.lookups)
	}
}

func TestUpdatePlanAccessors(t *testing.T) {
	plan := UpdatePlan{SnapshotOf(3), DeltaOf(3, 4)}
	if !plan.IsSnapshotPlan() || plan.Destination() != 4 {
		t.Fatalf("plan %s: IsSnapshotPlan %v, Destination %d", plan, plan.IsSnapshotPlan(), plan.Destination())
	}
	var empty UpdatePlan
	if empty.IsSnapshotPlan() || empty.Destination() != VersionNone || empty.destinationFrom(7) != 7 {
		t.Fatalf("empty plan accessors wrong")
	}
}

// A retriever that reports blobs going nowhere must not make the planner
// loop.
func TestPlannerIgnoresBlobsThatDoNotMove(t *testing.T) {
	inv := inventory{DeltaOf(2, 1): nil, {Kind: "delta", FromVersion: 1, ToVersion: 1}: nil}
	p := planner{r: inv, maxDeltas: math.MaxInt}
	plan, err := p.plan(context.Background(), 1, 3, false)
	if err != nil || len(plan) != 0 {
		t.Fatalf("plan = %s, %v; want empty", plan, err)
	}
}

func TestPlannerStopsOnCancelledContext(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	p := planner{r: inventoryOf("snapshot-1", "delta-1-2"), maxDeltas: 32}
	if _, err := p.plan(ctx, 1, 2, true); err == nil {
		t.Fatalf("plan with a cancelled context succeeded")
	}
}
