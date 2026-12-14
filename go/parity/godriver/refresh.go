// SPDX-License-Identifier: Apache-2.0

package godriver

import (
	"encoding/json"
	"fmt"
	"os"
	"runtime"
	"strconv"
	"strings"
	"time"
)

// refresh measures the consumer API including planning, opening blobs and
// observing transitions. All steps use the same session and consumer.
func refresh(a arguments) error {
	blobs, err := a.require("blobs")
	if err != nil {
		return err
	}
	out, err := a.require("out")
	if err != nil {
		return err
	}
	path, err := a.require("versions")
	if err != nil {
		return err
	}
	data, err := os.ReadFile(path)
	if err != nil {
		return err
	}
	lines := strings.Split(strings.TrimSpace(string(data)), "\n")
	warmup, err := a.int("warmup", 0)
	if err != nil || warmup < 0 || warmup >= int64(len(lines)-1) {
		return fmt.Errorf("need a snapshot and at least one measured delta after warm-up")
	}
	first := int(warmup) + 1
	versions := make([]int64, len(lines))
	steps := make([]string, len(lines))
	expected := make([]string, len(lines))
	for i, line := range lines {
		versions[i], err = strconv.ParseInt(line, 10, 64)
		if err != nil {
			return err
		}
		steps[i] = "refresh:" + line
		expected[i] = "delta:" + line
	}
	expected[0] = "snapshot:" + lines[0]
	s, err := newSession(blobs, "")
	if err != nil {
		return err
	}
	ns := make([]int64, len(steps)-first)
	var before, after runtime.MemStats
	for i, step := range steps {
		if i == first {
			runtime.ReadMemStats(&before)
		}
		start := time.Now()
		if err := s.apply(step); err != nil {
			return fmt.Errorf("%s: %w", step, err)
		}
		if i >= first {
			ns[i-first] = time.Since(start).Nanoseconds()
		}
		if s.consumerV != versions[i] || len(s.transitions) != 1 || s.transitions[0] != expected[i] {
			return fmt.Errorf("expected a single %s, got %v at version %d", expected[i], s.transitions, s.consumerV)
		}
	}
	runtime.ReadMemStats(&after)
	digest, _ := scan(s.engine)
	result, err := json.Marshal(map[string]any{
		"ns":                    ns,
		"digest":                strconv.FormatUint(digest, 10),
		"version":               s.consumerV,
		"processAllocatedBytes": after.TotalAlloc - before.TotalAlloc,
		"processAllocations":    after.Mallocs - before.Mallocs,
	})
	if err != nil {
		return err
	}
	return os.WriteFile(out, result, 0o644)
}
