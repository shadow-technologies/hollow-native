// SPDX-License-Identifier: Apache-2.0

package write

import (
	"errors"
	"fmt"
	"math/bits"
	"slices"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// Remap records, per type, the ordinals a compaction moved: old ordinal to
// new ordinal.
type Remap map[string]map[int32]int32

// CompactionConfig decides when a type is compacted
// (HollowCompactor.CompactionConfig). A type is a candidate when the
// fixed-length bytes its ordinal holes cost exceed MinCandidateHoleCostInBytes
// and the holes make up more than MinCandidateHolePercentage percent of its
// ordinal space.
//
// The zero CompactionConfig makes every type with at least one hole a
// candidate and compacts every candidate in one cycle.
type CompactionConfig struct {
	// MinCandidateHoleCostInBytes is the size, in bytes of fixed-length
	// data, that a type's holes must exceed for it to be a candidate.
	MinCandidateHoleCostInBytes int64
	// MinCandidateHolePercentage is the percentage of a type's ordinal
	// space that its holes must exceed for it to be a candidate.
	MinCandidateHolePercentage int
	// ApproxDeltaBytesPerCycle caps the approximate size of a compaction's
	// delta. When set, a compaction relocates records of only the candidate
	// with the costliest holes, and only as many as fit the budget, so that
	// compaction converges over several cycles. Zero means no cap: every
	// candidate is compacted at once.
	ApproxDeltaBytesPerCycle int64
}

// Compactor compacts a write engine's state: it produces exactly the same
// data, with the records of candidate types moved from their highest
// ordinals into the lowest holes (Java's HollowCompactor). Records that
// reference a moved record, directly or transitively, are rewritten and so
// move too. A compaction may need several cycles to converge.
//
// The engine must be at the start of a cycle (PrepareForNextCycle called,
// nothing added), and state must be the read state of the engine's previous
// state, the one its last cycle published. A Compactor plans once and
// serves one cycle.
type Compactor struct {
	engine *Engine
	state  *read.Engine
	config CompactionConfig
	plan   map[string]int
}

// ErrCompactorStale is returned by Compact when the read state does not hold
// the engine's previous state, or the engine is not at the start of a cycle.
var ErrCompactorStale = errors.New("compactor: the write engine is not at the start of a cycle over the given read state")

// NewCompactor returns a compactor of engine, whose previous state state
// holds.
func NewCompactor(engine *Engine, state *read.Engine, config CompactionConfig) (*Compactor, error) {
	if engine == nil || state == nil {
		return nil, fmt.Errorf("compactor needs a write engine and its read state")
	}
	if config.ApproxDeltaBytesPerCycle < 0 {
		return nil, fmt.Errorf("compactor: ApproxDeltaBytesPerCycle must not be negative, was %d", config.ApproxDeltaBytesPerCycle)
	}
	return &Compactor{engine: engine, state: state, config: config}, nil
}

// NeedsCompaction reports whether any type is a compaction candidate that a
// cycle can make progress on.
func (c *Compactor) NeedsCompaction() bool {
	return len(c.compactionPlan()) > 0
}

// Compact populates the cycle with the compacted state: every record of the
// previous state, relocated where planned. It returns the ordinals that
// changed. Write and publish the cycle as usual afterwards; the delta
// carries the relocation.
func (c *Compactor) Compact() (Remap, error) {
	e := c.engine
	if e.isWriting() {
		return nil, ErrNotAcceptingRecords
	}
	if err := c.checkState(); err != nil {
		return nil, err
	}
	plan := c.compactionPlan()
	remap := Remap{}
	relocated := ordinalSets{}
	for _, ts := range e.dependencyOrder() {
		n, ok := plan[ts.schema.Name]
		if !ok {
			continue
		}
		moved := ts.relocate(n)
		set := relocated.get(ts)
		for from := range moved {
			set.set(from)
		}
		remap[ts.schema.Name] = moved
	}
	e.addReferencingOutsideClosure(relocated)
	var buf []byte
	for _, ts := range e.dependencyOrder() {
		if _, ok := plan[ts.schema.Name]; ok {
			continue
		}
		ts.current.or(&ts.previous)
		if set := relocated[ts]; set != nil && set.cardinality() > 0 {
			targets := e.referenceTargets(ts)
			moved := map[int32]int32{}
			lookup := func(slot int, ordinal int32) int32 {
				if t := targets[slot]; t != nil {
					if to, ok := remap[t.schema.Name][ordinal]; ok {
						return to
					}
				}
				return ordinal
			}
			var err error
			set.forEachOrdinal(func(ordinal int32) {
				rec := ts.ords.record(ordinal)
				if rec == nil || err != nil {
					return
				}
				buf, _ = ts.remapRecord(buf[:0], rec, lookup)
				var to int32
				if to, _, err = ts.ords.getOrAssignGuarded(buf, nil, nil, 0); err != nil {
					err = fmt.Errorf("compact type %s: %w", ts.schema.Name, err)
					return
				}
				ts.current.set(to)
				ts.current.clear(ordinal)
				if to != ordinal {
					moved[ordinal] = to
				}
			})
			if err != nil {
				return nil, err
			}
			if len(moved) > 0 {
				remap[ts.schema.Name] = moved
			}
		}
	}
	return remap, nil
}

// checkState verifies that the engine is at the start of a cycle whose
// previous state the read state holds.
func (c *Compactor) checkState() error {
	for _, ts := range c.engine.orderedTypes() {
		empty := ts.current.cardinality() == 0
		previous := ts.previous.trimmedWords()
		if !empty {
			return fmt.Errorf("%w: type %s already has records in this cycle", ErrCompactorStale, ts.schema.Name)
		}
		t, ok := c.state.Type(ts.schema.Name)
		var populated []uint64
		if ok {
			populated = t.PopulatedOrdinals()
		}
		if !wordsEqual(previous, populated) {
			return fmt.Errorf("%w: type %s differs", ErrCompactorStale, ts.schema.Name)
		}
	}
	return nil
}

func wordsEqual(a, b []uint64) bool {
	if len(a) < len(b) {
		a, b = b, a
	}
	for i := range b {
		if a[i] != b[i] {
			return false
		}
	}
	for _, w := range a[len(b):] {
		if w != 0 {
			return false
		}
	}
	return true
}

// relocate moves the n highest populated records of the previous state
// into the lowest holes below them, carrying every other record over, and
// returns the moves. The old ordinals keep their records (for the reverse
// delta) until the next cycle frees them.
func (ts *typeState) relocate(n int) map[int32]int32 {
	ts.current.or(&ts.previous)
	populated := &ts.previous
	moved := make(map[int32]int32, n)
	from, to := populated.length(), int32(-1)
	for range n {
		for from--; from >= 0 && !populated.get(from); from-- {
		}
		for to++; populated.get(to); to++ {
		}
		if from < 0 || to >= from {
			break
		}
		ts.ords.relocate(from, to, ts.ords.record(from))
		ts.current.clear(from)
		ts.current.set(to)
		moved[from] = to
	}
	ts.ords.reserve()
	return moved
}

// compactionPlan returns the types to compact in this cycle and how many
// records to relocate in each (HollowCompactor.calculateCompactionPlan).
func (c *Compactor) compactionPlan() map[string]int {
	if c.plan != nil {
		return c.plan
	}
	targets := c.findCompactionTargets()
	budget := c.config.ApproxDeltaBytesPerCycle
	if budget > 0 {
		targets = c.focusOnCostliestType(targets)
	}
	plan := map[string]int{}
	for _, name := range targets {
		t, _ := c.state.Type(name)
		populated := t.PopulatedOrdinals()
		n := numMisplacedOrdinals(populated)
		if budget > 0 {
			n = c.relocationsWithinDeltaBudget(name, populated, n)
		}
		if n > 0 {
			plan[name] = n
		}
	}
	c.plan = plan
	return plan
}

// findCompactionTargets returns the candidate types, in dependency order,
// leaving out any candidate that depends on another chosen one.
func (c *Compactor) findCompactionTargets() []string {
	var targets []string
	for _, name := range dependencyOrderedNames(c.state) {
		if !c.isCompactionCandidate(name) {
			continue
		}
		dependent := false
		for _, target := range targets {
			if dependsOn(c.state, name, target) {
				dependent = true
				break
			}
		}
		if !dependent {
			targets = append(targets, name)
		}
	}
	return targets
}

func (c *Compactor) isCompactionCandidate(name string) bool {
	t, ok := c.state.Type(name)
	if !ok {
		return false
	}
	populated := t.PopulatedOrdinals()
	length := bitLength(populated)
	if length == 0 {
		return false
	}
	holes := length - popCount(populated)
	holePercentage := float64(holes) / float64(length) * 100
	return holePercentage > float64(c.config.MinCandidateHolePercentage) &&
		approximateHoleCostInBytes(t) > c.config.MinCandidateHoleCostInBytes
}

// focusOnCostliestType narrows the targets to the one whose holes cost most.
func (c *Compactor) focusOnCostliestType(targets []string) []string {
	best, bestCost := "", int64(-1)
	for _, name := range targets {
		t, _ := c.state.Type(name)
		if cost := approximateHoleCostInBytes(t); cost > bestCost {
			best, bestCost = name, cost
		}
	}
	if best == "" {
		return targets
	}
	return []string{best}
}

// relocationsWithinDeltaBudget returns how many of the n highest records
// can move within the delta budget (at least one, unless a single record
// alone exceeds it).
func (c *Compactor) relocationsWithinDeltaBudget(name string, populated []uint64, n int) int {
	budget := c.config.ApproxDeltaBytesPerCycle
	deltaBytes := c.approximateDeltaBytes(name, highestOrdinals(populated, n))
	if deltaBytes <= budget {
		return n
	}
	if single := c.approximateDeltaBytes(name, highestOrdinals(populated, 1)); single > budget {
		return 0
	}
	return int(max(1, int64(n)*budget/deltaBytes))
}

// approximateDeltaBytes estimates the delta that relocating the given
// records of a type churns: the records and everything referencing them.
func (c *Compactor) approximateDeltaBytes(name string, relocate *bitSet) int64 {
	ts := c.engine.typeState(name)
	if ts == nil {
		return 0
	}
	churned := ordinalSets{ts: relocate}
	c.engine.addReferencingOutsideClosure(churned)
	var total int64
	for t, set := range churned {
		total += int64(set.cardinality()) * c.approximateRecordSizeInBytes(t.schema.Name)
	}
	return total
}

func (c *Compactor) approximateRecordSizeInBytes(name string) int64 {
	t, ok := c.state.Type(name)
	if !ok {
		return 0
	}
	n := popCount(t.PopulatedOrdinals())
	if n == 0 {
		return 0
	}
	return max(1, approximateHeapFootprintInBytes(t)/int64(n))
}

// numMisplacedOrdinals counts the populated ordinals at or above the
// number of populated ordinals: the records a compaction must move.
func numMisplacedOrdinals(populated []uint64) int {
	card := int32(popCount(populated))
	n := 0
	for wi, w := range populated {
		for ; w != 0; w &= w - 1 {
			if int32(wi*64+bits.TrailingZeros64(w)) >= card {
				n++
			}
		}
	}
	return n
}

// highestOrdinals returns the n highest members of populated.
func highestOrdinals(populated []uint64, n int) *bitSet {
	out := &bitSet{}
	for wi := len(populated) - 1; wi >= 0 && n > 0; wi-- {
		for w := populated[wi]; w != 0 && n > 0; n-- {
			b := 63 - bits.LeadingZeros64(w)
			out.set(int32(wi*64 + b))
			w &^= 1 << uint(b)
		}
	}
	return out
}

func typeMaxOrdinal(t read.TypeState) int32 {
	switch {
	case t.Object != nil:
		return t.Object.MaxOrdinal
	case t.List != nil:
		return t.List.MaxOrdinal
	case t.Set != nil:
		return t.Set.MaxOrdinal
	case t.Map != nil:
		return t.Map.MaxOrdinal
	}
	return -1
}

// approximateHoleCostInBytes is HollowTypeReadState.getApproximateHoleCostInBytes:
// the fixed-length bits of every unpopulated ordinal up to the type's
// maximum ordinal, per shard.
func approximateHoleCostInBytes(t read.TypeState) int64 {
	var bitsPerShard []int64
	switch {
	case t.Object != nil:
		for _, sh := range t.Object.Shards {
			bitsPerShard = append(bitsPerShard, int64(sh.BitsPerRecord))
		}
	case t.List != nil:
		for _, sh := range t.List.Shards {
			bitsPerShard = append(bitsPerShard, int64(sh.BitsPerListPointer))
		}
	case t.Set != nil:
		for _, sh := range t.Set.Shards {
			bitsPerShard = append(bitsPerShard, int64(sh.BitsPerFixedLengthSetPortion))
		}
	case t.Map != nil:
		for _, sh := range t.Map.Shards {
			bitsPerShard = append(bitsPerShard, int64(sh.BitsPerFixedLengthMapPortion))
		}
	}
	if len(bitsPerShard) == 0 {
		return 0
	}
	populated := t.PopulatedOrdinals()
	mask := int32(len(bitsPerShard) - 1)
	var holeBits int64
	for o := int32(0); o <= typeMaxOrdinal(t); o++ {
		if int(o>>6) < len(populated) && populated[o>>6]&(1<<(uint(o)&63)) != 0 {
			continue
		}
		holeBits += bitsPerShard[o&mask]
	}
	return holeBits >> 3
}

// approximateHeapFootprintInBytes is
// HollowTypeReadState.getApproximateHeapFootprintInBytes.
func approximateHeapFootprintInBytes(t read.TypeState) int64 {
	var total int64
	switch {
	case t.Object != nil:
		for _, sh := range t.Object.Shards {
			total += int64(sh.BitsPerRecord) * int64(sh.MaxOrdinal+1) / 8
			for _, v := range sh.VarData {
				total += int64(len(v))
			}
		}
	case t.List != nil:
		for _, sh := range t.List.Shards {
			total += (int64(sh.MaxOrdinal+1)*int64(sh.BitsPerListPointer) + sh.TotalNumberOfElements*int64(sh.BitsPerElement)) / 8
		}
	case t.Set != nil:
		for _, sh := range t.Set.Shards {
			total += (int64(sh.MaxOrdinal+1)*int64(sh.BitsPerFixedLengthSetPortion) + sh.TotalNumberOfBuckets*int64(sh.BitsPerElement)) / 8
		}
	case t.Map != nil:
		for _, sh := range t.Map.Shards {
			total += (int64(sh.MaxOrdinal+1)*int64(sh.BitsPerFixedLengthMapPortion) + sh.TotalNumberOfBuckets*int64(sh.BitsPerMapEntry)) / 8
		}
	}
	return total
}

func popCount(words []uint64) int {
	n := 0
	for _, w := range words {
		n += bits.OnesCount64(w)
	}
	return n
}

func bitLength(words []uint64) int {
	for i := len(words) - 1; i >= 0; i-- {
		if words[i] != 0 {
			return i*64 + bits.Len64(words[i])
		}
	}
	return 0
}

// dependencyOrderedNames lists a read state's types with every type after
// the types it references, by name among peers.
func dependencyOrderedNames(state *read.Engine) []string {
	byName := map[string]schema.Schema{}
	var names []string
	for _, t := range state.Types {
		byName[t.Schema.Name] = t.Schema
		names = append(names, t.Schema.Name)
	}
	slices.Sort(names)
	var out []string
	visited := map[string]bool{}
	var visit func(string)
	visit = func(name string) {
		if visited[name] {
			return
		}
		visited[name] = true
		for _, dep := range schemaReferences(byName[name]) {
			if _, ok := byName[dep]; ok {
				visit(dep)
			}
		}
		out = append(out, name)
	}
	for _, name := range names {
		visit(name)
	}
	return out
}

// dependsOn reports whether type name transitively references type target
// (HollowSchemaSorter.typeIsTransitivelyDependent).
func dependsOn(state *read.Engine, name, target string) bool {
	seen := map[string]bool{}
	var walk func(string) bool
	walk = func(n string) bool {
		if seen[n] {
			return false
		}
		seen[n] = true
		t, ok := state.Type(n)
		if !ok {
			return false
		}
		for _, dep := range schemaReferences(t.Schema) {
			if dep == target || walk(dep) {
				return true
			}
		}
		return false
	}
	return name != target && walk(name)
}

// schemaReferences returns the types a schema references.
func schemaReferences(s schema.Schema) []string {
	switch s.Kind {
	case schema.ObjectKind:
		var out []string
		for _, f := range s.Fields {
			if f.Type == schema.Reference {
				out = append(out, f.ReferencedType)
			}
		}
		return out
	case schema.ListKind, schema.SetKind:
		return []string{s.Element}
	case schema.MapKind:
		return []string{s.Key, s.Value}
	}
	return nil
}
