// SPDX-License-Identifier: Apache-2.0

// Package javafmt formats values as Java's String.valueOf and
// String.format do, for messages that must read as Java's.
package javafmt

import (
	"fmt"
	"math"
	"strconv"
	"strings"
)

// String renders a value as Java's String.valueOf renders the boxed value:
// nil as "null", float32 as Float.toString and float64 as Double.toString
// ("1.0", "33.333332", "1.0E7", "NaN"), a slice of keys as
// Arrays.toString ("[1, a]"), and other values as fmt's %v does.
func String(v any) string {
	switch x := v.(type) {
	case nil:
		return "null"
	case float32:
		return Float(float64(x), 32)
	case float64:
		return Float(x, 64)
	case string:
		return x
	case []any:
		return Array(x)
	}
	return fmt.Sprint(v)
}

// Array renders values as Java's Arrays.toString(Object[]) does.
func Array(values []any) string {
	var sb strings.Builder
	sb.WriteByte('[')
	for i, v := range values {
		if i > 0 {
			sb.WriteString(", ")
		}
		sb.WriteString(String(v))
	}
	sb.WriteByte(']')
	return sb.String()
}

// Float formats f as Java's Float.toString (bitSize 32) or Double.toString
// (bitSize 64): the shortest digits that identify the value, in plain
// notation with at least one fractional digit when 1e-3 <= |f| < 1e7, and
// as d.dddE±n otherwise.
func Float(f float64, bitSize int) string {
	switch {
	case math.IsNaN(f):
		return "NaN"
	case math.IsInf(f, 1):
		return "Infinity"
	case math.IsInf(f, -1):
		return "-Infinity"
	case f == 0:
		if math.Signbit(f) {
			return "-0.0"
		}
		return "0.0"
	}
	if a := math.Abs(f); a >= 1e-3 && a < 1e7 {
		s := strconv.FormatFloat(f, 'f', -1, bitSize)
		if !strings.Contains(s, ".") {
			s += ".0"
		}
		return s
	}
	mant, exp, _ := strings.Cut(strconv.FormatFloat(f, 'e', -1, bitSize), "e")
	if !strings.Contains(mant, ".") {
		mant += ".0"
	}
	n, _ := strconv.Atoi(exp)
	return mant + "E" + strconv.Itoa(n)
}

// Fixed formats a float32 as Java's String.format("%.Nf", f) does with
// N = prec: Java formats the float's Float.toString digits, rounding half
// up, where fmt rounds the binary value half to even.
func Fixed(f float32, prec int) string {
	if math.IsNaN(float64(f)) || math.IsInf(float64(f), 0) {
		return Float(float64(f), 32)
	}
	digits := strconv.FormatFloat(float64(f), 'f', -1, 32)
	neg := strings.HasPrefix(digits, "-")
	digits = strings.TrimPrefix(digits, "-")
	intPart, frac, _ := strings.Cut(digits, ".")
	if len(frac) <= prec {
		frac += strings.Repeat("0", prec-len(frac))
		return sign(neg) + intPart + dot(prec) + frac
	}
	roundUp := frac[prec] >= '5'
	num := []byte(intPart + frac[:prec])
	if roundUp {
		i := len(num) - 1
		for ; i >= 0; i-- {
			if num[i] == '9' {
				num[i] = '0'
				continue
			}
			num[i]++
			break
		}
		if i < 0 {
			num = append([]byte{'1'}, num...)
		}
	}
	s := string(num)
	whole, fracOut := s[:len(s)-prec], s[len(s)-prec:]
	if allZero(whole + fracOut) {
		neg = false
	}
	return sign(neg) + whole + dot(prec) + fracOut
}

func sign(neg bool) string {
	if neg {
		return "-"
	}
	return ""
}

func dot(prec int) string {
	if prec > 0 {
		return "."
	}
	return ""
}

func allZero(s string) bool {
	return strings.Trim(s, "0") == ""
}
