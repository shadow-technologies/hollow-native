// SPDX-License-Identifier: Apache-2.0

package scenario

import (
	"encoding/hex"
	"encoding/json"
	"math"
	"math/rand/v2"
	"sort"
	"strconv"
	"strings"
)

// GenOptions controls dataset generation. The same options and seed always
// produce the same scenario.
type GenOptions struct {
	Seed uint64
	// Records is the number of records per top-level type in the first cycle.
	Records int
	// Cycles is the number of producer cycles (states) to generate.
	Cycles int
	// Per-cycle churn, as fractions of the live record count.
	AddRate, ModifyRate, RemoveRate float64
	// NullRate is the probability that a nullable field is null.
	NullRate float64
	// EdgeRate is the probability that a scalar takes a boundary value
	// (extremes, NaN, empty, non-BMP text, ...).
	EdgeRate float64
	// NaN allows NaN among the float/double boundary values. It is opt-in
	// because upstream Hollow cannot restore-and-continue a state holding
	// NaN (its producer integrity check fails), which makes the mixed-chain
	// checks inapplicable to such scenarios.
	NaN bool
	// ShrinkFromCycle, when > 0, swaps AddRate and RemoveRate from that
	// cycle (1-based) on, so a dataset that grew starts shrinking.
	ShrinkFromCycle int
	// EmptyCycle, when > 0, makes that cycle (1-based) contain no records.
	EmptyCycle int
	// RepeatCycle, when > 0, makes that cycle (1-based) identical to the one
	// before it, i.e. a producer cycle with no changes.
	RepeatCycle int
}

// DefaultGenOptions is a small, churny dataset suited to functional checks.
func DefaultGenOptions(seed uint64) GenOptions {
	return GenOptions{Seed: seed, Records: 120, Cycles: 4, AddRate: 0.15, ModifyRate: 0.2, RemoveRate: 0.15, NullRate: 0.1, EdgeRate: 0.1}
}

// Generate builds a scenario for the model.
func Generate(name string, m Model, o GenOptions) *Scenario {
	g := &generator{model: m, opts: o, r: rand.New(rand.NewPCG(o.Seed, 0xda942042e4dd58b5)), types: map[string]TypeDef{}}
	for _, t := range m.Types {
		g.types[t.Name] = t
	}
	g.markKeyFields()
	for i := range g.vocab {
		g.vocab[i] = g.word()
	}

	s := &Scenario{Name: name, Schema: m.DSL(), NumShards: m.NumShards}
	// live[type] maps id -> record data.
	live := map[string]map[int64]any{}
	nextID := map[string]int64{}
	for _, top := range m.TopLevel {
		live[top] = map[int64]any{}
		for i := 0; i < o.Records; i++ {
			nextID[top]++
			live[top][nextID[top]] = g.topLevel(top, nextID[top])
		}
	}
	for c := 1; c <= o.Cycles; c++ {
		switch {
		case c == 1 || c == o.RepeatCycle:
			// first state, or deliberately unchanged
		case c == o.EmptyCycle:
			for _, top := range m.TopLevel {
				live[top] = map[int64]any{}
			}
		default:
			for _, top := range m.TopLevel {
				ids := sortedIDs(live[top])
				n := float64(len(ids))
				g.r.Shuffle(len(ids), func(i, j int) { ids[i], ids[j] = ids[j], ids[i] })
				addRate, removeRate := o.AddRate, o.RemoveRate
				if o.ShrinkFromCycle > 0 && c >= o.ShrinkFromCycle {
					addRate, removeRate = min(removeRate, 0.9), min(addRate, 0.9)
				}
				removes := int(n * removeRate)
				modifies := int(n * o.ModifyRate)
				for _, id := range ids[:removes] {
					delete(live[top], id)
				}
				for _, id := range ids[removes:min(len(ids), removes+modifies)] {
					live[top][id] = g.topLevel(top, id)
				}
				adds := int(math.Ceil(max(n, float64(o.Records)/4) * addRate))
				for i := 0; i < adds; i++ {
					nextID[top]++
					live[top][nextID[top]] = g.topLevel(top, nextID[top])
				}
			}
		}
		cycle := Cycle{Version: int64(c)}
		for _, top := range m.TopLevel {
			for _, id := range sortedIDs(live[top]) {
				cycle.Records = append(cycle.Records, Record{Type: top, Data: live[top][id]})
			}
		}
		// Producers must not depend on insertion order, so vary it.
		g.r.Shuffle(len(cycle.Records), func(i, j int) {
			cycle.Records[i], cycle.Records[j] = cycle.Records[j], cycle.Records[i]
		})
		s.Cycles = append(s.Cycles, cycle)
	}
	return s
}

func sortedIDs(m map[int64]any) []int64 {
	ids := make([]int64, 0, len(m))
	for id := range m {
		ids = append(ids, id)
	}
	sort.Slice(ids, func(i, j int) bool { return ids[i] < ids[j] })
	return ids
}

type generator struct {
	model Model
	opts  GenOptions
	r     *rand.Rand
	types map[string]TypeDef
	// nonNull[type][field] marks fields on a primary-key or hash-key path.
	nonNull map[string]map[string]bool
	vocab   [48]string
}

// markKeyFields records every field that a primary key or hash key reads, so
// that the generator keeps keys well defined (non-null, unique per container).
func (g *generator) markKeyFields() {
	g.nonNull = map[string]map[string]bool{}
	mark := func(start string, path string, hashKey bool) {
		typ := start
		for _, part := range strings.Split(path, ".") {
			t, ok := g.types[typ]
			if !ok || t.Kind != Object {
				return
			}
			if g.nonNull[typ] == nil {
				g.nonNull[typ] = map[string]bool{}
			}
			g.nonNull[typ][part] = true
			next := ""
			for _, fd := range t.Fields {
				if fd.Name == part {
					next = fd.Type
					break
				}
				// Upstream Hollow's write-side hash-key hasher cannot skip
				// a null string/bytes field that precedes the key field
				// (HollowWriteStateEnginePrimaryKeyHasher), so the reference
				// itself fails to produce such data. Keep those non-null.
				if hashKey && (fd.Type == String || fd.Type == Bytes) {
					g.nonNull[typ][fd.Name] = true
				}
			}
			typ = next
		}
	}
	for _, t := range g.model.Types {
		for _, p := range t.PrimaryKey {
			mark(t.Name, p, false)
		}
		for _, p := range t.HashKey {
			if t.Kind == Set {
				mark(t.Element, p, true)
			} else {
				mark(t.Key, p, true)
			}
		}
	}
}

func (g *generator) topLevel(typ string, id int64) any {
	rec := g.value(typ).(map[string]any)
	rec["id"] = json.Number(strconv.FormatInt(id, 10))
	return rec
}

func (g *generator) chance(p float64) bool { return g.r.Float64() < p }

// value generates a record of the given type with nested records inlined.
func (g *generator) value(typ string) any {
	t := g.types[typ]
	switch t.Kind {
	case Object:
		out := map[string]any{}
		for _, fd := range t.Fields {
			if !fd.Required && !g.nonNull[typ][fd.Name] && g.chance(g.opts.NullRate) {
				continue
			}
			if fd.Cardinality > 0 {
				out[fd.Name] = num(int64(g.r.IntN(fd.Cardinality)))
			} else if fd.IsScalar() {
				out[fd.Name] = g.scalar(fd.Type, g.nonNull[typ][fd.Name])
			} else {
				out[fd.Name] = g.value(fd.Type)
			}
		}
		return out
	case List:
		out := make([]any, g.size())
		for i := range out {
			out[i] = g.value(t.Element)
		}
		return out
	case Set:
		out := []any{}
		seen := map[string]bool{}
		for i, n := 0, g.size(); i < n; i++ {
			v := g.value(t.Element)
			if key := g.identity(v, t.HashKey); !seen[key] {
				seen[key] = true
				out = append(out, v)
			}
		}
		return out
	default:
		out := []any{}
		seen := map[string]bool{}
		for i, n := 0, g.size(); i < n; i++ {
			k := g.value(t.Key)
			if key := g.identity(k, t.HashKey); !seen[key] {
				seen[key] = true
				out = append(out, []any{k, g.value(t.Value)})
			}
		}
		return out
	}
}

// identity is the text that decides whether two set elements / map keys
// collide: the hash key fields when declared, else the whole value.
func (g *generator) identity(v any, hashKey []string) string {
	if len(hashKey) == 0 {
		data, _ := json.Marshal(v)
		return string(data)
	}
	var parts []string
	for _, path := range hashKey {
		cur := v
		for _, part := range strings.Split(path, ".") {
			if m, ok := cur.(map[string]any); ok {
				cur = m[part]
			}
		}
		data, _ := json.Marshal(cur)
		parts = append(parts, string(data))
	}
	return strings.Join(parts, "\x00")
}

func (g *generator) size() int {
	switch n := g.r.IntN(10); {
	case n < 2:
		return 0
	case n < 9:
		return 1 + g.r.IntN(4)
	default:
		return 5 + g.r.IntN(20)
	}
}

func (g *generator) scalar(typ string, key bool) any {
	edge := !key && g.chance(g.opts.EdgeRate)
	switch typ {
	case Int:
		if edge {
			// MinInt32 is deliberately absent: Hollow reserves it as the
			// null sentinel (covered by the hand-written edge scenarios).
			return num(int64(pick(g.r, []int32{0, 1, -1, math.MaxInt32, math.MinInt32 + 1})))
		}
		return num(int64(int32(g.magnitude())))
	case Long:
		if edge {
			return num(pick(g.r, []int64{0, 1, -1, math.MaxInt64, math.MinInt64 + 1, math.MaxInt32 + 1}))
		}
		return num(g.magnitude())
	case Float:
		if edge {
			v := pick(g.r, []float32{0, float32(math.Copysign(0, -1)), float32(math.NaN()), float32(math.Inf(1)), float32(math.Inf(-1)), math.MaxFloat32, math.SmallestNonzeroFloat32})
			if v != v && !g.opts.NaN {
				v = 1
			}
			return floatJSON(float64(v), 32)
		}
		return floatJSON(float64(float32(g.r.NormFloat64()*1000)), 32)
	case Double:
		if edge {
			v := pick(g.r, []float64{0, math.Copysign(0, -1), math.NaN(), math.Inf(1), math.Inf(-1), math.MaxFloat64, math.SmallestNonzeroFloat64})
			if v != v && !g.opts.NaN {
				v = 1
			}
			return floatJSON(v, 64)
		}
		return floatJSON(g.r.NormFloat64()*1e6, 64)
	case Boolean:
		return g.r.IntN(2) == 0
	case String:
		if edge {
			return pick(g.r, []string{"", " ", "\x00", "éèê", "中文", "\U0001F600\U0001F680", "a\tb\nc\"d\\e", strings.Repeat("long", 300)})
		}
		if g.r.IntN(4) == 0 {
			return g.word()
		}
		return g.vocab[g.r.IntN(len(g.vocab))]
	default: // Bytes
		if edge {
			return pick(g.r, []string{"", "00", "ff", strings.Repeat("ab", 400)})
		}
		buf := make([]byte, 1+g.r.IntN(12))
		for i := range buf {
			buf[i] = byte(g.r.IntN(256))
		}
		return hex.EncodeToString(buf)
	}
}

// magnitude returns integers spread across bit widths, so that fixed-width
// field packing is exercised at many sizes.
func (g *generator) magnitude() int64 {
	bits := 1 + g.r.IntN(31)
	v := g.r.Int64N(1 << bits)
	if g.r.IntN(4) == 0 {
		v = -v
	}
	return v
}

func (g *generator) word() string {
	const letters = "abcdefghijklmnopqrstuvwxyz"
	buf := make([]byte, 3+g.r.IntN(10))
	for i := range buf {
		buf[i] = letters[g.r.IntN(len(letters))]
	}
	return string(buf)
}

func pick[T any](r *rand.Rand, values []T) T { return values[r.IntN(len(values))] }

func num(v int64) json.Number { return json.Number(strconv.FormatInt(v, 10)) }

// floatJSON encodes a float so every driver parses back the exact same bits:
// the shortest round-tripping decimal, or a string for non-finite values.
func floatJSON(v float64, bits int) any {
	switch {
	case math.IsNaN(v):
		return "NaN"
	case math.IsInf(v, 1):
		return "Infinity"
	case math.IsInf(v, -1):
		return "-Infinity"
	}
	text := strconv.FormatFloat(v, 'g', -1, bits)
	if !strings.ContainsAny(text, ".e") {
		text += ".0"
	}
	return json.Number(text)
}

// GenerateEvolving builds a scenario whose data model changes half way, as
// when a producer is redeployed with a new model and restores the published
// state. With grow, the first half uses a reduced model (some fields, and
// the types only they reference, are missing) and the second half the full
// one; otherwise the model shrinks instead. It returns the scenario and the
// model in effect at the end.
func GenerateEvolving(name string, full Model, o GenOptions, grow bool) (*Scenario, Model) {
	s := Generate(name, full, o)
	reduced := reduceModel(full)
	change := len(s.Cycles) / 2
	project := func(cycles []Cycle) {
		for i := range cycles {
			for j := range cycles[i].Records {
				rec := &cycles[i].Records[j]
				rec.Data = projectValue(reduced, rec.Type, rec.Data)
			}
		}
	}
	if grow {
		project(s.Cycles[:change])
		s.Schema = reduced.DSL()
		s.Cycles[change].Schema = full.DSL()
		return s, full
	}
	project(s.Cycles[change:])
	s.Cycles[change].Schema = reduced.DSL()
	return s, reduced
}

// reduceModel removes the last non-key field of the top-level types and of
// one other object type, then every type nothing references any more.
func reduceModel(m Model) Model {
	key := map[string]bool{} // "type.field" on a primary-key or hash-key path
	types := map[string]TypeDef{}
	for _, t := range m.Types {
		types[t.Name] = t
	}
	mark := func(start, path string) {
		typ := start
		for _, part := range strings.Split(path, ".") {
			key[typ+"."+part] = true
			for _, fd := range types[typ].Fields {
				if fd.Name == part {
					typ = fd.Type
				}
			}
		}
	}
	for _, t := range m.Types {
		for _, p := range t.PrimaryKey {
			mark(t.Name, p)
		}
		for _, p := range t.HashKey {
			if t.Kind == Set {
				mark(t.Element, p)
			} else {
				mark(t.Key, p)
			}
		}
	}
	top := map[string]bool{}
	for _, name := range m.TopLevel {
		top[name] = true
	}
	out := Model{TopLevel: m.TopLevel, NumShards: m.NumShards}
	trimmedOther := false
	for _, t := range m.Types {
		if t.Kind == Object && len(t.Fields) > 2 && (top[t.Name] || !trimmedOther) {
			for i := len(t.Fields) - 1; i >= 0; i-- {
				if !key[t.Name+"."+t.Fields[i].Name] {
					t.Fields = append(append([]FieldDef(nil), t.Fields[:i]...), t.Fields[i+1:]...)
					trimmedOther = trimmedOther || !top[t.Name]
					break
				}
			}
		}
		out.Types = append(out.Types, t)
	}
	// Keep only what the top-level types still reach.
	reached := map[string]bool{}
	byName := map[string]TypeDef{}
	for _, t := range out.Types {
		byName[t.Name] = t
	}
	var visit func(name string)
	visit = func(name string) {
		t, ok := byName[name]
		if !ok || reached[name] {
			return
		}
		reached[name] = true
		for _, fd := range t.Fields {
			if !fd.IsScalar() {
				visit(fd.Type)
			}
		}
		visit(t.Element)
		visit(t.Key)
		visit(t.Value)
	}
	for _, name := range m.TopLevel {
		visit(name)
	}
	kept := out.Types[:0:0]
	for _, t := range out.Types {
		if reached[t.Name] {
			kept = append(kept, t)
		}
	}
	out.Types = kept
	return out
}

// projectValue drops from a record everything the model does not declare.
func projectValue(m Model, typ string, value any) any {
	t, ok := m.Type(typ)
	if !ok || value == nil {
		return nil
	}
	switch t.Kind {
	case Object:
		in, _ := value.(map[string]any)
		out := map[string]any{}
		for _, fd := range t.Fields {
			v, present := in[fd.Name]
			if !present || v == nil {
				continue
			}
			if fd.IsScalar() {
				out[fd.Name] = v
			} else if p := projectValue(m, fd.Type, v); p != nil {
				out[fd.Name] = p
			}
		}
		return out
	case List, Set:
		in, _ := value.([]any)
		out := make([]any, 0, len(in))
		for _, e := range in {
			out = append(out, projectValue(m, t.Element, e))
		}
		return out
	default:
		in, _ := value.([]any)
		out := make([]any, 0, len(in))
		for _, e := range in {
			pair := e.([]any)
			out = append(out, []any{projectValue(m, t.Key, pair[0]), projectValue(m, t.Value, pair[1])})
		}
		return out
	}
}
