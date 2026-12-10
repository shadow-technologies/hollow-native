// SPDX-License-Identifier: Apache-2.0

package validation

import (
	"math"
	"testing"
)

// Java's RecordCountVarianceValidatorTests.testGetChangePercent: the
// percentage is computed in float32 as Java computes it.
func TestChangePercent(t *testing.T) {
	for _, c := range []struct {
		latest, previous int
		want             float32
	}{
		{0, 28382664, 99.99999652463547},
		{1, 283, 99.646645},
	} {
		if got := changePercent(c.latest, c.previous); math.Float32bits(got) != math.Float32bits(c.want) {
			t.Errorf("changePercent(%d, %d) = %v, want %v", c.latest, c.previous, got, c.want)
		}
	}
}

func TestJavaFloatCompare(t *testing.T) {
	negZero := float32(math.Copysign(0, -1))
	nan := float32(math.NaN())
	for _, c := range []struct {
		a, b float32
		want int
	}{
		{1, 2, -1}, {2, 1, 1}, {1, 1, 0}, {0, negZero, 1}, {negZero, 0, -1}, {nan, 1, 1}, {1, nan, -1}, {nan, nan, 0},
	} {
		if got := javaFloatCompare(c.a, c.b); got != c.want {
			t.Errorf("javaFloatCompare(%v, %v) = %d, want %d", c.a, c.b, got, c.want)
		}
	}
}
