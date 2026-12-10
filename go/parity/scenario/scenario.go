// SPDX-License-Identifier: Apache-2.0

// Package scenario defines the shared inputs of the cross-language parity
// suite: data models, seeded dataset generation, and the scenario file format
// (parity/README.md).
package scenario

import (
	"bufio"
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
)

// Scenario is a data model plus the complete top-level dataset for each
// producer cycle. It is the shared input every driver produces from; the
// on-disk format is specified in parity/README.md.
type Scenario struct {
	Name string `json:"name"`
	// Schema is the data model in Hollow's schema DSL.
	Schema string `json:"schema"`
	// NumShards pins the shard count of individual types (a power of two).
	NumShards map[string]int `json:"numShards,omitempty"`
	// TargetMaxTypeShardSize asks the producer to pick shard counts itself
	// so that no shard exceeds this many bytes.
	TargetMaxTypeShardSize int64 `json:"targetMaxTypeShardSize,omitempty"`
	// TypeResharding lets the producer change a type's shard count from one
	// cycle to the next as the type grows or shrinks (Hollow's
	// withTypeResharding); the delta then carries the new shard count.
	TypeResharding bool    `json:"typeResharding,omitempty"`
	Cycles         []Cycle `json:"cycles"`
}

// Cycle is one producer cycle: every top-level record that exists in that
// state. Records live inline or, for large datasets, in a JSON-lines file
// next to the scenario file.
type Cycle struct {
	Version int64 `json:"version"`
	// Schema, when set, is the data model in effect from this cycle on: the
	// producer was redeployed with a changed model. A producer has one data
	// model, so cycles on either side of a change are produced by separate
	// produce invocations, the later one restoring the state the earlier
	// one published.
	Schema      string   `json:"schema,omitempty"`
	Records     []Record `json:"records,omitempty"`
	RecordsFile string   `json:"recordsFile,omitempty"`
}

// Record is one top-level record. Data is a schema-typed JSON value: an
// object for object types (references nest the referenced record), an array
// for lists and sets, and an array of [key, value] pairs for maps.
type Record struct {
	Type string `json:"type"`
	Data any    `json:"data"`
}

// LoadScenario reads a scenario file. Numbers are kept as json.Number so that
// 64-bit integers and floats survive exactly.
func LoadScenario(path string) (*Scenario, error) {
	return LoadScenarioCycles(path, -1)
}

// LoadScenarioCycles is LoadScenario limited to the records of the first
// maxCycles cycles (all when negative); later cycles keep only their version.
// A large dataset costs memory per loaded cycle.
func LoadScenarioCycles(path string, maxCycles int) (*Scenario, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var s Scenario
	dec := json.NewDecoder(bytes.NewReader(data))
	dec.UseNumber()
	if err := dec.Decode(&s); err != nil {
		return nil, fmt.Errorf("scenario %s: %w", path, err)
	}
	for i := range s.Cycles {
		if maxCycles >= 0 && i >= maxCycles {
			s.Cycles[i].Records = nil
			continue
		}
		if s.Cycles[i].RecordsFile == "" {
			continue
		}
		records, err := loadRecords(filepath.Join(filepath.Dir(path), s.Cycles[i].RecordsFile))
		if err != nil {
			return nil, err
		}
		s.Cycles[i].Records = records
	}
	return &s, nil
}

func loadRecords(path string) ([]Record, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	var out []Record
	sc := bufio.NewScanner(f)
	sc.Buffer(make([]byte, 1<<20), 1<<28)
	for sc.Scan() {
		if len(bytes.TrimSpace(sc.Bytes())) == 0 {
			continue
		}
		var rec Record
		dec := json.NewDecoder(bytes.NewReader(sc.Bytes()))
		dec.UseNumber()
		if err := dec.Decode(&rec); err != nil {
			return nil, fmt.Errorf("%s: %w", path, err)
		}
		out = append(out, rec)
	}
	return out, sc.Err()
}

// Save writes the scenario into dir as scenario.json, with each cycle's
// records in a separate JSON-lines file, and returns the scenario path.
func (s *Scenario) Save(dir string) (string, error) {
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return "", err
	}
	out := *s
	out.Cycles = make([]Cycle, len(s.Cycles))
	for i, cycle := range s.Cycles {
		name := fmt.Sprintf("cycle-%d.jsonl", cycle.Version)
		if err := saveRecords(filepath.Join(dir, name), cycle.Records); err != nil {
			return "", err
		}
		out.Cycles[i] = Cycle{Version: cycle.Version, Schema: cycle.Schema, RecordsFile: name}
	}
	data, err := json.MarshalIndent(out, "", "  ")
	if err != nil {
		return "", err
	}
	path := filepath.Join(dir, "scenario.json")
	return path, os.WriteFile(path, data, 0o644)
}

// saveRecords streams records to a JSON-lines file, so that a large cycle is
// never held in memory a second time as text.
func saveRecords(path string, records []Record) error {
	f, err := os.Create(path)
	if err != nil {
		return err
	}
	w := bufio.NewWriterSize(f, 1<<16)
	enc := json.NewEncoder(w)
	enc.SetEscapeHTML(false)
	for _, rec := range records {
		if err := enc.Encode(rec); err != nil {
			f.Close()
			return err
		}
	}
	if err := w.Flush(); err != nil {
		f.Close()
		return err
	}
	return f.Close()
}

// SchemaAt returns the data model in effect at the given cycle index.
func (s *Scenario) SchemaAt(cycle int) string {
	schema := s.Schema
	for i := 0; i <= cycle && i < len(s.Cycles); i++ {
		if s.Cycles[i].Schema != "" {
			schema = s.Cycles[i].Schema
		}
	}
	return schema
}

// Segments splits the cycle indexes into the half-open ranges that share
// one data model.
func (s *Scenario) Segments() [][2]int {
	var out [][2]int
	start := 0
	for i := 1; i < len(s.Cycles); i++ {
		if s.Cycles[i].Schema != "" {
			out = append(out, [2]int{start, i})
			start = i
		}
	}
	return append(out, [2]int{start, len(s.Cycles)})
}
