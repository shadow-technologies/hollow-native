// SPDX-License-Identifier: Apache-2.0

package parity

import (
	"fmt"
	"os"
	"sort"
	"strings"
)

// Store describes the blobs published into a blob store directory, using
// Hollow's standard filesystem layout: snapshot-<v>, delta-<from>-<to>,
// reversedelta-<from>-<to>.
type Store struct {
	Dir       string
	Snapshots []int64
	// Deltas maps a version to the version its forward delta leads to;
	// Reverse maps a version to the version its reverse delta leads to.
	Deltas  map[int64]int64
	Reverse map[int64]int64
	// Sizes maps a blob file name to its size in bytes.
	Sizes map[string]int64
}

// ListStore reads the blob inventory of dir.
func ListStore(dir string) (*Store, error) {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return nil, err
	}
	s := &Store{Dir: dir, Deltas: map[int64]int64{}, Reverse: map[int64]int64{}, Sizes: map[string]int64{}}
	for _, e := range entries {
		name := e.Name()
		var a, b int64
		switch {
		case strings.HasPrefix(name, "snapshot-"):
			if _, err := fmt.Sscanf(name, "snapshot-%d", &a); err != nil || name != fmt.Sprintf("snapshot-%d", a) {
				continue
			}
			s.Snapshots = append(s.Snapshots, a)
		case strings.HasPrefix(name, "delta-"):
			if _, err := fmt.Sscanf(name, "delta-%d-%d", &a, &b); err != nil || name != fmt.Sprintf("delta-%d-%d", a, b) {
				continue
			}
			s.Deltas[a] = b
		case strings.HasPrefix(name, "reversedelta-"):
			if _, err := fmt.Sscanf(name, "reversedelta-%d-%d", &a, &b); err != nil || name != fmt.Sprintf("reversedelta-%d-%d", a, b) {
				continue
			}
			s.Reverse[a] = b
		default:
			continue
		}
		if info, err := e.Info(); err == nil {
			s.Sizes[name] = info.Size()
		}
	}
	sort.Slice(s.Snapshots, func(i, j int) bool { return s.Snapshots[i] < s.Snapshots[j] })
	return s, nil
}

// Inventory is a canonical one-line-per-blob listing, for comparing which
// blobs two producers published.
func (s *Store) Inventory() string {
	var lines []string
	for _, v := range s.Snapshots {
		lines = append(lines, fmt.Sprintf("snapshot-%d", v))
	}
	for from, to := range s.Deltas {
		lines = append(lines, fmt.Sprintf("delta-%d-%d", from, to))
	}
	for from, to := range s.Reverse {
		lines = append(lines, fmt.Sprintf("reversedelta-%d-%d", from, to))
	}
	sort.Strings(lines)
	return strings.Join(lines, "\n")
}

// Chain returns the versions reachable from the first snapshot by following
// forward deltas, starting with that snapshot's version.
func (s *Store) Chain() []int64 {
	if len(s.Snapshots) == 0 {
		return nil
	}
	chain := []int64{s.Snapshots[0]}
	for {
		next, ok := s.Deltas[chain[len(chain)-1]]
		if !ok || len(chain) > len(s.Deltas) {
			return chain
		}
		chain = append(chain, next)
	}
}

// ForwardSteps returns the dump steps that load the first snapshot and then
// apply every forward delta of the chain.
func (s *Store) ForwardSteps() []string {
	chain := s.Chain()
	if len(chain) == 0 {
		return nil
	}
	steps := []string{fmt.Sprintf("snapshot:%d", chain[0])}
	for i := 1; i < len(chain); i++ {
		steps = append(steps, fmt.Sprintf("delta:%d-%d", chain[i-1], chain[i]))
	}
	return steps
}

// ReverseSteps returns the dump steps that load the last snapshot of the
// chain and then apply every reverse delta back to the first version.
func (s *Store) ReverseSteps() []string {
	chain := s.Chain()
	if len(chain) == 0 {
		return nil
	}
	steps := []string{fmt.Sprintf("snapshot:%d", chain[len(chain)-1])}
	for i := len(chain) - 1; i > 0; i-- {
		steps = append(steps, fmt.Sprintf("reversedelta:%d-%d", chain[i], chain[i-1]))
	}
	return steps
}

// SnapshotSteps returns one snapshot-load step per snapshot version.
func (s *Store) SnapshotSteps() []string {
	steps := make([]string, len(s.Snapshots))
	for i, v := range s.Snapshots {
		steps[i] = fmt.Sprintf("snapshot:%d", v)
	}
	return steps
}
