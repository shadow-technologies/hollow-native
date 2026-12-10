// SPDX-License-Identifier: Apache-2.0

package parity

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"sync"
)

// Status is the outcome of one check on one scenario.
type Status string

const (
	Pass Status = "pass"
	// Fail is a difference from the reference that is not acknowledged.
	Fail Status = "fail"
	// KnownGap is a difference acknowledged in the known-gaps file.
	KnownGap Status = "gap"
	// NotApplicable means the scenario cannot exercise the check.
	NotApplicable Status = "n/a"
)

// Result is one cell of the parity matrix.
type Result struct {
	Scenario string `json:"scenario"`
	Check    string `json:"check"`
	Status   Status `json:"status"`
	Detail   string `json:"detail,omitempty"`
	Reason   string `json:"gapReason,omitempty"`
}

// Report accumulates the parity matrix of a run.
type Report struct {
	Impl string `json:"implementation"`

	mu      sync.Mutex
	Results []Result `json:"results"`
}

func (r *Report) Add(res Result) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.Results = append(r.Results, res)
}

// Write stores the report as <dir>/<impl>.json and <dir>/<impl>.md.
func (r *Report) Write(dir string, checks []Check) error {
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	data, err := json.MarshalIndent(r, "", "  ")
	if err != nil {
		return err
	}
	if err := os.WriteFile(filepath.Join(dir, r.Impl+".json"), data, 0o644); err != nil {
		return err
	}
	return os.WriteFile(filepath.Join(dir, r.Impl+".md"), []byte(r.Markdown(checks)), 0o644)
}

// Markdown renders the matrix: one row per check with pass counts, followed
// by one representative difference for every check that is not clean.
func (r *Report) Markdown(checks []Check) string {
	type tally struct {
		counts  map[Status]int
		failing []string
		sample  *Result
	}
	byCheck := map[string]*tally{}
	scenarios := map[string]bool{}
	for i := range r.Results {
		res := &r.Results[i]
		scenarios[res.Scenario] = true
		t := byCheck[res.Check]
		if t == nil {
			t = &tally{counts: map[Status]int{}}
			byCheck[res.Check] = t
		}
		t.counts[res.Status]++
		if res.Status == Fail || res.Status == KnownGap {
			t.failing = append(t.failing, res.Scenario)
			if t.sample == nil || len(res.Detail) < len(t.sample.Detail) {
				t.sample = res
			}
		}
	}
	var b strings.Builder
	fmt.Fprintf(&b, "# Hollow parity report: %s vs Java reference\n\n", r.Impl)
	fmt.Fprintf(&b, "%d scenarios, %d checks.\n\n", len(scenarios), len(r.Results))
	b.WriteString("| Check | Asserts | Pass | Known gap | Fail | n/a |\n|---|---|---:|---:|---:|---:|\n")
	for _, c := range checks {
		t := byCheck[c.Name]
		if t == nil {
			continue
		}
		fmt.Fprintf(&b, "| `%s` | %s | %d | %d | %d | %d |\n", c.Name, c.What, t.counts[Pass], t.counts[KnownGap], t.counts[Fail], t.counts[NotApplicable])
	}
	b.WriteString("\n## Differences\n")
	clean := true
	for _, c := range checks {
		t := byCheck[c.Name]
		if t == nil || t.sample == nil {
			continue
		}
		clean = false
		sort.Strings(t.failing)
		fmt.Fprintf(&b, "\n### `%s`\n\n%s.\n\n", c.Name, c.What)
		fmt.Fprintf(&b, "Differs in %d of %d scenarios: %s\n\n", len(t.failing), len(t.failing)+t.counts[Pass], strings.Join(t.failing, ", "))
		if t.sample.Reason != "" {
			fmt.Fprintf(&b, "Acknowledged gap: %s\n\n", t.sample.Reason)
		}
		fmt.Fprintf(&b, "Example (`%s`):\n\n```\n%s\n```\n", t.sample.Scenario, strings.TrimSpace(t.sample.Detail))
	}
	if clean {
		b.WriteString("\nNone.\n")
	}
	return b.String()
}
