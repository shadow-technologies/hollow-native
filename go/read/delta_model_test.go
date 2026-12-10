// SPDX-License-Identifier: Apache-2.0

package read

import (
	"bytes"
	"fmt"
	"math/bits"
	"math/rand/v2"
	"slices"
	"testing"
)

// These tests drive delta application and resharding with random shards
// against a plain model of the records, covering what the parity suite's
// Java-produced data may not: width changes (Java's slow path), widening of
// too-narrow pointers, fields a delta does not carry, shrinking and growing
// states and ordinal reuse.

// tValue is a model field value.
type tValue struct {
	null  bool
	raw   uint64 // fixed-length fields
	bytes []byte // variable-length fields
}

type tRecord []tValue // nil: unpopulated ordinal

// encodeObject builds a shard holding recs with the given widths. isVar marks
// variable-length fields; their widths are raised to fit the data.
func encodeObject(isVar []bool, widths []uint64, recs []tRecord) ObjectShard {
	nf := len(isVar)
	totals := make([]uint64, nf)
	for _, r := range recs {
		for f, v := range r {
			if isVar[f] && !v.null {
				totals[f] += uint64(len(v.bytes))
			}
		}
	}
	layout := make([]fieldLayout, nf)
	var offset uint64
	for f := range layout {
		w := widths[f]
		if isVar[f] {
			w = max(w, uint64(bits.Len64(totals[f]))+1)
		}
		layout[f] = makeFieldLayout(isVar[f], offset, w)
		offset += w
	}
	varData := make([][]byte, nf)
	fixed := newPackedArray(offset * uint64(len(recs)))
	for o, r := range recs {
		for f := range layout {
			l := &layout[f]
			at := uint64(o)*offset + l.offset
			switch {
			case l.isVar && (r == nil || r[f].null):
				fixed.set(at, l.bits, l.nullBit|uint64(len(varData[f])))
			case l.isVar:
				varData[f] = append(varData[f], r[f].bytes...)
				fixed.set(at, l.bits, uint64(len(varData[f])))
			case r == nil:
			case r[f].null:
				fixed.set(at, l.bits, l.mask)
			default:
				fixed.set(at, l.bits, r[f].raw)
			}
		}
	}
	return shardFromLayout(int32(len(recs)-1), layout, offset, fixed, varData)
}

// readRecord reads ordinal o of a one-shard state back into the model.
func readRecord(st *ObjectState, isVar []bool, o int32) tRecord {
	r := make(tRecord, len(isVar))
	for f := range r {
		if isVar[f] {
			b, ok := st.varValue(o, f)
			r[f] = tValue{null: !ok, bytes: b}
		} else {
			v, ok := st.fixedValue(o, f)
			r[f] = tValue{null: !ok, raw: v}
		}
	}
	return r
}

func recordsEqual(a, b tRecord) bool {
	for f := range a {
		if a[f].null != b[f].null || (!a[f].null && (a[f].raw != b[f].raw || !bytes.Equal(a[f].bytes, b[f].bytes))) {
			return false
		}
	}
	return true
}

func randomRecord(rng *rand.Rand, isVar []bool, valueBits []uint64) tRecord {
	r := make(tRecord, len(isVar))
	for f := range r {
		switch {
		case rng.IntN(6) == 0:
			r[f].null = true
		case isVar[f]:
			r[f].bytes = []byte(fmt.Sprint(rng.IntN(1 << rng.IntN(20))))
		default:
			// Stay below all-ones, which would read as null.
			r[f].raw = rng.Uint64N(widthMask(valueBits[f]))
		}
	}
	return r
}

// objectDeltaCase is a random object shard, a random delta against it and
// the records expected afterwards.
type objectDeltaCase struct {
	isVar   []bool
	from    ObjectShard
	fromPop []uint64
	delta   objectDelta
	want    []tRecord // by ordinal, nil when unpopulated
	wantPop []uint64
}

func randomObjectDeltaCase(rng *rand.Rand) objectDeltaCase {
	nf := 1 + rng.IntN(5)
	isVar := make([]bool, nf)
	valueBits := make([]uint64, nf)
	fromWidths := make([]uint64, nf)
	deltaWidths := make([]uint64, nf)
	sameWidths := rng.IntN(2) == 0
	for f := range isVar {
		isVar[f] = rng.IntN(3) == 0
		valueBits[f] = 1 + uint64(rng.IntN(62))
		fromWidths[f] = valueBits[f] + uint64(rng.IntN(2))
		deltaWidths[f] = fromWidths[f]
		if !sameWidths {
			deltaWidths[f] = valueBits[f] + uint64(rng.IntN(2))
		}
		if isVar[f] {
			fromWidths[f], deltaWidths[f] = 1, uint64(rng.IntN(3)) // raised to fit, or widened on apply
			if sameWidths {
				deltaWidths[f] = 0
			}
		}
	}

	fromMax := int32(rng.IntN(70)) - 1
	from := make([]tRecord, fromMax+1)
	for o := range from {
		if rng.IntN(4) != 0 {
			from[o] = randomRecord(rng, isVar, valueBits)
		}
	}
	toMax := max(-1, fromMax+int32(rng.IntN(30))-15)
	want := make([]tRecord, toMax+1)
	var removals, additions []int32
	var added []tRecord
	for o := int32(0); o <= max(fromMax, toMax); o++ {
		populated := o <= fromMax && from[o] != nil
		if populated && (o > toMax || rng.IntN(5) == 0) {
			removals = append(removals, o)
			populated = false
		}
		if o <= toMax && !populated && rng.IntN(3) == 0 {
			r := randomRecord(rng, isVar, valueBits)
			additions, added = append(additions, o), append(added, r)
			want[o] = r
		} else if populated {
			want[o] = from[o]
		}
	}
	fromShard := encodeObject(isVar, fromWidths, from)
	deltaShard := encodeObject(isVar, deltaWidths, added)
	deltaShard.MaxOrdinal = toMax
	for f := range deltaShard.fields {
		if rng.IntN(8) == 0 {
			deltaShard.fields[f].present = false
			for _, r := range added {
				r[f] = tValue{null: true}
			}
		}
	}
	tc := objectDeltaCase{
		isVar:   isVar,
		from:    fromShard,
		fromPop: popOf(from),
		delta:   objectDelta{deltaOrdinals: deltaOrdinals{removals: removals, additions: additions}, data: deltaShard},
		want:    want,
		wantPop: popOf(want),
	}
	return tc
}

func popOf[T any](recs []T) []uint64 {
	pop := make([]uint64, (len(recs)+63)/64)
	for o, r := range recs {
		if !isNilRecord(r) {
			pop[o/64] |= 1 << (o % 64)
		}
	}
	return pop
}

func isNilRecord(r any) bool {
	switch v := r.(type) {
	case tRecord:
		return v == nil
	case *tColl:
		return v == nil
	}
	return false
}

func TestApplyObjectDeltaMatchesModel(t *testing.T) {
	rng := rand.New(rand.NewPCG(7, 11))
	for i := 0; i < 3000; i++ {
		tc := randomObjectDeltaCase(rng)
		out := applyObjectDelta(&tc.from, &tc.delta)
		if err := validateVarFields(&out, out.MaxOrdinal+1); err != nil {
			t.Fatalf("case %d: result is inconsistent: %v", i, err)
		}
		if got := uint64(out.MaxOrdinal+1) * out.BitsPerRecord; got > out.Fixed.bitLen() {
			t.Fatalf("case %d: fixed data too small", i)
		}
		st := &ObjectState{Shards: []ObjectShard{out}, MaxOrdinal: out.MaxOrdinal, Populated: tc.wantPop}
		for o, want := range tc.want {
			if want == nil {
				continue
			}
			if got := readRecord(st, tc.isVar, int32(o)); !recordsEqual(got, want) {
				t.Fatalf("case %d: ordinal %d = %+v, want %+v", i, o, got, want)
			}
		}
	}
}

func TestReshardObjectsMatchesModel(t *testing.T) {
	rng := rand.New(rand.NewPCG(3, 5))
	for i := 0; i < 300; i++ {
		nf := 1 + rng.IntN(4)
		isVar := make([]bool, nf)
		valueBits := make([]uint64, nf)
		for f := range isVar {
			isVar[f] = rng.IntN(2) == 0
			valueBits[f] = 1 + uint64(rng.IntN(40))
		}
		oldN := 1 << rng.IntN(4)
		newN := 1 << rng.IntN(4)
		recs := make([]tRecord, rng.IntN(100))
		for o := range recs {
			if rng.IntN(4) != 0 {
				recs[o] = randomRecord(rng, isVar, valueBits)
			}
		}
		st := shardedObjectState(isVar, valueBits, recs, oldN, rng)
		resharded := &ObjectState{
			Shards:     reshardObjects(st, newN),
			ShardMask:  newN - 1,
			ShardShift: shardShift(newN),
			MaxOrdinal: st.MaxOrdinal,
			Populated:  st.Populated,
		}
		for s := range resharded.Shards {
			sh := &resharded.Shards[s]
			if err := validateVarFields(sh, sh.MaxOrdinal+1); err != nil {
				t.Fatalf("case %d: shard %d inconsistent: %v", i, s, err)
			}
		}
		for o, want := range recs {
			if want == nil {
				continue
			}
			if got := readRecord(resharded, isVar, int32(o)); !recordsEqual(got, want) {
				t.Fatalf("case %d (%d -> %d shards): ordinal %d = %+v, want %+v", i, oldN, newN, o, got, want)
			}
		}
	}
}

// shardedObjectState spreads recs over n shards with per-shard widths.
func shardedObjectState(isVar []bool, valueBits []uint64, recs []tRecord, n int, rng *rand.Rand) *ObjectState {
	st := &ObjectState{Shards: make([]ObjectShard, n), ShardMask: n - 1, ShardShift: shardShift(n), MaxOrdinal: int32(len(recs) - 1), Populated: popOf(recs)}
	for s := range st.Shards {
		var local []tRecord
		for o := s; o < len(recs); o += n {
			local = append(local, recs[o])
		}
		widths := make([]uint64, len(isVar))
		for f := range widths {
			widths[f] = valueBits[f] + uint64(rng.IntN(3))
		}
		st.Shards[s] = encodeObject(isVar, widths, local)
	}
	return st
}

// tColl is a model list, set or map record: its units (with empty buckets
// marked) and stored size.
type tColl struct {
	units []tUnit
	size  uint64
}

type tUnit struct {
	empty      bool
	key, value uint64
}

// encodeColl builds a collection shard; empty buckets get the all-ones key.
func encodeColl(proto collShard, recs []*tColl) collShard {
	c := proto
	c.maxOrdinal = int32(len(recs) - 1)
	var total uint64
	for _, r := range recs {
		if r != nil {
			total += uint64(len(r.units))
		}
	}
	c.ptrBits = max(c.ptrBits, uint64(bits.Len64(total)))
	c.totalUnits = int64(total)
	c.headers = newPackedArray(c.headerBits() * uint64(len(recs)))
	c.units = newPackedArray(c.unitBits * total)
	var w uint64
	for o, r := range recs {
		if r != nil {
			for _, u := range r.units {
				c.units.set(w*c.unitBits, c.unitBits, encodeUnit(&c, u))
				w++
			}
			c.headers.set(uint64(o)*c.headerBits()+c.ptrBits, c.sizeBits, r.size)
		}
		c.headers.set(uint64(o)*c.headerBits(), c.ptrBits, w)
	}
	return c
}

func encodeUnit(c *collShard, u tUnit) uint64 {
	if c.keyBits == 0 {
		return u.key
	}
	key := u.key
	if u.empty {
		key = widthMask(c.keyBits)
	}
	return key | u.value<<c.keyBits
}

func decodeColl(c *collShard, o int32) *tColl {
	r := &tColl{size: c.size(o)}
	for i := c.start(o); i < c.end(o); i++ {
		v := c.units.get(i*c.unitBits, widthMask(c.unitBits))
		u := tUnit{key: v & widthMask(c.keyBits), value: v >> c.keyBits}
		if c.keyBits == 0 {
			u = tUnit{key: v}
		} else if u.key == widthMask(c.keyBits) {
			u = tUnit{empty: true, value: u.value}
		}
		r.units = append(r.units, u)
	}
	return r
}

func collsEqual(a, b *tColl, sizeBits uint64) bool {
	return a.size&widthMask(sizeBits) == b.size&widthMask(sizeBits) && slices.Equal(a.units, b.units)
}

// randomCollProto returns widths for a list (0), set (1) or map (2) shard.
func randomCollProto(rng *rand.Rand, kind int, keyBits, valueBits uint64) collShard {
	switch kind {
	case 0:
		return collShard{unitBits: keyBits}
	case 1:
		return collShard{sizeBits: 1 + uint64(rng.IntN(5)), unitBits: keyBits, keyBits: keyBits}
	default:
		return collShard{sizeBits: 1 + uint64(rng.IntN(5)), unitBits: keyBits + valueBits, keyBits: keyBits}
	}
}

func randomColl(rng *rand.Rand, kind int, keyBits, valueBits uint64) *tColl {
	r := &tColl{size: uint64(rng.IntN(8))}
	for n := rng.IntN(6); n > 0; n-- {
		u := tUnit{key: rng.Uint64N(widthMask(keyBits))}
		if kind == 2 {
			u.value = rng.Uint64N(widthMask(valueBits) + 1)
		}
		if kind != 0 && rng.IntN(3) == 0 {
			u = tUnit{empty: true}
			if kind == 2 {
				u.value = rng.Uint64N(widthMask(valueBits) + 1)
			}
		}
		r.units = append(r.units, u)
	}
	return r
}

func TestApplyCollDeltaMatchesModel(t *testing.T) {
	rng := rand.New(rand.NewPCG(13, 17))
	for i := 0; i < 3000; i++ {
		kind := rng.IntN(3)
		keyBits, valueBits := 1+uint64(rng.IntN(20)), 1+uint64(rng.IntN(20))
		fromProto := randomCollProto(rng, kind, keyBits+uint64(rng.IntN(2)), valueBits+uint64(rng.IntN(2)))
		deltaProto := fromProto
		if rng.IntN(2) == 0 {
			deltaProto = randomCollProto(rng, kind, keyBits+uint64(rng.IntN(2)), valueBits+uint64(rng.IntN(2)))
			deltaProto.sizeBits = max(deltaProto.sizeBits, fromProto.sizeBits)
		}
		fromMax := int32(rng.IntN(70)) - 1
		from := make([]*tColl, fromMax+1)
		for o := range from {
			if rng.IntN(4) != 0 {
				from[o] = randomColl(rng, kind, keyBits, valueBits)
			}
		}
		toMax := max(-1, fromMax+int32(rng.IntN(30))-15)
		want := make([]*tColl, toMax+1)
		var removals, additions []int32
		var added []*tColl
		for o := int32(0); o <= max(fromMax, toMax); o++ {
			populated := o <= fromMax && from[o] != nil
			if populated && (o > toMax || rng.IntN(5) == 0) {
				removals = append(removals, o)
				populated = false
			}
			if o <= toMax && !populated && rng.IntN(3) == 0 {
				r := randomColl(rng, kind, keyBits, valueBits)
				additions, added = append(additions, o), append(added, r)
				want[o] = r
			} else if populated {
				want[o] = from[o]
			}
		}
		fromShard := encodeColl(fromProto, from)
		deltaShard := encodeColl(deltaProto, added)
		deltaShard.maxOrdinal = toMax
		d := collDelta{deltaOrdinals: deltaOrdinals{removals: removals, additions: additions}, data: deltaShard}
		out := applyCollDelta(&fromShard, &d)
		if out.maxOrdinal != toMax {
			t.Fatalf("case %d: max ordinal %d, want %d", i, out.maxOrdinal, toMax)
		}
		for o, w := range want {
			if w == nil {
				continue
			}
			if got := decodeColl(&out, int32(o)); !collsEqual(got, w, min(fromProto.sizeBits, out.sizeBits)) {
				t.Fatalf("case %d (kind %d): ordinal %d = %+v, want %+v", i, kind, o, got, w)
			}
		}
	}
}

func TestReshardCollsMatchesModel(t *testing.T) {
	rng := rand.New(rand.NewPCG(19, 23))
	for i := 0; i < 300; i++ {
		kind := rng.IntN(3)
		keyBits, valueBits := 1+uint64(rng.IntN(20)), 1+uint64(rng.IntN(20))
		recs := make([]*tColl, rng.IntN(100))
		for o := range recs {
			if rng.IntN(4) != 0 {
				recs[o] = randomColl(rng, kind, keyBits, valueBits)
			}
		}
		oldN, newN := 1<<rng.IntN(4), 1<<rng.IntN(4)
		old := make([]collShard, oldN)
		sizeBits := uint64(3)
		for s := range old {
			var local []*tColl
			for o := s; o < len(recs); o += oldN {
				local = append(local, recs[o])
			}
			proto := randomCollProto(rng, kind, keyBits+uint64(rng.IntN(3)), valueBits+uint64(rng.IntN(3)))
			proto.sizeBits = sizeBits
			old[s] = encodeColl(proto, local)
		}
		resharded := reshardColls(old, newN)
		for o, w := range recs {
			if w == nil {
				continue
			}
			sh := &resharded[o&(newN-1)]
			if got := decodeColl(sh, int32(o>>shardShift(newN))); !collsEqual(got, w, sizeBits) {
				t.Fatalf("case %d (%d -> %d shards, kind %d): ordinal %d = %+v, want %+v", i, oldN, newN, kind, o, got, w)
			}
		}
	}
}
