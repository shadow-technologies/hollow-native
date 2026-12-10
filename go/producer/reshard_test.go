// SPDX-License-Identifier: Apache-2.0

package producer

import (
	"fmt"
	"strings"
	"testing"
)

func TestTypeReshardingRequiresIntegrityCheck(t *testing.T) {
	_, err := New(NewInMemoryPublisher(), WithTypeResharding(true), WithIntegrityCheck(false))
	if err == nil || !strings.Contains(err.Error(), "integrity check") {
		t.Fatalf("New() error = %v, want an error about the integrity check", err)
	}
	if _, err := New(NewInMemoryPublisher(), WithTypeResharding(true)); err != nil {
		t.Fatalf("New() error = %v", err)
	}
}

// TestTypeResharding grows and shrinks a chain with resharding: shard
// counts follow the data a step per cycle, the cycle's tags name the
// resharded types (and only that cycle's), and the chain holds Hollow's
// integrity invariant forward and backward. Restoring and continuing works.
func TestTypeResharding(t *testing.T) {
	pub := NewInMemoryPublisher()
	p := newTestProducer(t, pub, WithTargetMaxTypeShardSize(64), WithTypeResharding(true))
	titles := func(n int) []string {
		out := make([]string, n)
		for i := range out {
			out[i] = fmt.Sprintf("title %d", i)
		}
		return out
	}
	var versions []int64
	shards := map[int64]int32{}
	for _, n := range []int{4, 40, 400, 400, 400, 40, 4, 4} {
		v := mustCycle(t, p, movies(titles(n)...))
		if len(versions) > 0 && versions[len(versions)-1] == v {
			continue
		}
		versions = append(versions, v)
		state := snapshotOf(t, pub, v)
		movie, _ := state.Type("Movie")
		shards[v] = movie.NumShards
		tag := state.Header.HeaderTags[HeaderTagTypeReshardingInvoked]
		if len(versions) > 1 {
			before := shards[versions[len(versions)-2]]
			changed := before != movie.NumShards
			if changed != strings.Contains(tag, "Movie:(") {
				t.Fatalf("version %d: Movie %d -> %d shards, tag %q", v, before, movie.NumShards, tag)
			}
			if changed && !strings.Contains(tag, fmt.Sprintf("Movie:(%d,%d)", before, movie.NumShards)) {
				t.Fatalf("version %d: tag %q", v, tag)
			}
		}
	}
	distinct := map[int32]bool{}
	for _, n := range shards {
		distinct[n] = true
	}
	if len(distinct) < 3 {
		t.Fatalf("Movie shard counts over the chain: %v; expected resharding", shards)
	}
	requireChain(t, pub, versions...)

	// Restore the middle of the chain and continue it.
	middle := versions[len(versions)/2]
	q := newTestProducer(t, pub, WithTargetMaxTypeShardSize(64), WithTypeResharding(true))
	if err := q.RestoreState(middle, snapshotOf(t, pub, middle)); err != nil {
		t.Fatal(err)
	}
	next := mustCycle(t, q, movies(titles(4)...))
	data, ok := pub.Delta(middle, next)
	state := snapshotOf(t, pub, middle)
	applyDelta(t, state, data, ok, "delta from the restored state")
}
