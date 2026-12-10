// SPDX-License-Identifier: Apache-2.0

package javafmt

import (
	"math"
	"testing"
)

func TestFloat(t *testing.T) {
	for _, c := range []struct {
		f    float64
		bits int
		want string
	}{
		{1, 32, "1.0"},
		{10, 32, "10.0"},
		{float64(float32(100.0) / 3), 32, "33.333332"},
		{1e7, 32, "1.0E7"},
		{1.5e-4, 64, "1.5E-4"},
		{0.001, 64, "0.001"},
		{0, 32, "0.0"},
		{math.NaN(), 32, "NaN"},
		{math.Inf(-1), 64, "-Infinity"},
		{123456789, 64, "1.23456789E8"},
	} {
		if got := Float(c.f, c.bits); got != c.want {
			t.Errorf("Float(%v, %d) = %q, want %q", c.f, c.bits, got, c.want)
		}
	}
}

func TestFixed(t *testing.T) {
	for _, c := range []struct {
		f    float32
		want string
	}{
		{0.125, "0.13"}, // Java rounds half up; fmt would print 0.12
		{33.333332, "33.33"},
		{99.995, "100.00"},
		{1, "1.00"},
		{0, "0.00"},
		{-0.001, "0.00"},
		{200, "200.00"},
	} {
		if got := Fixed(c.f, 2); got != c.want {
			t.Errorf("Fixed(%v, 2) = %q, want %q", c.f, got, c.want)
		}
	}
}

func TestArray(t *testing.T) {
	if got := Array([]any{int32(1), "a", nil, float32(2)}); got != "[1, a, null, 2.0]" {
		t.Errorf("Array = %q", got)
	}
}
