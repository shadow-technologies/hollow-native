// SPDX-License-Identifier: Apache-2.0

package parity

import (
	"encoding/json"
	"fmt"
	"hash/fnv"
	"os"
	"path/filepath"
	"sort"

	"github.com/shadow-technologies/hollow-native/go/parity/scenario"
)

// DefaultCases returns the functional scenario set: every curated model, a
// set of lifecycle variants, randomCount randomly generated data models, and
// the hand-written edge scenarios under scenariosDir.
func DefaultCases(scenariosDir string, randomCount int, seed uint64) ([]Case, error) {
	models := scenario.Models()
	names := make([]string, 0, len(models))
	for name := range models {
		names = append(names, name)
	}
	sort.Strings(names)

	var cases []Case
	add := func(name, model string, tweak func(*scenario.GenOptions)) {
		opts := scenario.DefaultGenOptions(seed + nameSeed(name))
		if tweak != nil {
			tweak(&opts)
		}
		cases = append(cases, GeneratedCase(name, models[model], opts))
	}
	for _, name := range names {
		add(name, name, nil)
	}
	add("primitives-nan", "primitives", func(o *scenario.GenOptions) { o.NaN, o.EdgeRate = true, 0.3 })
	// The same shapes with boxed types that are not named after a DSL
	// keyword, so a schema-text problem with `String` cannot mask the rest.
	neutral := map[string]string{"String": "Text", "Integer": "Number"}
	for _, name := range []string{"references", "collections", "sharded-objects", "sharded-collections"} {
		opts := scenario.DefaultGenOptions(seed + nameSeed(name))
		cases = append(cases, GeneratedCase(name+"-neutral-names", models[name].Renamed(neutral), opts))
	}
	// Lifecycle variants: the shapes a delta chain takes in production.
	add("primitives-plain", "primitives", func(o *scenario.GenOptions) { o.NullRate, o.EdgeRate = 0, 0 })
	add("references-single-cycle", "references", func(o *scenario.GenOptions) { o.Cycles = 1 })
	add("references-append-only", "references", func(o *scenario.GenOptions) { o.ModifyRate, o.RemoveRate, o.AddRate = 0, 0, 0.3 })
	add("references-remove-only", "references", func(o *scenario.GenOptions) { o.ModifyRate, o.RemoveRate, o.AddRate = 0, 0.3, 0 })
	add("references-empty-cycle", "references", func(o *scenario.GenOptions) { o.Cycles, o.EmptyCycle = 5, 3 })
	add("references-unchanged-cycle", "references", func(o *scenario.GenOptions) { o.Cycles, o.RepeatCycle = 4, 3 })
	add("collections-heavy-churn", "collections", func(o *scenario.GenOptions) {
		o.Cycles, o.AddRate, o.ModifyRate, o.RemoveRate = 7, 0.5, 0.5, 0.4
	})
	add("kitchen-sink-large", "kitchen-sink", func(o *scenario.GenOptions) { o.Records, o.Cycles = 2500, 3 })
	// The producer picks shard counts itself to keep shards under a size.
	for _, name := range []string{"references", "collections"} {
		add(name+"-auto-shards", name, func(o *scenario.GenOptions) { o.Records = 600 })
		cases[len(cases)-1].Scenario.TargetMaxTypeShardSize = 1024
	}

	// Types that grow and shrink enough for the producer to reshard them
	// mid-chain, which a consumer must follow through the deltas.
	for _, name := range []string{"references", "collections"} {
		add(name+"-resharding", name, func(o *scenario.GenOptions) {
			o.Records, o.Cycles, o.AddRate, o.RemoveRate, o.ShrinkFromCycle = 150, 7, 1.2, 0.05, 5
		})
		s := cases[len(cases)-1].Scenario
		s.TargetMaxTypeShardSize, s.TypeResharding = 1024, true
	}

	// The data model changes half way through the chain (a redeployed
	// producer restores and continues): fields and types appear, or go away.
	for _, name := range []string{"references", "collections", "kitchen-sink"} {
		for _, grow := range []bool{true, false} {
			suffix := "-model-shrinks"
			if grow {
				suffix = "-model-grows"
			}
			opts := scenario.DefaultGenOptions(seed + nameSeed(name+suffix))
			opts.Cycles = 6
			s, final := scenario.GenerateEvolving(name+suffix, models[name], opts, grow)
			cases = append(cases, Case{Scenario: s, Filters: deriveFilters(final),
				Queries: deriveQueries(final, s), HashKeyLookups: deriveHashKeyQueries(final, s), ModelShrinks: !grow})
		}
	}

	for i := 0; i < randomCount; i++ {
		modelSeed := seed + uint64(i) + 1
		name := fmt.Sprintf("random-%d", modelSeed)
		opts := scenario.DefaultGenOptions(modelSeed)
		opts.NaN = i%4 == 3
		cases = append(cases, GeneratedCase(name, scenario.RandomModel(modelSeed), opts))
	}

	files, err := filepath.Glob(filepath.Join(scenariosDir, "*.json"))
	if err != nil {
		return nil, err
	}
	sort.Strings(files)
	for _, file := range files {
		s, err := scenario.LoadScenario(file)
		if err != nil {
			return nil, err
		}
		c := Case{Scenario: s}
		// Optional sidecar with filter and query probes for the scenario.
		if data, err := os.ReadFile(file[:len(file)-len(".json")] + ".probes"); err == nil {
			var probes struct {
				Filters map[string][]FilterRule `json:"filters"`
				Queries []Query                 `json:"queries"`
			}
			if err := json.Unmarshal(data, &probes); err != nil {
				return nil, fmt.Errorf("%s probes: %w", file, err)
			}
			c.Filters, c.Queries = probes.Filters, probes.Queries
		}
		cases = append(cases, c)
	}
	return cases, nil
}

func nameSeed(name string) uint64 {
	h := fnv.New64a()
	h.Write([]byte(name))
	return h.Sum64()
}

// GeneratedCase generates a scenario for the model and derives filter and
// index-query probes from the model and the generated data.
func GeneratedCase(name string, m scenario.Model, o scenario.GenOptions) Case {
	s := scenario.Generate(name, m, o)
	return Case{Scenario: s, Filters: deriveFilters(m), Queries: deriveQueries(m, s), HashKeyLookups: deriveHashKeyQueries(m, s)}
}

func deriveFilters(m scenario.Model) map[string][]FilterRule {
	top := m.TopLevel[0]
	def, _ := m.Type(top)
	filters := map[string][]FilterRule{
		"top-level-only": {{Op: "excludeAll"}, {Op: "include", Type: top}},
		"recursive":      {{Op: "excludeAll"}, {Op: "includeRecursive", Type: top}},
		// Hollow's exclude(type, field) does not drop a field of an included
		// type (only field-level includes narrow a type), which this pins.
		"drop-field": {{Op: "includeAll"}, {Op: "exclude", Type: top, Field: def.Fields[len(def.Fields)-1].Name}},
		// Field-level includes are what actually filter fields.
		"only-fields": {{Op: "excludeAll"}, {Op: "include", Type: top, Field: def.Fields[0].Name},
			{Op: "include", Type: top, Field: def.Fields[len(def.Fields)-1].Name}},
	}
	for _, f := range def.Fields {
		if !f.IsScalar() {
			filters["drop-type"] = []FilterRule{{Op: "includeAll"}, {Op: "exclude", Type: f.Type}}
			filters["field-recursive"] = []FilterRule{{Op: "excludeAll"}, {Op: "includeRecursive", Type: top, Field: f.Name}}
			break
		}
	}
	return filters
}

// deriveQueries builds index probes from the last cycle's data: keys that
// exist, keys that were removed in earlier cycles, and keys that never did.
func deriveQueries(m scenario.Model, s *scenario.Scenario) []Query {
	if len(s.Cycles) == 0 {
		return nil
	}
	var queries []Query
	last := s.Cycles[len(s.Cycles)-1]
	for _, top := range m.TopLevel {
		def, _ := m.Type(top)
		var records []map[string]any
		for _, rec := range last.Records {
			if rec.Type == top {
				records = append(records, rec.Data.(map[string]any))
			}
		}
		// Primary key: live ids, ids from the first cycle (some removed
		// since), and one that never existed.
		pk := Query{Kind: "primaryKey", Type: top, Fields: []string{"id"}}
		for i, rec := range records {
			if i < 10 {
				pk.Keys = append(pk.Keys, []any{rec["id"]})
			}
		}
		n := 0
		for _, rec := range s.Cycles[0].Records {
			if rec.Type == top && n < 10 {
				pk.Keys = append(pk.Keys, []any{rec.Data.(map[string]any)["id"]})
				n++
			}
		}
		pk.Keys = append(pk.Keys, []any{json.Number("987654321987")})
		queries = append(queries, pk)

		// Hash indexes over the first few indexable scalar fields.
		var indexed []string
		for _, f := range def.Fields {
			path, absent := "", any(nil)
			switch {
			case f.Name == "id":
				continue
			case f.Type == scenario.Int || f.Type == scenario.Long:
				path, absent = f.Name, json.Number("1073754169")
			case f.Type == scenario.String:
				path, absent = f.Name, "no-such-value"
			case f.Type == scenario.Boolean:
				path = f.Name
			default:
				// A reference to a boxed scalar is indexable through it.
				if target, ok := m.Type(f.Type); ok && target.Kind == scenario.Object && len(target.Fields) == 1 && target.Fields[0].Type == scenario.String {
					path, absent = f.Name+"."+target.Fields[0].Name, "no-such-value"
				}
			}
			if path == "" || len(indexed) >= 4 {
				continue
			}
			q := Query{Kind: "hash", Type: top, Select: "", Match: []string{path}}
			seen := map[string]bool{}
			for _, rec := range records {
				v := lookup(rec, path)
				if v == nil || len(q.Keys) >= 6 {
					continue
				}
				if key := fmt.Sprint(v); !seen[key] {
					seen[key] = true
					q.Keys = append(q.Keys, []any{v})
				}
			}
			if absent != nil {
				q.Keys = append(q.Keys, []any{absent})
			}
			if len(q.Keys) > 0 {
				queries = append(queries, q)
				indexed = append(indexed, path)
			}
		}
		// A composite hash index over id and the first indexed field.
		if len(indexed) > 0 {
			q := Query{Kind: "hash", Type: top, Select: "", Match: []string{"id", indexed[0]}}
			for _, rec := range records {
				if v := lookup(rec, indexed[0]); v != nil && len(q.Keys) < 5 {
					q.Keys = append(q.Keys, []any{rec["id"], v})
				}
			}
			if len(q.Keys) > 0 {
				queries = append(queries, q)
			}
		}
	}
	return queries
}

// deriveHashKeyQueries builds probes for hash-key lookups inside sets and
// maps (findElement / findEntry): for each such type whose hash key is made
// of scalar fields of its element (key) type, key tuples that occur in the
// last cycle's data plus one that does not.
func deriveHashKeyQueries(m scenario.Model, s *scenario.Scenario) []Query {
	if len(s.Cycles) == 0 {
		return nil
	}
	types := map[string]scenario.TypeDef{}
	for _, t := range m.Types {
		types[t.Name] = t
	}
	// seen[type] collects the distinct hash-key tuples found in the data.
	seen := map[string]map[string][]any{}
	var order = map[string][]string{}
	keyOf := func(t scenario.TypeDef, element any) ([]any, bool) {
		keyed := types[t.Element]
		if t.Kind == scenario.Map {
			keyed = types[t.Key]
		}
		rec, ok := element.(map[string]any)
		if !ok || keyed.Kind != scenario.Object {
			return nil, false
		}
		var key []any
		for _, path := range t.HashKey {
			var field *scenario.FieldDef
			for i := range keyed.Fields {
				if keyed.Fields[i].Name == path {
					field = &keyed.Fields[i]
				}
			}
			// Only integral and string keys: they have one JSON spelling.
			if field == nil || (field.Type != scenario.Int && field.Type != scenario.Long && field.Type != scenario.String) || rec[path] == nil {
				return nil, false
			}
			key = append(key, rec[path])
		}
		return key, true
	}
	var walk func(typeName string, value any)
	walk = func(typeName string, value any) {
		t, ok := types[typeName]
		if !ok || value == nil {
			return
		}
		switch t.Kind {
		case scenario.Object:
			rec, _ := value.(map[string]any)
			for _, f := range t.Fields {
				if !f.IsScalar() {
					walk(f.Type, rec[f.Name])
				}
			}
		case scenario.List, scenario.Set:
			for _, element := range value.([]any) {
				walk(t.Element, element)
				if t.Kind == scenario.Set && len(t.HashKey) > 0 {
					if key, ok := keyOf(t, element); ok {
						text := fmt.Sprint(key...)
						if seen[t.Name] == nil {
							seen[t.Name] = map[string][]any{}
						}
						if _, dup := seen[t.Name][text]; !dup {
							seen[t.Name][text] = key
							order[t.Name] = append(order[t.Name], text)
						}
					}
				}
			}
		case scenario.Map:
			for _, entry := range value.([]any) {
				pair := entry.([]any)
				walk(t.Key, pair[0])
				walk(t.Value, pair[1])
				if len(t.HashKey) > 0 {
					if key, ok := keyOf(t, pair[0]); ok {
						text := fmt.Sprint(key...)
						if seen[t.Name] == nil {
							seen[t.Name] = map[string][]any{}
						}
						if _, dup := seen[t.Name][text]; !dup {
							seen[t.Name][text] = key
							order[t.Name] = append(order[t.Name], text)
						}
					}
				}
			}
		}
	}
	for _, rec := range s.Cycles[len(s.Cycles)-1].Records {
		walk(rec.Type, rec.Data)
	}
	var queries []Query
	for _, t := range m.Types {
		found := order[t.Name]
		if len(found) == 0 {
			continue
		}
		kind := "setFind"
		if t.Kind == scenario.Map {
			kind = "mapFind"
		}
		q := Query{Kind: kind, Type: t.Name}
		for i, text := range found {
			if i < 8 {
				q.Keys = append(q.Keys, seen[t.Name][text])
			}
		}
		// One key that occurs nowhere, shaped like the first real one.
		absent := make([]any, len(q.Keys[0]))
		for i, v := range q.Keys[0] {
			if _, isString := v.(string); isString {
				absent[i] = "no-such-key"
			} else {
				absent[i] = json.Number("1073754169")
			}
		}
		q.Keys = append(q.Keys, absent)
		queries = append(queries, q)
	}
	return queries
}

// lookup follows a dotted field path through a nested record.
func lookup(rec map[string]any, path string) any {
	var cur any = rec
	start := 0
	for i := 0; i <= len(path); i++ {
		if i == len(path) || path[i] == '.' {
			m, ok := cur.(map[string]any)
			if !ok {
				return nil
			}
			cur = m[path[start:i]]
			start = i + 1
		}
	}
	return cur
}
