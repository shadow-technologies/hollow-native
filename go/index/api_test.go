// SPDX-License-Identifier: Apache-2.0

package index

import (
	"bytes"
	"math"
	"math/rand"
	"slices"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func TestFixedArrayGetSetEveryWidth(t *testing.T) {
	rng := rand.New(rand.NewSource(1))
	for width := uint64(0); width <= 64; width++ {
		const n = 200
		a := newFixedArray(n, width)
		want := make([]uint64, n)
		for range 3 * n {
			i := uint64(rng.Intn(n))
			v := rng.Uint64() & widthMask(width)
			a.set(i, v)
			want[i] = v
		}
		c := a.clone()
		c.set(0, ^uint64(0))
		for i := range want {
			if got := a.get(uint64(i)); got != want[i] {
				t.Fatalf("width %d: get(%d) = %x, want %x", width, i, got, want[i])
			}
		}
	}
}

func TestUniqueGeometryNeverExceedsJavasTable(t *testing.T) {
	for _, n := range []int{0, 1, 2, 3, 10, 100, 1000, 20000, 22937, 22938, 40000, 45875, 45876, 100000, 1 << 20} {
		for _, maxOrdinal := range []int32{int32(n) - 1, int32(n) * 3 / 2, int32(n) * 4} {
			size, fp := uniqueGeometry(n, maxOrdinal)
			w := bitsFor(uint64(maxOrdinal) + 1)
			arr := newFixedArray(size, w+fp)
			ours := arr.heapBytes()
			java := int64(javaIndexTableSize(uint64(n))*w+63) / 64 * 8
			if size <= uint64(n) {
				t.Fatalf("n=%d: %d buckets leave none empty", n, size)
			}
			if load := float64(n) / float64(size); load > maxBuildLoad+0.001 && fp > 0 {
				t.Fatalf("n=%d: load %.3f with %d fingerprint bits", n, load, fp)
			}
			if n >= 1000 && ours > java {
				t.Fatalf("n=%d max=%d: %d bytes, Java's table %d", n, maxOrdinal, ours, java)
			}
		}
	}
}

func TestJavaIndexTableSize(t *testing.T) {
	for n, want := range map[uint64]uint64{0: 1, 1: 2, 2: 4, 3: 4, 4: 8, 7: 16, 20000: 32768, 40000: 65536, 45875: 65536, 45876: 131072} {
		if got := javaIndexTableSize(n); got != want {
			t.Errorf("javaIndexTableSize(%d) = %d, want %d", n, got, want)
		}
	}
}

func TestTypedLookupsAgreeWithFind(t *testing.T) {
	fx := newEdgeFixture(t)
	byID, err := NewUniqueKey(fx.engine, "Rec", "id")
	if err != nil {
		t.Fatal(err)
	}
	byI, _ := NewUniqueKey(fx.engine, "Rec", "i")
	byS, _ := NewUniqueKey(fx.engine, "Rec", "s")
	byName, _ := NewUniqueKey(fx.engine, "Rec", "name!")
	for _, id := range []int64{-1, 0, 1, 4, 99, math.MaxInt64, math.MinInt64} {
		o1, ok1 := byID.Find(id)
		o2, ok2 := byID.FindInt64(id)
		if o1 != o2 || ok1 != ok2 {
			t.Errorf("id %d: Find %d/%v, FindInt64 %d/%v", id, o1, ok1, o2, ok2)
		}
	}
	for _, i := range []int64{1, 0, math.MinInt32, math.MaxInt32 + 1, math.MinInt64} {
		o1, ok1 := byI.Find(i)
		o2, ok2 := byI.FindInt64(i)
		if o1 != o2 || ok1 != ok2 {
			t.Errorf("i %d: Find %d/%v, FindInt64 %d/%v", i, o1, ok1, o2, ok2)
		}
	}
	if o, ok := byName.FindInt64(int64(fx.strings["bob"])); !ok || o != fx.recs[1] {
		t.Errorf("name! FindInt64(bob) = %d/%v", o, ok)
	}
	for _, s := range []string{"a", "héllo", "", "zzz"} {
		o1, ok1 := byS.Find(s)
		o2, ok2 := byS.FindString(s)
		if o1 != o2 || ok1 != ok2 {
			t.Errorf("s %q: Find %d/%v, FindString %d/%v", s, o1, ok1, o2, ok2)
		}
	}
	// Typed lookups of the wrong kind find nothing.
	if _, ok := byS.FindInt64(1); ok {
		t.Error("FindInt64 on a STRING key found a record")
	}
	if _, ok := byID.FindString("1"); ok {
		t.Error("FindString on a LONG key found a record")
	}
	composite, _ := NewUniqueKey(fx.engine, "Rec", "i", "s")
	if _, ok := composite.FindInt64(1); ok {
		t.Error("FindInt64 on a two-field key found a record")
	}

	h, _ := NewHashIndex(fx.engine, "Rec", "", "i")
	for _, i := range []int64{1, 0, math.MinInt32, math.MaxInt32 + 1} {
		a := h.FindMatches(i).AppendTo(nil)
		b := h.FindMatchesInt64(i).AppendTo(nil)
		if !slices.Equal(a, b) {
			t.Errorf("i %d: FindMatches %v, FindMatchesInt64 %v", i, a, b)
		}
	}
	hs, _ := NewHashIndex(fx.engine, "Rec", "", "s")
	if m := hs.FindMatchesInt64(1); m.Len() != 0 {
		t.Error("FindMatchesInt64 on a STRING field matched")
	}
}

// TestEveryTypedLookupAgreesWithFind checks the typed single-field lookups
// of both index kinds against Find and FindMatches, for every scalar type,
// including the values whose equality is special (NaN, -0, empty bytes).
func TestEveryTypedLookupAgreesWithFind(t *testing.T) {
	fx := newEdgeFixture(t)
	nan := math.NaN()
	negZero := math.Copysign(0, -1)
	type lookup struct {
		value  any
		unique func(*UniqueKey) (int32, bool)
		hash   func(*HashIndex) HashMatches
	}
	b := func(v bool) lookup {
		return lookup{v, func(i *UniqueKey) (int32, bool) { return i.FindBool(v) }, func(h *HashIndex) HashMatches { return h.FindMatchesBool(v) }}
	}
	f := func(v float64) lookup {
		return lookup{v, func(i *UniqueKey) (int32, bool) { return i.FindFloat64(v) }, func(h *HashIndex) HashMatches { return h.FindMatchesFloat64(v) }}
	}
	by := func(v []byte) lookup {
		return lookup{v, func(i *UniqueKey) (int32, bool) { return i.FindBytes(v) }, func(h *HashIndex) HashMatches { return h.FindMatchesBytes(v) }}
	}
	s := func(v string) lookup {
		return lookup{v, func(i *UniqueKey) (int32, bool) { return i.FindString(v) }, func(h *HashIndex) HashMatches { return h.FindMatchesString(v) }}
	}
	n := func(v int64) lookup {
		return lookup{v, func(i *UniqueKey) (int32, bool) { return i.FindInt64(v) }, func(h *HashIndex) HashMatches { return h.FindMatchesInt64(v) }}
	}
	cases := map[string][]lookup{
		"b":  {b(true), b(false)},
		"f":  {f(1.5), f(0), f(negZero), f(nan), f(2.5)},
		"d":  {f(2.5), f(0), f(negZero), f(nan), f(1.5)},
		"by": {by([]byte{1}), by([]byte{}), by(nil), by([]byte{9})},
		"s":  {s("a"), s("héllo"), s(""), s("zzz")},
		"i":  {n(1), n(math.MinInt32), n(math.MaxInt32 + 1)},
	}
	for field, lookups := range cases {
		u, err := NewUniqueKey(fx.engine, "Rec", field)
		if err != nil {
			t.Fatal(err)
		}
		h, err := NewHashIndex(fx.engine, "Rec", "", field)
		if err != nil {
			t.Fatal(err)
		}
		for _, l := range lookups {
			o1, ok1 := u.Find(l.value)
			o2, ok2 := l.unique(u)
			if o1 != o2 || ok1 != ok2 {
				t.Errorf("%s %v: Find %d/%v, typed %d/%v", field, l.value, o1, ok1, o2, ok2)
			}
			m1 := h.FindMatches(l.value).AppendTo(nil)
			m2 := l.hash(h).AppendTo(nil)
			if !slices.Equal(m1, m2) {
				t.Errorf("%s %v: FindMatches %v, typed %v", field, l.value, m1, m2)
			}
		}
		// Every typed lookup of another kind finds nothing.
		for other, ls := range cases {
			if kindGroup(other) == kindGroup(field) {
				continue
			}
			for _, l := range ls {
				if _, ok := l.unique(u); ok {
					t.Errorf("%s: typed lookup of %s's kind (%v) found a record", field, other, l.value)
				}
				if l.hash(h).Len() != 0 {
					t.Errorf("%s: typed hash lookup of %s's kind (%v) matched", field, other, l.value)
				}
			}
		}
	}
	composite, _ := NewUniqueKey(fx.engine, "Rec", "b", "s")
	if _, ok := composite.FindBool(true); ok {
		t.Error("FindBool on a two-field key found a record")
	}
}

// kindGroup groups the edge fixture's fields by the typed lookup that
// accepts them.
func kindGroup(field string) string {
	if field == "f" || field == "d" {
		return "float"
	}
	return field
}

func TestLookupValueConversions(t *testing.T) {
	fx := newEdgeFixture(t)
	byI, _ := NewUniqueKey(fx.engine, "Rec", "i")
	for _, v := range []any{int32(7), int64(7), int(7), int16(7), int8(7), uint8(7), uint16(7), uint32(7), uint64(7), uint(7), uintptr(7)} {
		if o, ok := byI.Find(v); !ok || o != fx.recs[5] {
			t.Errorf("Find(%T 7) = %d/%v", v, o, ok)
		}
	}
	for _, v := range []any{"7", 7.0, float32(7), true, []byte{7}, uint64(math.MaxUint64), int64(math.MaxInt32 + 1)} {
		if _, ok := byI.Find(v); ok {
			t.Errorf("Find(%T %v) found a record", v, v)
		}
	}
	byF, _ := NewUniqueKey(fx.engine, "Rec", "f")
	if o, ok := byF.Find(1.5); !ok || o != fx.recs[0] {
		t.Errorf("FLOAT Find(float64 1.5) = %d/%v", o, ok)
	}
	byD, _ := NewUniqueKey(fx.engine, "Rec", "d")
	if o, ok := byD.Find(float32(2.5)); !ok || o != fx.recs[0] {
		t.Errorf("DOUBLE Find(float32 2.5) = %d/%v", o, ok)
	}
	// Wrong number of values.
	if _, ok := byI.Find(); ok {
		t.Error("Find() found a record")
	}
	if _, ok := byI.Find(int32(7), int32(7)); ok {
		t.Error("Find(7, 7) found a record")
	}
	h, _ := NewHashIndex(fx.engine, "Rec", "", "i")
	if m := h.FindMatches(int32(1), int32(2)); m.Len() != 0 {
		t.Error("FindMatches with too many values matched")
	}
	if got := h.Find(int32(404)); got != nil {
		t.Errorf("Find(404) = %v, want nil", got)
	}
	if got := h.FindOrdinals(int32(404)); got != nil {
		t.Errorf("FindOrdinals(404) = %v, want nil", got)
	}
}

func TestHashMatches(t *testing.T) {
	fx := newEdgeFixture(t)
	h, err := NewHashIndex(fx.engine, "Rec", "", "i")
	if err != nil {
		t.Fatal(err)
	}
	m := h.FindMatches(int32(1))
	want := []int32{fx.recs[0], fx.recs[1], fx.recs[6]}
	if m.Len() != len(want) {
		t.Fatalf("Len() = %d, want %d", m.Len(), len(want))
	}
	for i, o := range want {
		if m.At(i) != o {
			t.Errorf("At(%d) = %d, want %d", i, m.At(i), o)
		}
	}
	if m.At(-1) != -1 || m.At(3) != -1 {
		t.Error("At out of range did not return -1")
	}
	if got := slices.Collect(m.All()); !slices.Equal(got, want) {
		t.Errorf("All() = %v, want %v", got, want)
	}
	for o := range m.All() {
		if o != want[0] {
			t.Errorf("All() yielded %d first", o)
		}
		break
	}
	if got := m.AppendTo([]int32{99}); !slices.Equal(got, append([]int32{99}, want...)) {
		t.Errorf("AppendTo = %v", got)
	}
	var zero HashMatches
	if zero.Len() != 0 || zero.At(0) != -1 || len(slices.Collect(zero.All())) != 0 || zero.AppendTo(nil) != nil {
		t.Error("the zero HashMatches is not empty")
	}
}

func TestLookupsDoNotAllocate(t *testing.T) {
	fx := newEdgeFixture(t)
	byID, _ := NewUniqueKey(fx.engine, "Rec", "id")
	byS, _ := NewUniqueKey(fx.engine, "Rec", "s")
	composite, _ := NewUniqueKey(fx.engine, "Rec", "i", "s", "b", "l", "id")
	h, _ := NewHashIndex(fx.engine, "Rec", "", "tags.element.label.value")
	byB, _ := NewUniqueKey(fx.engine, "Rec", "b")
	byD, _ := NewUniqueKey(fx.engine, "Rec", "d")
	byBy, _ := NewUniqueKey(fx.engine, "Rec", "by")
	hb, _ := NewHashIndex(fx.engine, "Rec", "", "b")
	hd, _ := NewHashIndex(fx.engine, "Rec", "", "d")
	hby, _ := NewHashIndex(fx.engine, "Rec", "", "by")
	key := []byte{1}
	var sink int32
	for name, fn := range map[string]func(){
		"Find long":     func() { o, _ := byID.Find(int64(4)); sink += o },
		"Find miss":     func() { o, _ := byID.Find(int64(1234567)); sink += o },
		"Find string":   func() { o, _ := byS.Find("a"); sink += o },
		"Find 5 fields": func() { o, _ := composite.Find(int32(1), "a", true, int64(10), int64(0)); sink += o },
		"FindInt64":     func() { o, _ := byID.FindInt64(4); sink += o },
		"FindString":    func() { o, _ := byS.FindString("a"); sink += o },
		"FindMatches":   func() { sink += int32(h.FindMatches("alice").Len()) },
		"FindMatches.All": func() {
			for o := range h.FindMatches("alice").All() {
				sink += o
			}
		},
		"FindMatchesInt64": func() { sink += int32(h.FindMatchesInt64(1).Len()) },
		"FindBool":         func() { o, _ := byB.FindBool(true); sink += o },
		"FindFloat64":      func() { o, _ := byD.FindFloat64(2.5); sink += o },
		"FindBytes":        func() { o, _ := byBy.FindBytes(key); sink += o },
		"FindMatchesString": func() {
			sink += int32(h.FindMatchesString("alice").Len())
		},
		"FindMatchesBool":    func() { sink += int32(hb.FindMatchesBool(true).Len()) },
		"FindMatchesFloat64": func() { sink += int32(hd.FindMatchesFloat64(2.5).Len()) },
		"FindMatchesBytes":   func() { sink += int32(hby.FindMatchesBytes(key).Len()) },
	} {
		if n := testing.AllocsPerRun(100, fn); n != 0 {
			t.Errorf("%s allocates %v times", name, n)
		}
	}
	_ = sink
}

func TestKeysWithMoreThanFourFields(t *testing.T) {
	fx := newEdgeFixture(t)
	fields := []string{"i", "s", "b", "l", "id", "f"}
	u, err := NewUniqueKey(fx.engine, "Rec", fields...)
	if err != nil {
		t.Fatal(err)
	}
	if o, ok := u.Find(int32(1), "a", true, int64(10), int64(0), float32(1.5)); !ok || o != fx.recs[0] {
		t.Errorf("Find(6 fields) = %d/%v", o, ok)
	}
	if _, ok := u.Find(int32(1), "a", true, int64(10), int64(0), float32(2.5)); ok {
		t.Error("Find with a wrong sixth field matched")
	}
	h, _ := NewHashIndex(fx.engine, "Rec", "", fields...)
	if got := h.FindOrdinals(int32(1), "a", true, int64(10), int64(0), float32(1.5)); !slices.Equal(got, []int32{fx.recs[0]}) {
		t.Errorf("hash FindOrdinals(6 fields) = %v", got)
	}
}

func TestEmptyTypesAndMissingTypes(t *testing.T) {
	fx := newEdgeFixture(t)
	u, err := NewUniqueKey(fx.engine, "Empty", "x")
	if err != nil {
		t.Fatal(err)
	}
	if _, ok := u.Find(int32(0)); ok || u.ContainsDuplicates() {
		t.Error("an empty type's index found a record or duplicates")
	}
	if _, ok := u.RecordKey(0); ok {
		t.Error("RecordKey(0) of an empty type")
	}
	h, err := NewHashIndex(fx.engine, "Empty", "", "x")
	if err != nil {
		t.Fatal(err)
	}
	if h.FindMatches(int32(0)).Len() != 0 {
		t.Error("an empty type's hash index matched")
	}
	pk, err := NewPrimaryKey(fx.engine, "Empty")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := pk.Require(int32(1)); err == nil {
		t.Error("Require on an empty type succeeded")
	}
	for _, typ := range []string{"Nope", "ListOfTag"} {
		if _, err := NewUniqueKey(fx.engine, typ, "x"); err == nil {
			t.Errorf("NewUniqueKey(%s) succeeded", typ)
		}
		if _, err := NewHashIndex(fx.engine, typ, "", "x"); err == nil {
			t.Errorf("NewHashIndex(%s) succeeded", typ)
		}
		if _, err := NewPrimaryKey(fx.engine, typ); err == nil {
			t.Errorf("NewPrimaryKey(%s) succeeded", typ)
		}
	}
	if _, err := NewUniqueKey(fx.engine, "Rec"); err == nil {
		t.Error("NewUniqueKey without fields succeeded")
	}
	if _, err := NewHashIndex(fx.engine, "Rec", ""); err == nil {
		t.Error("NewHashIndex without match fields succeeded")
	}
	if _, err := NewUniqueKey(fx.engine, "Rec", "!"); err == nil {
		t.Error(`NewUniqueKey("!") succeeded`)
	}
}

// A filtered state: a key whose referenced type is filtered out cannot be
// bound (Java logs the index as uninitialized).
func TestIndexOverFilteredState(t *testing.T) {
	fx := newEdgeFixture(t)
	types := []string{}
	for _, typ := range fx.engine.Types {
		if typ.Schema.Name != "String" {
			types = append(types, typ.Schema.Name)
		}
	}
	engine, err := read.ReadSnapshotWithFilter(bytes.NewReader(fx.blob), read.IncludeTypes(types...))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := NewUniqueKey(engine, "Holder", "name"); err == nil {
		t.Error("an index through a filtered-out type was built")
	}
	if u, err := NewUniqueKey(engine, "Holder", "box"); err != nil {
		t.Errorf("an index not touching the filtered type failed: %v", err)
	} else if _, ok := u.Find(int32(2)); !ok {
		t.Error("Find(2) on Holder.box failed")
	}
}

func TestShardedTypes(t *testing.T) {
	w := write.New()
	s := mustSchema(schema.Object("Item", []schema.Field{{Name: "id", Type: schema.Long}, {Name: "group", Type: schema.Int}}, "id"))
	if err := w.AddTypeWithShards(s, 4); err != nil {
		t.Fatal(err)
	}
	ords := map[int64]int32{}
	for id := range int64(1000) {
		o, err := w.Add("Item", write.Record{"id": id, "group": int32(id % 13)})
		if err != nil {
			t.Fatal(err)
		}
		ords[id] = o
	}
	var buf bytes.Buffer
	if err := w.WriteSnapshot(&buf); err != nil {
		t.Fatal(err)
	}
	engine, err := read.ReadSnapshot(bytes.NewReader(buf.Bytes()))
	if err != nil {
		t.Fatal(err)
	}
	if typ, _ := engine.Type("Item"); typ.NumShards != 4 {
		t.Fatalf("%d shards, want 4", typ.NumShards)
	}
	u, err := NewUniqueKey(engine, "Item", "id")
	if err != nil {
		t.Fatal(err)
	}
	h, err := NewHashIndex(engine, "Item", "", "group")
	if err != nil {
		t.Fatal(err)
	}
	for id, want := range ords {
		if o, ok := u.Find(id); !ok || o != want {
			t.Fatalf("Find(%d) = %d/%v, want %d", id, o, ok, want)
		}
	}
	for g := range int32(13) {
		var want []int32
		for id, o := range ords {
			if int32(id%13) == g {
				want = append(want, o)
			}
		}
		slices.Sort(want)
		if got := h.FindOrdinals(g); !slices.Equal(got, want) {
			t.Fatalf("FindOrdinals(%d) = %v, want %v", g, got, want)
		}
	}
}
