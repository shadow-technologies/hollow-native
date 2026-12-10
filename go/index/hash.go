// SPDX-License-Identifier: Apache-2.0

package index

import (
	"fmt"
	"iter"
	"math"
	"slices"
	"strings"
	"sync"
	"sync/atomic"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// HashIndex finds the records that match a key made of one or more field
// paths, and selects from each of them a record along a select path. It is
// Java's HollowHashIndex.
//
// Field paths follow references with dots and traverse collections: a list
// or set with "element", a map with "key" or "value", so that
// "actors.element.name.value" matches a movie by any of its actors' names.
// Unlike a primary key, a path is not expanded: one that ends at a
// reference matches the referenced ordinal. Match fields under the same
// collection element are matched together (both on one actor), fields
// under different collections independently.
//
// The select path picks what a match returns: "" the matching record itself,
// a path through references or collections the records it reaches (a path
// that ends at a value field selects the record holding the field). Each
// key returns each selected ordinal once, in ascending order.
//
// Lookups are safe for concurrent use, including while
// ListenForDeltaUpdates moves the index to a new state: a lookup sees the
// index before or after an update, never a mix.
type HashIndex struct {
	typeName   string
	selectPath string
	queryPaths []string

	state atomic.Pointer[hashState]

	updateMu sync.Mutex
	follower follower
}

// hashState is one immutable version of a hash index. Matches are grouped
// by key; each group has a representative match, whose ordinals at the
// match fields' bases the lookup compares a key with, and a run of select
// ordinals.
type hashState struct {
	plan *hashPlan
	at   State // the state indexed

	table   fixedArray // group+1 in each bucket; 0 is empty
	size    uint64     // number of buckets
	reps    fixedArray // for group g, the representative's base ordinals at g*len(plan.matchBases)
	offsets fixedArray // group g selects selects[offsets[g]:offsets[g+1]]
	selects fixedArray // selected ordinals, ascending within each group
	groups  uint64
}

// NewHashIndex indexes the records of typeName by the given match field
// paths (queryPaths), selecting along selectPath ("" selects the matching
// records themselves). It returns an error when no match path is given, when
// the type is not an object type of engine, or when a path does not
// resolve.
func NewHashIndex(engine read.Engine, typeName, selectPath string, queryPaths ...string) (*HashIndex, error) {
	if len(queryPaths) == 0 {
		return nil, fmt.Errorf("hash index on %s: at least one match field path is required", typeName)
	}
	idx := &HashIndex{typeName: typeName, selectPath: selectPath, queryPaths: append([]string(nil), queryPaths...)}
	s, err := idx.build(stateOf(engine))
	if err != nil {
		return nil, err
	}
	idx.state.Store(s)
	return idx, nil
}

// travNode is a node of the traversal tree: the base paths of the match and
// select fields, merged by common prefix as Java's TraversalTreeBuilder
// merges them. A traversal binds an ordinal to every node; a combination of
// bindings is a match.
type travNode struct {
	typ  read.TypeState
	base int // the base field bound at this node, or -1

	refs       []travRef // object nodes: references followed
	element    *travNode // list and set nodes
	key, value *travNode // map nodes
	names      map[string]*travNode
}

type travRef struct {
	field int
	node  *travNode
}

// hashField is a compiled match field: a reader from its base ordinal.
type hashField struct {
	slot   int // the field's base, as a position in hashPlan.matchBases
	reader fieldReader
}

// hashPlan is the compiled form of an index's paths for one state.
type hashPlan struct {
	root       *travNode
	rootState  *read.ObjectState
	numBases   int
	matchBases []int // the bases of the match fields, distinct
	fields     []hashField
	kinds      []fieldKind // of the match fields
	selectBase int
	flat       bool // every base is the root: one match per record
}

// compile binds the index's paths to engine, as Java's HollowPreindexer
// does: a match path splits after its last collection segment into a base
// path, which the traversal binds, and object fields read from the base
// ordinal; the select path is all base.
func (i *HashIndex) compile(engine read.Engine) (*hashPlan, error) {
	rootType, ok := engine.Type(i.typeName)
	if !ok || rootType.Object == nil {
		return nil, fmt.Errorf("object type %s not found", i.typeName)
	}
	p := &hashPlan{rootState: rootType.Object, root: &travNode{typ: rootType, base: -1}}
	bases := map[string]int{}
	baseOf := func(segs []segment) (int, error) {
		key := pathString(segs)
		if b, ok := bases[key]; ok {
			return b, nil
		}
		n, err := p.root.walk(engine, segs)
		if err != nil {
			return 0, err
		}
		b := len(bases)
		bases[key] = b
		n.base = b
		return b, nil
	}
	slotOf := map[int]int{}
	for _, path := range i.queryPaths {
		segs, err := parsePath(engine, i.typeName, path, false, true)
		if err != nil {
			return nil, fmt.Errorf("hash index on %s: %w", i.typeName, err)
		}
		split := 0
		for n, seg := range segs {
			if seg.kind != schema.ObjectKind {
				split = n + 1
			}
		}
		b, err := baseOf(segs[:split])
		if err != nil {
			return nil, fmt.Errorf("hash index on %s: %w", i.typeName, err)
		}
		slot, ok := slotOf[b]
		if !ok {
			slot = len(p.matchBases)
			slotOf[b] = slot
			p.matchBases = append(p.matchBases, b)
		}
		r, err := bindReader(engine, segs[split:])
		if err != nil {
			return nil, fmt.Errorf("hash index on %s: %w", i.typeName, err)
		}
		p.fields = append(p.fields, hashField{slot: slot, reader: r})
		p.kinds = append(p.kinds, r.kind)
	}
	segs, err := parsePath(engine, i.typeName, i.selectPath, false, true)
	if err != nil {
		return nil, fmt.Errorf("hash index on %s: select %w", i.typeName, err)
	}
	if n := len(segs); n > 0 && segs[n-1].kind == schema.ObjectKind && segs[n-1].children == "" {
		segs = segs[:n-1] // a value field selects the record holding it
	}
	if p.selectBase, err = baseOf(segs); err != nil {
		return nil, fmt.Errorf("hash index on %s: select %w", i.typeName, err)
	}
	p.numBases = len(bases)
	p.flat = p.numBases == 1 && p.root.base == 0
	return p, nil
}

// walk returns the node a base path leads to from n, adding nodes as needed.
func (n *travNode) walk(engine read.Engine, segs []segment) (*travNode, error) {
	for _, seg := range segs {
		child := n.names[seg.name]
		if child == nil {
			typ, ok := engine.Type(seg.children)
			if !ok {
				return nil, fmt.Errorf("type %s is not in the state", seg.children)
			}
			child = &travNode{typ: typ, base: -1}
			if n.names == nil {
				n.names = map[string]*travNode{}
			}
			n.names[seg.name] = child
			switch {
			case n.typ.Object != nil:
				n.refs = append(n.refs, travRef{field: seg.field, node: child})
			case n.typ.List != nil, n.typ.Set != nil:
				n.element = child
			case seg.name == "key":
				n.key = child
			default:
				n.value = child
			}
		}
		n = child
	}
	return n, nil
}

// visit binds ordinal o at n and calls next once for every combination of
// bindings of n's subtree, as Java's HollowIndexerTraversalNode does: the
// elements of a collection each give their own combinations, the children
// of a record or a map entry combine as a cross product, and a null
// reference gives none.
func (p *hashPlan) visit(n *travNode, o int32, row []int32, next func()) {
	if n.base >= 0 {
		row[n.base] = o
	}
	switch {
	case n.typ.Object != nil:
		p.visitRefs(n, o, 0, row, next)
	case n.typ.List != nil || n.typ.Set != nil:
		if n.element == nil {
			next()
			return
		}
		var elements iter.Seq[int32]
		if n.typ.List != nil {
			elements = n.typ.List.Values(o)
		} else {
			elements = n.typ.Set.Values(o)
		}
		for e := range elements {
			p.visit(n.element, e, row, next)
		}
	case n.typ.Map != nil:
		if n.key == nil && n.value == nil {
			next()
			return
		}
		for k, v := range n.typ.Map.All(o) {
			switch {
			case n.key != nil && n.value != nil:
				p.visit(n.key, k, row, func() { p.visit(n.value, v, row, next) })
			case n.key != nil:
				p.visit(n.key, k, row, next)
			default:
				p.visit(n.value, v, row, next)
			}
		}
	}
}

func (p *hashPlan) visitRefs(n *travNode, o int32, i int, row []int32, next func()) {
	if i == len(n.refs) {
		next()
		return
	}
	r := n.refs[i]
	child, ok := n.typ.Object.ReadOrdinalByIndex(o, r.field)
	if !ok {
		return
	}
	p.visit(r.node, child, row, func() { p.visitRefs(n, o, i+1, row, next) })
}

// reachable reports whether a query can match a value: Java's hash index
// compares with equals, which no null BOOLEAN, STRING or BYTES satisfies.
func reachable(k fieldKind, v *keyValue) bool {
	switch k {
	case kindBool:
		return v.bits != nullBool
	case kindString, kindBytes:
		return !v.null
	}
	return true
}

// groupBuilder groups matches by key while an index is built.
type groupBuilder struct {
	plan   *hashPlan
	slots  []int32 // open-addressed, power-of-two sized: group+1
	hashes []uint64
	reps   []int32 // len(plan.matchBases) per group
	vals   []keyValue
	other  keyValue
}

// group returns the group of the match whose base ordinals are row, adding
// one if needed. ok is false when no query can reach the match.
func (g *groupBuilder) group(row []int32) (int32, bool) {
	p := g.plan
	h := keySeed
	for f := range p.fields {
		hf := &p.fields[f]
		v := &g.vals[f]
		if !hf.reader.read(row[p.matchBases[hf.slot]], v) || !reachable(hf.reader.kind, v) {
			return 0, false
		}
		h = mix(h ^ v.hash(hf.reader.kind))
	}
	if len(g.hashes)*2 >= len(g.slots) {
		g.grow()
	}
	mask := uint64(len(g.slots) - 1)
	nb := len(p.matchBases)
	for b := h & mask; ; b = (b + 1) & mask {
		s := g.slots[b]
		if s == 0 {
			id := int32(len(g.hashes))
			g.slots[b] = id + 1
			g.hashes = append(g.hashes, h)
			for _, base := range p.matchBases {
				g.reps = append(g.reps, row[base])
			}
			return id, true
		}
		id := s - 1
		if g.hashes[id] == h && g.sameKey(g.reps[int(id)*nb:int(id+1)*nb]) {
			return id, true
		}
	}
}

// sameKey reports whether the representative with base ordinals rep has the
// key in g.vals.
func (g *groupBuilder) sameKey(rep []int32) bool {
	for f := range g.plan.fields {
		hf := &g.plan.fields[f]
		if !hf.reader.read(rep[hf.slot], &g.other) || !g.vals[f].equal(hf.reader.kind, &g.other) {
			return false
		}
	}
	return true
}

func (g *groupBuilder) grow() {
	size := max(64, 2*len(g.slots))
	g.slots = make([]int32, size)
	mask := uint64(size - 1)
	for id, h := range g.hashes {
		b := h & mask
		for g.slots[b] != 0 {
			b = (b + 1) & mask
		}
		g.slots[b] = int32(id) + 1
	}
}

// build indexes the records of state at from scratch.
func (i *HashIndex) build(at State) (*hashState, error) {
	p, err := i.compile(at.Engine)
	if err != nil {
		return nil, err
	}
	g := &groupBuilder{plan: p, vals: make([]keyValue, len(p.fields))}
	n := p.rootState.PopulatedCount()
	groupOf := make([]int32, 0, n)
	selected := make([]int32, 0, n)
	var tooMany bool
	if p.flat {
		row := []int32{0}
		for o := range p.rootState.Ordinals() {
			row[0] = o
			if id, ok := g.group(row); ok {
				groupOf = append(groupOf, id)
				selected = append(selected, o)
			}
		}
	} else {
		row := make([]int32, p.numBases)
		emit := func() {
			if len(groupOf) == math.MaxInt32 {
				tooMany = true
				return
			}
			if id, ok := g.group(row); ok {
				groupOf = append(groupOf, id)
				selected = append(selected, row[p.selectBase])
			}
		}
		for o := range p.rootState.Ordinals() {
			p.visit(p.root, o, row, emit)
			if tooMany {
				return nil, fmt.Errorf("hash index on %s: more than %d matches", i.typeName, math.MaxInt32)
			}
		}
	}
	s := finishHashState(p, g, groupOf, selected)
	s.at = at
	return s, nil
}

// finishHashState packs the grouped matches into a hashState.
func finishHashState(p *hashPlan, g *groupBuilder, groupOf, selected []int32) *hashState {
	numGroups := len(g.hashes)
	// Counting sort of the selected ordinals by group, keeping their order.
	starts := make([]int32, numGroups+1)
	for _, id := range groupOf {
		starts[id+1]++
	}
	for id := 1; id <= numGroups; id++ {
		starts[id] += starts[id-1]
	}
	sorted := make([]int32, len(selected))
	fill := append([]int32(nil), starts[:numGroups]...)
	maxSelected := int32(0)
	for n, id := range groupOf {
		sorted[fill[id]] = selected[n]
		fill[id]++
		maxSelected = max(maxSelected, selected[n])
	}
	if !p.flat {
		// A record can select the same ordinal several times, and selects
		// need not come in ascending order: sort and deduplicate each group.
		out := 0
		for id := 0; id < numGroups; id++ {
			run := sorted[starts[id]:starts[id+1]]
			slices.Sort(run)
			run = slices.Compact(run)
			starts[id] = int32(out)
			out += copy(sorted[out:], run)
		}
		starts[numGroups] = int32(out)
		sorted = sorted[:out]
	}
	s := &hashState{plan: p, groups: uint64(numGroups)}
	s.selects = newFixedArray(uint64(len(sorted)), bitsFor(uint64(maxSelected)))
	for n, o := range sorted {
		s.selects.set(uint64(n), uint64(o))
	}
	s.offsets = newFixedArray(uint64(numGroups+1), bitsFor(uint64(len(sorted))))
	for id, start := range starts {
		s.offsets.set(uint64(id), uint64(start))
	}
	maxRep := int32(0)
	for _, o := range g.reps {
		maxRep = max(maxRep, o)
	}
	s.reps = newFixedArray(uint64(len(g.reps)), bitsFor(uint64(maxRep)))
	for n, o := range g.reps {
		s.reps.set(uint64(n), uint64(o))
	}
	s.size = uint64(numGroups)*10/7 + 1 // a load factor of at most 0.7, as Java's
	s.table = newFixedArray(s.size, bitsFor(uint64(numGroups)))
	for id, h := range g.hashes {
		b := bucketOf(h, s.size)
		for s.table.get(b) != 0 {
			if b++; b == s.size {
				b = 0
			}
		}
		s.table.set(b, uint64(id)+1)
	}
	return s
}

// groupMatches reports whether group id has the key q.
func (s *hashState) groupMatches(id uint64, q *queryKey) bool {
	p := s.plan
	nb := uint64(len(p.matchBases))
	for f := range p.fields {
		hf := &p.fields[f]
		var v keyValue
		base := int32(s.reps.get(id*nb + uint64(hf.slot)))
		if !hf.reader.read(base, &v) {
			return false
		}
		if qv := q.value(f, hf.reader.kind); !qv.equal(hf.reader.kind, &v) {
			return false
		}
	}
	return true
}

// find returns the matches of key q.
func (s *hashState) find(q *queryKey) HashMatches {
	b := bucketOf(q.hash, s.size)
	for {
		v := s.table.get(b)
		if v == 0 {
			return HashMatches{s: s}
		}
		if id := v - 1; s.groupMatches(id, q) {
			return HashMatches{s: s, start: s.offsets.get(id), end: s.offsets.get(id + 1)}
		}
		if b++; b == s.size {
			b = 0
		}
	}
}

// FindMatches returns the ordinals selected by the records whose match
// fields equal values, in field order, without copying them: FindMatches
// does not allocate, except to encode a non-ASCII string. The result is
// empty when no record matches and when values cannot be a key of the index
// (wrong count or types).
//
// Values convert as for UniqueKey.Find, except that, as in Java's hash
// index, NaN matches NaN (and null FLOAT and DOUBLE fields), and nil matches
// nothing.
func (i *HashIndex) FindMatches(values ...any) HashMatches {
	s := i.state.Load()
	q, ok := newQueryKey(s.plan.kinds, values, hashLookup)
	if !ok {
		return HashMatches{s: s}
	}
	return s.find(&q)
}

// The typed lookups are FindMatches for a key of one field, without boxing
// the value: they do not allocate (except FindMatchesString, to encode a
// non-ASCII string), and find nothing when the index's key is not one field
// of a type the value converts to as FindMatches converts it.

// FindMatchesInt64 is FindMatches for a key of one integer field (INT, LONG
// or a REFERENCE ordinal).
func (i *HashIndex) FindMatchesInt64(value int64) HashMatches {
	s := i.state.Load()
	if len(s.plan.kinds) != 1 {
		return HashMatches{s: s}
	}
	v, ok := int64Query(s.plan.kinds[0], value)
	return s.findValue(v, ok)
}

// FindMatchesString is FindMatches for a key of one STRING field.
func (i *HashIndex) FindMatchesString(value string) HashMatches {
	s := i.state.Load()
	if len(s.plan.kinds) != 1 {
		return HashMatches{s: s}
	}
	v, ok := stringQuery(s.plan.kinds[0], value)
	return s.findValue(v, ok)
}

// FindMatchesBool is FindMatches for a key of one BOOLEAN field.
func (i *HashIndex) FindMatchesBool(value bool) HashMatches {
	s := i.state.Load()
	if len(s.plan.kinds) != 1 {
		return HashMatches{s: s}
	}
	v, ok := boolQuery(s.plan.kinds[0], value)
	return s.findValue(v, ok)
}

// FindMatchesFloat64 is FindMatches for a key of one FLOAT or DOUBLE field.
// A FLOAT field matches value converted to float32; NaN matches NaN.
func (i *HashIndex) FindMatchesFloat64(value float64) HashMatches {
	s := i.state.Load()
	if len(s.plan.kinds) != 1 {
		return HashMatches{s: s}
	}
	v, ok := floatQuery(s.plan.kinds[0], value, hashLookup)
	return s.findValue(v, ok)
}

// FindMatchesBytes is FindMatches for a key of one BYTES field. A nil value
// matches nothing.
func (i *HashIndex) FindMatchesBytes(value []byte) HashMatches {
	s := i.state.Load()
	if len(s.plan.kinds) != 1 {
		return HashMatches{s: s}
	}
	v, ok := bytesQuery(s.plan.kinds[0], value)
	return s.findValue(v, ok)
}

// findValue looks up a converted single-field key.
func (s *hashState) findValue(v keyValue, ok bool) HashMatches {
	if !ok {
		return HashMatches{s: s}
	}
	q := queryKey{mode: hashLookup, hash: mix(keySeed ^ v.hash(s.plan.kinds[0]))}
	q.vals[0] = v
	return s.find(&q)
}

// Find returns the selected ordinals as FindMatches does, as int32 values.
func (i *HashIndex) Find(values ...any) []any {
	m := i.FindMatches(values...)
	if m.Len() == 0 {
		return nil
	}
	out := make([]any, 0, m.Len())
	for o := range m.All() {
		out = append(out, o)
	}
	return out
}

// FindOrdinals returns the selected ordinals as FindMatches does, in a new
// slice (nil when there are none).
func (i *HashIndex) FindOrdinals(values ...any) []int32 {
	m := i.FindMatches(values...)
	if m.Len() == 0 {
		return nil
	}
	return m.AppendTo(make([]int32, 0, m.Len()))
}

// HashMatches is the result of a hash index lookup: the selected ordinals,
// in ascending order, and the State they were found in. It reads them from
// the index's state at the time of the lookup and stays valid after the
// index moves on. Read the records through State().Engine (or an API of
// State().Version): for an index that follows a consumer, that is the only
// state guaranteed to hold them. The zero value is an empty result.
type HashMatches struct {
	s          *hashState
	start, end uint64
}

// State returns the state the lookup was answered from (the zero State for
// the zero HashMatches).
func (m HashMatches) State() State {
	if m.s == nil {
		return State{Version: math.MinInt64}
	}
	return m.s.at
}

// Len returns the number of ordinals.
func (m HashMatches) Len() int { return int(m.end - m.start) }

// At returns the i-th ordinal, or -1 if i is out of range.
func (m HashMatches) At(i int) int32 {
	if i < 0 || i >= m.Len() {
		return -1
	}
	return int32(m.s.selects.get(m.start + uint64(i)))
}

// All iterates the ordinals.
func (m HashMatches) All() iter.Seq[int32] {
	return func(yield func(int32) bool) {
		for n := m.start; n < m.end; n++ {
			if !yield(int32(m.s.selects.get(n))) {
				return
			}
		}
	}
}

// AppendTo appends the ordinals to dst.
func (m HashMatches) AppendTo(dst []int32) []int32 {
	for n := m.start; n < m.end; n++ {
		dst = append(dst, int32(m.s.selects.get(n)))
	}
	return dst
}

// TypeName returns the indexed object type name.
func (i *HashIndex) TypeName() string { return i.typeName }

// SelectPath returns the select field path.
func (i *HashIndex) SelectPath() string { return i.selectPath }

// QueryPaths returns the match field paths.
func (i *HashIndex) QueryPaths() []string { return append([]string(nil), i.queryPaths...) }

// ApproxHeapFootprintInBytes returns the approximate memory the index holds,
// excluding the type states it reads.
func (i *HashIndex) ApproxHeapFootprintInBytes() int64 {
	s := i.state.Load()
	return s.table.heapBytes() + s.reps.heapBytes() + s.offsets.heapBytes() + s.selects.heapBytes()
}

// ListenForDeltaUpdates keeps the index current as consumer c refreshes: as
// Java's hash index, it rebuilds itself after each snapshot and delta. An
// update that fails leaves the index as it was and is reported by
// LifecycleError. Call DetachFromDeltaUpdates when the index is no longer
// needed.
func (i *HashIndex) ListenForDeltaUpdates(c Registrar) error {
	return i.follower.listen(c, i.update)
}

// DetachFromDeltaUpdates stops following consumer refreshes.
func (i *HashIndex) DetachFromDeltaUpdates() { i.follower.detach() }

// LifecycleError returns the error of the most recent failed update, or nil
// if the most recent update succeeded.
func (i *HashIndex) LifecycleError() error { return i.follower.lastError() }

func (i *HashIndex) update(at State, _ bool) error {
	i.updateMu.Lock()
	defer i.updateMu.Unlock()
	next, err := i.build(at)
	if err != nil {
		return err
	}
	i.state.Store(next)
	return nil
}

// String describes the index.
func (i *HashIndex) String() string {
	return fmt.Sprintf("HashIndex[type=%s, select=%q, match=%s]", i.typeName, i.selectPath, strings.Join(i.queryPaths, ","))
}
