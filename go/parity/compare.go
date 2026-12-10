// SPDX-License-Identifier: Apache-2.0

package parity

import (
	"bytes"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
)

// stepOutput is what a driver's dump command left behind for one step.
type stepOutput struct {
	label string // who produced it, for messages
	dump  []byte // nil when the step did not complete
	err   string // set when the step itself failed
	ended bool   // true when an earlier step failed, so this one never ran
}

func readStep(dir string, step int, kind, label string) (stepOutput, error) {
	out := stepOutput{label: label}
	data, err := os.ReadFile(filepath.Join(dir, fmt.Sprintf("step-%d.%s.dump", step, kind)))
	if err == nil {
		out.dump = data
		return out, nil
	}
	if !errors.Is(err, os.ErrNotExist) {
		return out, err
	}
	msg, err := os.ReadFile(filepath.Join(dir, fmt.Sprintf("step-%d.error", step)))
	if err == nil {
		out.err = strings.TrimSpace(string(msg))
		if out.err == "" {
			out.err = "(no message)"
		}
		return out, nil
	}
	if !errors.Is(err, os.ErrNotExist) {
		return out, err
	}
	out.ended = true
	return out, nil
}

// compareStep checks that two step outputs agree: either identical dumps, or
// both sides refusing the step.
func compareStep(want, got stepOutput) error {
	switch {
	case want.dump != nil && got.dump != nil:
		if bytes.Equal(want.dump, got.dump) {
			return nil
		}
		return fmt.Errorf("%s and %s disagree:\n%s", want.label, got.label, diffSummary(want, got))
	case want.dump != nil && got.err != "":
		return fmt.Errorf("%s succeeded but %s failed: %s", want.label, got.label, head(got.err, 6))
	case want.dump != nil && got.ended:
		return fmt.Errorf("%s succeeded but %s never ran (an earlier step of its session failed)", want.label, got.label)
	case want.err != "" && got.dump != nil:
		return fmt.Errorf("%s rejected the step (%s) but %s accepted it", want.label, head(want.err, 3), got.label)
	case want.ended && got.dump != nil:
		return fmt.Errorf("%s never ran (an earlier step of its session failed) but %s produced a state", want.label, got.label)
	default:
		// Both refused the step, or both sessions had already ended.
		return nil
	}
}

// diffSummary describes the first difference between two dumps and how
// widespread the disagreement is.
func diffSummary(want, got stepOutput) string {
	a := strings.Split(strings.TrimRight(string(want.dump), "\n"), "\n")
	b := strings.Split(strings.TrimRight(string(got.dump), "\n"), "\n")
	first := -1
	differing := 0
	for i := 0; i < max(len(a), len(b)); i++ {
		if i >= len(a) || i >= len(b) || a[i] != b[i] {
			if first < 0 {
				first = i
			}
			differing++
		}
	}
	var sb strings.Builder
	fmt.Fprintf(&sb, "  %d of %d lines differ (%s has %d lines, %s has %d); first difference at line %d",
		differing, max(len(a), len(b)), want.label, len(a), got.label, len(b), first+1)
	for i := min(first, len(a)-1, len(b)-1); i >= 0; i-- {
		if strings.HasPrefix(a[i], "type ") {
			fmt.Fprintf(&sb, " (in %s)", clip(a[i], 80))
			break
		}
	}
	sb.WriteByte('\n')
	show := func(label string, lines []string) {
		for i := first; i < min(first+3, len(lines)); i++ {
			fmt.Fprintf(&sb, "  %-14s %s\n", label+":", clip(lines[i], 300))
		}
		if first >= len(lines) {
			fmt.Fprintf(&sb, "  %-14s (no more lines)\n", label+":")
		}
	}
	show(want.label, a)
	show(got.label, b)
	return strings.TrimRight(sb.String(), "\n")
}

func clip(s string, n int) string {
	if len(s) > n {
		return s[:n] + "..."
	}
	return s
}

// stripLines removes every line starting with one of the prefixes. It is used
// where two states are expected to hold identical records but legitimately
// carry different blob metadata.
func stripLines(dump []byte, prefixes ...string) []byte {
	if dump == nil {
		return nil
	}
	var out []byte
	for _, line := range bytes.SplitAfter(dump, []byte("\n")) {
		drop := false
		for _, p := range prefixes {
			if bytes.HasPrefix(line, []byte(p)) {
				drop = true
			}
		}
		if !drop {
			out = append(out, line...)
		}
	}
	return out
}
