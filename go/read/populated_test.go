// SPDX-License-Identifier: Apache-2.0

package read

import (
	"math/rand/v2"
	"testing"
)

func TestCheckShardBoundsMatchesModel(t *testing.T) {
	rng := rand.New(rand.NewPCG(3, 4))
	for round := 0; round < 2000; round++ {
		numShards := 1 << rng.IntN(4)
		shardMax := make([]int32, numShards)
		for i := range shardMax {
			shardMax[i] = int32(rng.IntN(300)) - 1
		}
		words := make([]uint64, rng.IntN(20))
		for i := range words {
			words[i] = rng.Uint64() & rng.Uint64() & rng.Uint64()
		}
		// Mostly in-bounds sets: clear what lies beyond a shard's data
		// unless this round keeps a stray bit.
		stray := rng.IntN(3) == 0
		shift := shardShift(numShards)
		want := true
		for o := range populatedOrdinals(words) {
			if o>>shift > shardMax[int(o)&(numShards-1)] {
				if !stray {
					words[o>>6] &^= 1 << (o & 63)
				} else {
					want = false
				}
			}
		}
		if got := checkShardBounds(words, shardMax) == nil; got != want {
			t.Fatalf("round %d: checkShardBounds ok = %v, want %v (shards %v)", round, got, want, shardMax)
		}
	}
}
