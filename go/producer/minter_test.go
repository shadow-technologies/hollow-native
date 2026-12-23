// SPDX-License-Identifier: Apache-2.0

package producer

import (
	"sync/atomic"
	"testing"
)

func TestMinterCarriesIntoNextYearAndHandlesClockRollback(t *testing.T) {
	var last atomic.Int64
	const seconds = 1735689599 // 2024-12-31 23:59:59 UTC
	check := func(at, want int64) {
		t.Helper()
		if got := mintAt(&last, at); got != want {
			t.Fatalf("mintAt(%d) = %d, want %d", at, got, want)
		}
	}
	for n := int64(1); n <= 999; n++ {
		check(seconds, 20241231235959000+n)
	}
	check(seconds, 20250101000000000)
	check(seconds-1, 20250101000000001)
	check(seconds+2, 20250101000001001)
}
