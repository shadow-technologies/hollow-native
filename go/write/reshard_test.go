// SPDX-License-Identifier: Apache-2.0

package write_test

import (
	"bytes"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// reshardModel is an object type and a list, set and map of it.
func reshardModel(t *testing.T) *write.Engine {
	t.Helper()
	e := write.New()
	e.SetTargetMaxTypeShardSize(256)
	e.SetTypeResharding(true)
	for _, s := range []schema.Schema{
		must(schema.Object("T", []schema.Field{{Name: "v", Type: schema.Long}, {Name: "s", Type: schema.String}})),
		must(schema.List("L", "T")),
		must(schema.Set("S", "T")),
		must(schema.Map("M", "T", "T")),
	} {
		if err := e.AddType(s); err != nil {
			t.Fatal(err)
		}
	}
	return e
}

// populate adds n records of each type.
func populate(t *testing.T, e *write.Engine, n int) {
	t.Helper()
	for i := range n {
		o, err := e.Add("T", write.Record{"v": int64(i), "s": "a string to give the records some size"})
		if err != nil {
			t.Fatal(err)
		}
		refs := []write.Ref{write.Ref(o), write.Ref(o / 2)}
		if _, err := e.AddList("L", refs); err != nil {
			t.Fatal(err)
		}
		if _, err := e.AddSet("S", refs); err != nil {
			t.Fatal(err)
		}
		if _, err := e.AddMap("M", []write.MapEntry{{Key: write.Ref(o), Value: write.Ref(o / 2)}}); err != nil {
			t.Fatal(err)
		}
	}
}

func shardCounts(state *read.Engine) map[string]int32 {
	out := map[string]int32{}
	for _, ts := range state.Types {
		out[ts.Schema.Name] = ts.NumShards
	}
	return out
}

// TestTypeResharding grows and shrinks a state with resharding allowed:
// every cycle moves each type's shard count at most one step (x2 or /2)
// towards what its size calls for, the delta carries the new count and the
// reverse delta the old one, and the header tag names the changes.
func TestTypeResharding(t *testing.T) {
	e := reshardModel(t)
	populate(t, e, 10)
	state := cycle(t, e, nil)
	first := shardCounts(state)
	if _, ok := state.Header.HeaderTags[write.HeaderTagTypeReshardingInvoked]; ok {
		t.Fatalf("the first cycle carries a resharding tag")
	}

	sizes := []int{80, 640, 640, 640, 640, 10, 10, 10, 10, 10}
	previous := first
	grew, shrank := false, false
	for _, n := range sizes {
		e.DeleteHeaderTag(write.HeaderTagTypeReshardingInvoked) // as the producer does every cycle
		populate(t, e, n)
		next := cycle(t, e, state) // checks the delta and reverse delta
		counts := shardCounts(next)
		var want []string
		for _, ts := range next.Types {
			name := ts.Schema.Name
			was, now := previous[name], counts[name]
			if now != was && now != 2*was && now != was/2 {
				t.Fatalf("type %s went from %d to %d shards in one cycle", name, was, now)
			}
			grew = grew || now > was
			shrank = shrank || now < was
			if now != was {
				want = append(want, name)
			}
		}
		tag := next.Header.HeaderTags[write.HeaderTagTypeReshardingInvoked]
		for _, name := range want {
			if !bytes.Contains([]byte(tag), []byte(name+":(")) {
				t.Fatalf("resharding tag %q does not name %s", tag, name)
			}
		}
		if len(want) == 0 && tag != "" {
			t.Fatalf("resharding tag %q in a cycle without resharding", tag)
		}
		previous, state = counts, next
	}
	if !grew || !shrank {
		t.Fatalf("expected types to grow and shrink their shard counts (grew %v, shrank %v)", grew, shrank)
	}
}

// TestReshardingReverseDeltaKeepsOldShardCount applies a cycle's reverse
// delta to its snapshot and checks the state returns to the old shard
// counts.
func TestReshardingReverseDeltaKeepsOldShardCount(t *testing.T) {
	e := reshardModel(t)
	populate(t, e, 20)
	first := cycle(t, e, nil)
	populate(t, e, 200)
	next := snapshot(t, e)
	var reverse bytes.Buffer
	if err := e.WriteReverseDelta(&reverse); err != nil {
		t.Fatal(err)
	}
	if shardCounts(next)["T"] != 2*shardCounts(first)["T"] {
		t.Fatalf("T went from %d to %d shards, want doubled", shardCounts(first)["T"], shardCounts(next)["T"])
	}
	if err := next.ApplyDelta(&reverse); err != nil {
		t.Fatal(err)
	}
	if got, want := shardCounts(next), shardCounts(first); !equalCounts(got, want) {
		t.Fatalf("reverse delta leads to shard counts %v, want %v", got, want)
	}
}

func equalCounts(a, b map[string]int32) bool {
	if len(a) != len(b) {
		return false
	}
	for k, v := range a {
		if b[k] != v {
			return false
		}
	}
	return true
}

// TestReshardingWithoutRecordChanges mirrors Java: after a cycle that
// reshards, the next cycle counts as changed even when no record changed
// (testChangingNumShardsWithoutChangesInPopulatedOrdinals), and a type
// whose shard count changes is part of the delta although its records did
// not.
func TestReshardingWithoutRecordChanges(t *testing.T) {
	e := reshardModel(t)
	populate(t, e, 20)
	state := cycle(t, e, nil)
	populate(t, e, 400) // needs several doublings
	state = cycle(t, e, state)
	populate(t, e, 400)
	if !e.HasChangedSinceLastCycle() {
		t.Fatalf("a cycle after a reshard reports no change")
	}
	before := shardCounts(state)
	state = cycle(t, e, state)
	if after := shardCounts(state); after["T"] != 2*before["T"] {
		t.Fatalf("T went from %d to %d shards with unchanged records, want doubled", before["T"], after["T"])
	}
}

// TestReshardingAppliesToPinnedTypesAndResets checks that a fixed shard
// count is resharded too (as in Java, where resharding overrides
// @HollowShardLargeType), that without resharding counts stay, and that
// ResetToLastPrepareForNextCycle restores the count of the last cycle.
func TestReshardingAppliesToPinnedTypesAndResets(t *testing.T) {
	for _, allow := range []bool{false, true} {
		e := write.New()
		e.SetTargetMaxTypeShardSize(256)
		e.SetTypeResharding(allow)
		if err := e.AddTypeWithShards(must(schema.Object("T", []schema.Field{{Name: "v", Type: schema.Long}, {Name: "s", Type: schema.String}})), 1); err != nil {
			t.Fatal(err)
		}
		add := func(n int) {
			for i := range n {
				if _, err := e.Add("T", write.Record{"v": int64(i), "s": "a string to give the records some size"}); err != nil {
					t.Fatal(err)
				}
			}
		}
		add(3) // fits one shard
		state := cycle(t, e, nil)
		add(300)
		var buf bytes.Buffer
		if err := e.WriteSnapshot(&buf); err != nil {
			t.Fatal(err)
		}
		want := int32(1)
		if allow {
			want = 2
		}
		if got := e.NumShards("T"); got != want {
			t.Fatalf("allow=%v: T has %d shards, want %d", allow, got, want)
		}
		e.ResetToLastPrepareForNextCycle()
		if got := e.NumShards("T"); got != 1 {
			t.Fatalf("allow=%v: after reset T has %d shards, want 1", allow, got)
		}
		add(300)
		cycle(t, e, state)
	}
}
