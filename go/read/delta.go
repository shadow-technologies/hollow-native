// SPDX-License-Identifier: Apache-2.0

package read

import (
	"cmp"
	"errors"
	"fmt"
	"io"
	"slices"

	"github.com/shadow-technologies/hollow-native/go/blob"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// ErrDeltaMismatch is returned by ApplyDelta for a delta that was not
// computed from the engine's current state: its origin randomized tag is not
// the state's current tag.
var ErrDeltaMismatch = errors.New("delta does not originate from the current state")

// ApplyDelta applies a delta or reverse delta blob.
//
// The delta must originate from the engine's current state (its origin tag
// is the current header's destination tag); otherwise ApplyDelta returns an
// error wrapping ErrDeltaMismatch. The whole blob is read and validated
// before the engine changes, so on any error the engine is left as it was.
// On success the engine's header becomes the delta's, every changed type
// gets a new, fully packed state, and unchanged types keep theirs. Types the
// engine does not hold (filtered out or unknown) are skipped, and filtered
// object fields stay filtered.
func (e *Engine) ApplyDelta(r io.Reader) error {
	in := newInput(r)
	header, err := blob.NewReader(in.r).ReadHeader()
	if err != nil {
		return fmt.Errorf("read delta header: %w", unexpectedEOF(err))
	}
	if header.OriginRandomizedTag != e.Header.DestRandomizedTag {
		return fmt.Errorf("%w: delta origin tag %d, current state tag %d", ErrDeltaMismatch, header.OriginRandomizedTag, e.Header.DestRandomizedTag)
	}
	numStates, err := in.count("type count")
	if err != nil {
		return err
	}
	var updates []typeUpdate
	filtered := e.filtered
	seen := make(map[string]bool)
	for i := int32(0); i < numStates; i++ {
		s, err := schema.ReadBinary(in.r)
		if err != nil {
			return fmt.Errorf("read schema of type %d: %w", i, unexpectedEOF(err))
		}
		if seen[s.Name] {
			return corruptf("type %s appears twice", s.Name)
		}
		seen[s.Name] = true
		numShards, err := in.numShards()
		if err != nil {
			return fmt.Errorf("type %s: %w", s.Name, err)
		}
		idx := e.typeIndex(s.Name)
		if idx < 0 {
			filtered = true
			if err := discardType(in, s, numShards, true); err != nil {
				return fmt.Errorf("skip type %s: %w", s.Name, err)
			}
			continue
		}
		u, err := readTypeDelta(in, idx, &e.Types[idx], s, numShards)
		if err != nil {
			return fmt.Errorf("read delta of type %s: %w", s.Name, err)
		}
		filtered = filtered || u.droppedFields
		updates = append(updates, u)
	}

	// The blob is fully read and validated; nothing below can fail. Types
	// (and the shards of a type) are rebuilt concurrently, largest first;
	// each writes only its own slot, so the result does not depend on the
	// schedule. An old state is released as soon as its replacement is
	// built.
	types := slices.Clone(e.Types)
	e.Types = types
	fresh := make(map[int]bool, len(updates))
	order := make([]*typeUpdate, len(updates))
	for i := range updates {
		fresh[updates[i].index] = true
		order[i] = &updates[i]
	}
	slices.SortStableFunc(order, func(a, b *typeUpdate) int { return cmp.Compare(b.records(), a.records()) })
	g := newWorkGroup()
	for _, u := range order {
		g.do(u.records(), func() {
			types[u.index] = u.apply(g)
			*u = typeUpdate{}
		})
	}
	g.wait()
	e.bindHashKeys(func(i int) bool { return fresh[i] })
	e.Header = header
	e.filtered = filtered
	return nil
}

// typeUpdate is the parsed and validated delta of one type.
type typeUpdate struct {
	droppedFields bool
	index         int
	from          TypeState
	numShards     int32
	maxOrdinal    int32
	populated     []uint64
	objects       []objectDelta
	colls         []collDelta
}

// objectDelta is the delta of one object shard.
type objectDelta struct {
	deltaOrdinals
	data ObjectShard
}

// collDelta is the delta of one list, set or map shard.
type collDelta struct {
	deltaOrdinals
	data collShard
}

func readTypeDelta(in *input, idx int, cur *TypeState, s schema.Schema, numShards int32) (typeUpdate, error) {
	if s.Kind != cur.Schema.Kind {
		return typeUpdate{}, corruptf("delta changes the kind of type %s", s.Name)
	}
	u := typeUpdate{index: idx, from: *cur, numShards: numShards, maxOrdinal: -1}
	if numShards > 1 {
		var err error
		if u.maxOrdinal, err = in.maxOrdinal(); err != nil {
			return typeUpdate{}, err
		}
	}
	capacity := min(numShards, eagerShardLimit)
	shardMax := make([]int32, 0, capacity)
	if s.Kind == schema.ObjectKind {
		fieldMap := deltaFieldMap(s, cur.Schema)
		u.droppedFields = slices.Contains(fieldMap, -1)
		u.objects = make([]objectDelta, 0, capacity)
		for i := range numShards {
			var d objectDelta
			sh, err := readObjectShard(in, s, cur.Schema, fieldMap, &d.deltaOrdinals)
			if err != nil {
				return typeUpdate{}, fmt.Errorf("shard %d: %w", i, err)
			}
			d.data = sh
			u.objects = append(u.objects, d)
			shardMax = append(shardMax, sh.MaxOrdinal)
		}
	} else {
		u.colls = make([]collDelta, 0, capacity)
		for i := range numShards {
			var d collDelta
			c, err := readCollShard(in, s.Kind, &d.deltaOrdinals)
			if err != nil {
				return typeUpdate{}, fmt.Errorf("shard %d: %w", i, err)
			}
			d.data = c
			u.colls = append(u.colls, d)
			shardMax = append(shardMax, c.maxOrdinal)
		}
	}
	if numShards == 1 {
		u.maxOrdinal = shardMax[0]
	}

	// Only the previous records and the additions can need storage.
	// A producer may reserve and then drop a record in one cycle, so the
	// declared maximum can include trailing holes. Preserve that maximum
	// on the type without materializing holes past the last possible record.
	from := cur.PopulatedOrdinals()
	shift := shardShift(int(numShards))
	ordinals := func(i int) deltaOrdinals {
		if u.objects != nil {
			return u.objects[i].deltaOrdinals
		}
		return u.colls[i].deltaOrdinals
	}
	bound := int64(lastPopulated(from))
	for i, last := range shardMax {
		if int64(last)<<shift|int64(i) > int64(u.maxOrdinal) {
			return typeUpdate{}, corruptf("shard %d exceeds type max ordinal %d", i, u.maxOrdinal)
		}
		if added := ordinals(i).additions; len(added) > 0 {
			bound = max(bound, int64(added[len(added)-1])<<shift|int64(i))
		}
	}
	if int64(u.maxOrdinal) > bound {
		for i, last := range shardMax {
			last = min(last, int32((bound-int64(i))>>shift))
			shardMax[i] = last
			if u.objects != nil {
				u.objects[i].data.MaxOrdinal = last
			} else {
				u.colls[i].data.maxOrdinal = last
			}
		}
	}

	// The populated ordinals after the delta: removals cleared, then
	// additions set, as Java's populated-ordinal listener does.
	need := int(min(int64(u.maxOrdinal), bound)>>6) + 1
	pop := make([]uint64, max(len(from), need))
	copy(pop, from)
	for i := range shardMax {
		ords := ordinals(i)
		for _, o := range ords.removals {
			g := int64(o)<<shift | int64(i)
			if w := g >> 6; w < int64(len(pop)) {
				pop[w] &^= 1 << (g & 63)
			}
		}
		for _, o := range ords.additions {
			g := int64(o)<<shift | int64(i)
			pop[g>>6] |= 1 << (g & 63)
		}
	}
	if last := lastPopulated(pop); last > u.maxOrdinal {
		return typeUpdate{}, corruptf("kept ordinal %d exceeds max ordinal %d", last, u.maxOrdinal)
	}
	u.populated = trimPopulated(pop, u.maxOrdinal)
	if err := checkShardBounds(u.populated, shardMax); err != nil {
		return typeUpdate{}, err
	}
	return u, nil
}

// deltaFieldMap maps each field of a delta's schema to the position of the
// same field (same name and type) in the state's schema, or -1.
func deltaFieldMap(deltaSchema, stateSchema schema.Schema) []int {
	m := make([]int, len(deltaSchema.Fields))
	for i, f := range deltaSchema.Fields {
		m[i] = -1
		for j, g := range stateSchema.Fields {
			if g.Name == f.Name {
				if g.Type == f.Type {
					m[i] = j
				}
				break
			}
		}
	}
	return m
}

// records returns the number of records the type has after the delta, a
// measure of the work of applying it.
func (u *typeUpdate) records() int64 { return int64(u.maxOrdinal) + 1 }

// apply builds the new state of the type, rebuilding its shards through g.
// It cannot fail.
func (u *typeUpdate) apply(g *workGroup) TypeState {
	n := int(u.numShards)
	shards := g.sub()
	if u.objects != nil {
		from := u.from.Object
		old := from.Shards
		if len(old) != n {
			old = reshardObjects(from, n)
		}
		st := &ObjectState{
			Schema:     from.Schema,
			Shards:     make([]ObjectShard, n),
			ShardMask:  n - 1,
			ShardShift: shardShift(n),
			MaxOrdinal: u.maxOrdinal,
			Populated:  u.populated,
			lookup:     from.lookup,
		}
		for i := range st.Shards {
			shards.do(int64(u.objects[i].data.MaxOrdinal)+1, func() {
				st.Shards[i] = applyObjectDelta(&old[i], &u.objects[i])
			})
		}
		shards.wait()
		return TypeState{Schema: u.from.Schema, NumShards: u.numShards, Object: st}
	}
	cs := collStateOf(&u.from)
	if len(cs.shards) != n {
		cs.shards = reshardColls(cs.shards, n)
	}
	for i := range cs.shards {
		shards.do(int64(u.colls[i].data.maxOrdinal)+1, func() {
			cs.shards[i] = applyCollDelta(&cs.shards[i], &u.colls[i])
		})
	}
	shards.wait()
	cs.maxOrd, cs.populated = u.maxOrdinal, u.populated
	return cs.typeState(u.from.Schema)
}

// deltaEvents merges a shard's removals and additions into the ascending,
// distinct shard ordinals whose records are not copied from the old state.
func deltaEvents(d *deltaOrdinals) []int32 {
	out := make([]int32, 0, len(d.removals)+len(d.additions))
	r, a := d.removals, d.additions
	for len(r) > 0 || len(a) > 0 {
		switch {
		case len(a) == 0 || (len(r) > 0 && r[0] < a[0]):
			out, r = append(out, r[0]), r[1:]
		case len(r) == 0 || a[0] < r[0]:
			out, a = append(out, a[0]), a[1:]
		default:
			out, r, a = append(out, r[0]), r[1:], a[1:]
		}
	}
	return out
}
