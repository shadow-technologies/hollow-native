// SPDX-License-Identifier: Apache-2.0

package parity

import (
	"bufio"
	"errors"
	"fmt"
	"os"
	"path"
	"strings"
)

// Gap is one acknowledged parity gap: a known difference from the reference
// that has not been fixed yet.
type Gap struct {
	// Pattern is a shell glob over "<scenario>/<check>", e.g.
	// "*/consume/refresh" or "sharded-*/produce/*".
	Pattern string
	Reason  string
	Line    int
	// MustPass marks a "!pattern" line: an exception carved out of a later,
	// broader entry. Checks it matches are not acknowledged gaps.
	MustPass bool

	matched, failed int
}

// Gaps is the list of acknowledged gaps for one implementation. It works as a
// ratchet: a failing check must be listed to be tolerated, and an entry whose
// checks all pass must be removed.
type Gaps struct {
	Path    string
	Entries []*Gap
}

// LoadGaps reads a known-gaps file. Each non-comment line is a pattern
// followed by the reason. A line of the form "!pattern" lists checks that
// must pass even though a later, broader entry would cover them. The first
// matching line wins. A missing file means no acknowledged gaps.
func LoadGaps(file string) (*Gaps, error) {
	g := &Gaps{Path: file}
	f, err := os.Open(file)
	if errors.Is(err, os.ErrNotExist) {
		return g, nil
	}
	if err != nil {
		return nil, err
	}
	defer f.Close()
	sc := bufio.NewScanner(f)
	for line := 1; sc.Scan(); line++ {
		text := strings.TrimSpace(sc.Text())
		if text == "" || strings.HasPrefix(text, "#") {
			continue
		}
		pattern, reason, _ := strings.Cut(text, " ")
		reason = strings.TrimSpace(reason)
		pattern, mustPass := strings.CutPrefix(pattern, "!")
		if _, err := path.Match(pattern, "x/y/z"); err != nil {
			return nil, fmt.Errorf("%s:%d: bad pattern %q: %w", file, line, pattern, err)
		}
		if reason == "" && !mustPass {
			return nil, fmt.Errorf("%s:%d: gap %q needs a reason", file, line, pattern)
		}
		g.Entries = append(g.Entries, &Gap{Pattern: pattern, Reason: reason, Line: line, MustPass: mustPass})
	}
	return g, sc.Err()
}

// Match records the outcome of a check against the gap list and returns the
// entry that acknowledges it, if any. The first matching entry wins.
func (g *Gaps) Match(scenario, check string, failed bool) *Gap {
	name := scenario + "/" + check
	for _, entry := range g.Entries {
		if ok, _ := path.Match(entry.Pattern, name); ok {
			if entry.MustPass {
				return nil
			}
			entry.matched++
			if failed {
				entry.failed++
			}
			return entry
		}
	}
	return nil
}

// Stale returns the entries that matched checks in this run but none of them
// failed: the gap has been closed and the entry must be deleted.
func (g *Gaps) Stale() []*Gap {
	var out []*Gap
	for _, entry := range g.Entries {
		if entry.matched > 0 && entry.failed == 0 {
			out = append(out, entry)
		}
	}
	return out
}
