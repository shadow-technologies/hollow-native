// SPDX-License-Identifier: Apache-2.0

package read_test

import (
	"bytes"
	"fmt"
	"math"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// The hash-key lookup tests cover what the parity suite's probes (integral
// and string keys) do not: every key field type, composite keys, keys
// reached through references, reference keys ("!"), null key fields, types
// without a hash key, filtered key types, deltas, and allocations.

const findSchemas = `
Rec { int i; long l; boolean b; float f; double d; bytes y; string s; Inner inner; String name; }
Inner { int x; }
String { string value; }
SetI Set<Rec> @HashKey(i);
SetL Set<Rec> @HashKey(l);
SetB Set<Rec> @HashKey(b);
SetF Set<Rec> @HashKey(f);
SetD Set<Rec> @HashKey(d);
SetY Set<Rec> @HashKey(y);
SetS Set<Rec> @HashKey(s);
SetName Set<Rec> @HashKey(name);
SetInner Set<Rec> @HashKey(inner.x);
SetComp Set<Rec> @HashKey(i, s, d);
SetPlain Set<Rec>;
MapS Map<Rec, Inner> @HashKey(s);
MapComp Map<Rec, Inner> @HashKey(l, b);
MapPlain Map<Rec, Inner>;
`

// findRec is the data of one Rec record; a nil pointer is a null field.
type findRec struct {
	i     *int32
	l     *int64
	b     *bool
	f     *float32
	d     *float64
	y     []byte
	s     *string
	inner *int32 // Inner.x; nil: null reference
	name  *string
}

func ptr[T any](v T) *T { return &v }

// findRecs returns n records with distinct int, long, float, double, bytes
// and string values; null fields come after them.
func findRecs(n int) []findRec {
	recs := make([]findRec, n)
	for k := range recs {
		recs[k] = findRec{
			i:     ptr(int32(k*7 - 50)),
			l:     ptr(int64(k)<<40 - 3),
			b:     ptr(k%2 == 0),
			f:     ptr(float32(k) * 1.5),
			d:     ptr(float64(k)*-2.25 + 0.5),
			y:     []byte{byte(k), byte(k >> 8), 0xfe},
			s:     ptr(fmt.Sprintf("s-%d é\U0001F600", k)),
			inner: ptr(int32(k * 3)),
			name:  ptr(fmt.Sprintf("name %d", k)),
		}
	}
	return recs
}

// findFixture is a snapshot holding one record of every set and map type,
// each holding every Rec.
type findFixture struct {
	recs   []findRec
	engine read.Engine
	rec    []int32 // the ordinal of recs[k]
	inner  []int32 // the ordinal of recs[k]'s Inner, or -1
}

func writeFindState(t testing.TB, e *write.Engine, recs []findRec) {
	t.Helper()
	var refs []write.Ref
	var entries []write.MapEntry
	for _, r := range recs {
		rec := write.Record{"y": r.y}
		set := func(name string, v any, null bool) {
			if !null {
				rec[name] = v
			}
		}
		set("i", deref(r.i), r.i == nil)
		set("l", deref(r.l), r.l == nil)
		set("b", deref(r.b), r.b == nil)
		set("f", deref(r.f), r.f == nil)
		set("d", deref(r.d), r.d == nil)
		set("s", deref(r.s), r.s == nil)
		var innerRef int32 = -1
		if r.inner != nil {
			o, err := e.Add("Inner", write.Record{"x": *r.inner})
			if err != nil {
				t.Fatal(err)
			}
			rec["inner"] = write.Ref(o)
			innerRef = o
		}
		if r.name != nil {
			o, err := e.AddString(*r.name)
			if err != nil {
				t.Fatal(err)
			}
			rec["name"] = write.Ref(o)
		}
		o, err := e.Add("Rec", rec)
		if err != nil {
			t.Fatal(err)
		}
		refs = append(refs, write.Ref(o))
		if innerRef < 0 {
			innerRef, err = e.Add("Inner", write.Record{"x": int32(-1)})
			if err != nil {
				t.Fatal(err)
			}
		}
		entries = append(entries, write.MapEntry{Key: write.Ref(o), Value: write.Ref(innerRef)})
	}
	for _, name := range []string{"SetI", "SetL", "SetB", "SetF", "SetD", "SetY", "SetS", "SetName", "SetInner", "SetRef", "SetComp", "SetPlain"} {
		if _, err := e.AddSet(name, append([]write.Ref(nil), refs...)); err != nil {
			t.Fatal(err)
		}
	}
	for _, name := range []string{"MapS", "MapComp", "MapPlain"} {
		if _, err := e.AddMap(name, append([]write.MapEntry(nil), entries...)); err != nil {
			t.Fatal(err)
		}
	}
}

func deref[T any](p *T) any {
	if p == nil {
		return nil
	}
	return *p
}

func newFindWriter(t testing.TB) *write.Engine {
	t.Helper()
	schemas, err := schema.ParseAll(findSchemas)
	if err != nil {
		t.Fatal(err)
	}
	// The schema language has no syntax for a path ending in "!".
	schemas = append(schemas, schema.Schema{Kind: schema.SetKind, Name: "SetRef", Element: "Rec", HashKey: []string{"inner!"}})
	e := write.New()
	for _, s := range schemas {
		if err := e.AddType(s); err != nil {
			t.Fatal(err)
		}
	}
	return e
}

func snapshotOf(t testing.TB, e *write.Engine, filter *read.Filter) read.Engine {
	t.Helper()
	var b bytes.Buffer
	if err := e.WriteSnapshot(&b); err != nil {
		t.Fatal(err)
	}
	var engine read.Engine
	var err error
	if filter != nil {
		engine, err = read.ReadSnapshotWithFilter(&b, *filter)
	} else {
		engine, err = read.ReadSnapshot(&b)
	}
	if err != nil {
		t.Fatal(err)
	}
	return engine
}

func buildFindFixture(t testing.TB, recs []findRec, filter *read.Filter) *findFixture {
	t.Helper()
	e := newFindWriter(t)
	writeFindState(t, e, recs)
	f := &findFixture{recs: recs, engine: snapshotOf(t, e, filter)}
	f.locate(t)
	return f
}

// locate finds the ordinal of each record by its long field (unique and
// non-null in the fixtures that use it) or, failing that, its position.
func (f *findFixture) locate(t testing.TB) {
	rec, _ := f.engine.Type("Rec")
	byL := map[int64]int32{}
	for o := range rec.Object.Ordinals() {
		if l, ok := rec.Object.ReadLong(o, "l"); ok {
			byL[l] = o
		}
	}
	f.rec = make([]int32, len(f.recs))
	f.inner = make([]int32, len(f.recs))
	for k, r := range f.recs {
		o, ok := byL[*r.l]
		if !ok {
			t.Fatalf("record %d not found", k)
		}
		f.rec[k] = o
		f.inner[k] = -1
		if r.inner != nil {
			f.inner[k], _ = rec.Object.ReadOrdinal(o, "inner")
		}
	}
}

func (f *findFixture) set(t testing.TB, name string) (*read.SetState, int32) {
	t.Helper()
	typ, ok := f.engine.Type(name)
	if !ok || typ.Set == nil {
		t.Fatalf("no set type %s", name)
	}
	return typ.Set, 0
}

func (f *findFixture) mapState(t testing.TB, name string) (*read.MapState, int32) {
	t.Helper()
	typ, ok := f.engine.Type(name)
	if !ok || typ.Map == nil {
		t.Fatalf("no map type %s", name)
	}
	return typ.Map, 0
}

func TestFindElementEveryKeyType(t *testing.T) {
	f := buildFindFixture(t, findRecs(70), nil)
	keys := map[string]func(r findRec, inner int32) []any{
		"SetI":     func(r findRec, _ int32) []any { return []any{*r.i} },
		"SetL":     func(r findRec, _ int32) []any { return []any{*r.l} },
		"SetF":     func(r findRec, _ int32) []any { return []any{*r.f} },
		"SetD":     func(r findRec, _ int32) []any { return []any{*r.d} },
		"SetY":     func(r findRec, _ int32) []any { return []any{r.y} },
		"SetS":     func(r findRec, _ int32) []any { return []any{*r.s} },
		"SetName":  func(r findRec, _ int32) []any { return []any{*r.name} },
		"SetInner": func(r findRec, _ int32) []any { return []any{*r.inner} },
		"SetRef":   func(_ findRec, inner int32) []any { return []any{inner} },
		"SetComp":  func(r findRec, _ int32) []any { return []any{*r.i, *r.s, *r.d} },
	}
	for name, key := range keys {
		s, o := f.set(t, name)
		if s.HashKey() == nil {
			t.Fatalf("%s: no hash key", name)
		}
		for k, r := range f.recs {
			values := key(r, f.inner[k])
			got, ok := s.FindElement(o, values...)
			if !ok || got != f.rec[k] {
				t.Errorf("%s.FindElement(%v) = %d, %t; want %d", name, values, got, ok, f.rec[k])
			}
			if !s.HashKey().Matches(f.rec[k], values...) {
				t.Errorf("%s: HashKey.Matches(%d, %v) = false", name, f.rec[k], values)
			}
			if !s.Contains(o, f.rec[k]) {
				t.Errorf("%s.Contains(%d) = false", name, f.rec[k])
			}
		}
	}
	// A boolean key: the first element in probe order with that value.
	s, o := f.set(t, "SetB")
	for _, b := range []bool{true, false} {
		got, ok := s.FindElement(o, b)
		rec, _ := f.engine.Type("Rec")
		if v, _ := rec.Object.ReadBool(got, "b"); !ok || v != b {
			t.Errorf("SetB.FindElement(%t) = %d, %t", b, got, ok)
		}
	}
}

func TestFindElementMisses(t *testing.T) {
	f := buildFindFixture(t, findRecs(20), nil)
	r := f.recs[3]
	for _, c := range []struct {
		set    string
		values []any
	}{
		{"SetI", []any{int32(123456)}},            // absent
		{"SetI", []any{nil}},                      // nil (Java throws)
		{"SetI", []any{"x"}},                      // wrong type
		{"SetI", []any{int64(math.MaxInt32) + 1}}, // out of range
		{"SetI", []any{*r.i, *r.i}},               // too many values
		{"SetI", nil},                             // too few
		{"SetF", []any{float32(math.NaN())}},      // NaN equals nothing
		{"SetY", []any{[]byte(nil)}},
		{"SetS", []any{"s-3"}},
		{"SetComp", []any{*r.i, *r.s, *r.d + 1}},
		{"SetComp", []any{*r.i, *r.s}},
		{"SetPlain", []any{*r.i}}, // no hash key
	} {
		s, o := f.set(t, c.set)
		if got, ok := s.FindElement(o, c.values...); ok {
			t.Errorf("%s.FindElement(%v) = %d, want none", c.set, c.values, got)
		}
	}
	s, _ := f.set(t, "SetI")
	if _, ok := s.FindElement(99, *r.i); ok {
		t.Error("found an element in an unpopulated set ordinal")
	}
	if _, ok := s.FindElement(-1, *r.i); ok {
		t.Error("found an element at ordinal -1")
	}
	if plain, _ := f.set(t, "SetPlain"); plain.HashKey() != nil {
		t.Error("a set without a hash key has one")
	}
}

func TestFindElementConvertsValues(t *testing.T) {
	f := buildFindFixture(t, findRecs(10), nil)
	r, want := f.recs[4], f.rec[4]
	for _, c := range []struct {
		set   string
		value any
	}{
		{"SetI", int(*r.i)}, {"SetI", int64(*r.i)}, {"SetI", int16(*r.i)},
		{"SetL", *r.l}, {"SetL", uint64(*r.l)},
		{"SetF", float64(*r.f)},
		{"SetD", float32(*r.d)}, // -8.5: exact in float32
		{"SetRef", int64(f.inner[4])},
	} {
		s, o := f.set(t, c.set)
		if got, ok := s.FindElement(o, c.value); !ok || got != want {
			t.Errorf("%s.FindElement(%T %v) = %d, %t; want %d", c.set, c.value, c.value, got, ok, want)
		}
	}
}

func TestFindElementTypedForms(t *testing.T) {
	f := buildFindFixture(t, findRecs(40), nil)
	si, o := f.set(t, "SetI")
	sl, _ := f.set(t, "SetL")
	sr, _ := f.set(t, "SetRef")
	ss, _ := f.set(t, "SetS")
	sn, _ := f.set(t, "SetName")
	for k, r := range f.recs {
		want := f.rec[k]
		for name, got := range map[string]func() (int32, bool){
			"SetI.FindElementInt64":     func() (int32, bool) { return si.FindElementInt64(o, int64(*r.i)) },
			"SetL.FindElementInt64":     func() (int32, bool) { return sl.FindElementInt64(o, *r.l) },
			"SetRef.FindElementInt64":   func() (int32, bool) { return sr.FindElementInt64(o, int64(f.inner[k])) },
			"SetS.FindElementString":    func() (int32, bool) { return ss.FindElementString(o, *r.s) },
			"SetName.FindElementString": func() (int32, bool) { return sn.FindElementString(o, *r.name) },
		} {
			if e, ok := got(); !ok || e != want {
				t.Errorf("%s(record %d) = %d, %t; want %d", name, k, e, ok, want)
			}
		}
	}
	if _, ok := si.FindElementInt64(o, math.MaxInt32+1); ok {
		t.Error("FindElementInt64 out of INT range found an element")
	}
	if _, ok := si.FindElementString(o, "x"); ok {
		t.Error("FindElementString on an INT key found an element")
	}
	if _, ok := ss.FindElementInt64(o, 1); ok {
		t.Error("FindElementInt64 on a STRING key found an element")
	}
	comp, _ := f.set(t, "SetComp")
	if _, ok := comp.FindElementInt64(o, int64(*f.recs[0].i)); ok {
		t.Error("FindElementInt64 on a composite key found an element")
	}
}

func TestFindElementFunc(t *testing.T) {
	f := buildFindFixture(t, findRecs(30), nil)
	s, o := f.set(t, "SetComp")
	k := s.HashKey()
	if !k.HasFieldTypes([]schema.FieldType{schema.Int, schema.String, schema.Double}) || k.HasFieldTypes([]schema.FieldType{schema.Int}) {
		t.Fatal("HasFieldTypes")
	}
	if k.NumFields() != 3 || k.FieldType(2) != schema.Double {
		t.Fatal("NumFields / FieldType")
	}
	for i, r := range f.recs {
		h := read.KeyHash(0).Int(*r.i).String(*r.s).Double(*r.d)
		got, ok := s.FindElementFunc(o, h, func(e int32) bool {
			return k.MatchInt(0, e, *r.i) && k.MatchString(1, e, *r.s) && k.MatchDouble(2, e, *r.d)
		})
		if !ok || got != f.rec[i] {
			t.Errorf("FindElementFunc(record %d) = %d, %t; want %d", i, got, ok, f.rec[i])
		}
	}
	var nilKey *read.HashKey
	if nilKey.NumFields() != 0 || nilKey.HasFieldTypes(nil) || nilKey.Matches(0) {
		t.Error("nil HashKey")
	}
}

func TestFindEntry(t *testing.T) {
	f := buildFindFixture(t, findRecs(50), nil)
	ms, o := f.mapState(t, "MapS")
	mc, _ := f.mapState(t, "MapComp")
	mp, _ := f.mapState(t, "MapPlain")
	for k, r := range f.recs {
		wantKey, wantValue := f.rec[k], f.inner[k]
		check := func(name string, key, value int32, ok bool) {
			t.Helper()
			if !ok || key != wantKey || value != wantValue {
				t.Errorf("%s(record %d) = %d=%d, %t; want %d=%d", name, k, key, value, ok, wantKey, wantValue)
			}
		}
		key, value, ok := ms.FindEntry(o, *r.s)
		check("MapS.FindEntry", key, value, ok)
		key, value, ok = ms.FindEntryString(o, *r.s)
		check("MapS.FindEntryString", key, value, ok)
		key, value, ok = mc.FindEntry(o, *r.l, *r.b)
		check("MapComp.FindEntry", key, value, ok)
		key, _ = mc.FindKey(o, *r.l, *r.b)
		value, ok = mc.FindValue(o, *r.l, *r.b)
		check("MapComp.FindKey/FindValue", key, value, ok)
		for name, m := range map[string]*read.MapState{"MapS": ms, "MapComp": mc, "MapPlain": mp} {
			if v, ok := m.Get(o, wantKey); !ok || v != wantValue {
				t.Errorf("%s.Get(%d) = %d, %t; want %d", name, wantKey, v, ok, wantValue)
			}
		}
	}
	if _, _, ok := mc.FindEntry(o, *f.recs[0].l, !*f.recs[0].b); ok {
		t.Error("MapComp found an entry with the wrong boolean")
	}
	if _, _, ok := mp.FindEntry(o, *f.recs[0].s); ok {
		t.Error("a map without a hash key found an entry by key values")
	}
	if _, _, ok := ms.FindEntryInt64(o, 1); ok {
		t.Error("FindEntryInt64 on a STRING key found an entry")
	}
	if _, ok := mp.Get(o, 12345); ok {
		t.Error("Get of a key the map does not hold")
	}
}

// TestFindNullKeyFields follows Java's keyMatches for null fields: a null
// INT or LONG reads as its MIN_VALUE sentinel, a null reference as -1, and
// a null BOOLEAN, FLOAT, DOUBLE, STRING or BYTES field matches no value.
func TestFindNullKeyFields(t *testing.T) {
	recs := findRecs(12)
	nulled := &recs[5]
	nulled.i, nulled.b, nulled.f, nulled.d, nulled.s, nulled.inner, nulled.name = nil, nil, nil, nil, nil, nil, nil
	nulled.y = []byte{} // empty, not null: BYTES is read by the hash of later fields
	f := buildFindFixture(t, recs, nil)
	e := f.rec[5]
	key := func(name string) *read.HashKey {
		s, _ := f.set(t, name)
		return s.HashKey()
	}
	if !key("SetI").MatchInt(0, e, math.MinInt32) || key("SetI").MatchInt(0, e, 0) {
		t.Error("null INT should read as math.MinInt32")
	}
	if !key("SetRef").MatchReference(0, e, -1) {
		t.Error("null REFERENCE should read as -1")
	}
	if key("SetB").MatchBool(0, e, false) || key("SetB").MatchBool(0, e, true) {
		t.Error("null BOOLEAN matched a value")
	}
	if key("SetF").MatchFloat(0, e, 0) || key("SetD").MatchDouble(0, e, 0) {
		t.Error("null FLOAT or DOUBLE matched a value")
	}
	if key("SetS").MatchString(0, e, "") || key("SetName").MatchString(0, e, "") {
		t.Error("null STRING matched the empty string")
	}
	if key("SetInner").MatchInt(0, e, math.MinInt32) || key("SetInner").MatchInt(0, e, -1) {
		t.Error("a field behind a null reference matched a value")
	}
	if !key("SetY").MatchBytes(0, e, []byte{}) || key("SetY").MatchBytes(0, e, nil) {
		t.Error("empty BYTES")
	}
	// Every set still holds the record with null key fields, and the other
	// records are still found.
	for _, name := range []string{"SetI", "SetB", "SetF", "SetD", "SetS", "SetName", "SetInner", "SetRef", "SetComp", "SetPlain"} {
		s, o := f.set(t, name)
		if !s.Contains(o, e) {
			t.Errorf("%s.Contains(record with null key fields) = false", name)
		}
	}
	s, o := f.set(t, "SetS")
	for k, r := range f.recs {
		if r.s == nil {
			continue
		}
		if got, ok := s.FindElement(o, *r.s); !ok || got != f.rec[k] {
			t.Errorf("SetS.FindElement(%q) = %d, %t; want %d", *r.s, got, ok, f.rec[k])
		}
	}
}

// TestFindWithFilteredKeyType: when a type on a key path is filtered out,
// Java has no key deriver, so lookups by key values find nothing; Contains
// and Get still answer, by scanning.
func TestFindWithFilteredKeyType(t *testing.T) {
	filter := read.IncludeTypes("Rec", "String", "SetInner", "SetS", "MapS", "SetPlain")
	f := buildFindFixture(t, findRecs(25), &filter)
	inner, o := f.set(t, "SetInner")
	if inner.HashKey() != nil {
		t.Fatal("a key through a filtered-out type is bound")
	}
	if _, ok := inner.FindElement(o, *f.recs[1].inner); ok {
		t.Error("FindElement through a filtered-out type found an element")
	}
	for k := range f.recs {
		if !inner.Contains(o, f.rec[k]) {
			t.Errorf("SetInner.Contains(%d) = false", f.rec[k])
		}
	}
	s, _ := f.set(t, "SetS")
	if got, ok := s.FindElement(o, *f.recs[1].s); !ok || got != f.rec[1] {
		t.Errorf("SetS.FindElement = %d, %t", got, ok)
	}
}

// TestFindAcrossDeltas: lookups follow the records of each version, and an
// engine copied before a delta keeps answering for its own version.
func TestFindAcrossDeltas(t *testing.T) {
	e := newFindWriter(t)
	v1 := findRecs(30)
	writeFindState(t, e, v1)
	var snap bytes.Buffer
	if err := e.WriteSnapshot(&snap); err != nil {
		t.Fatal(err)
	}
	engine, err := read.ReadSnapshot(&snap)
	if err != nil {
		t.Fatal(err)
	}
	e.PrepareForNextCycle()
	v2 := findRecs(45)
	for k := range v2 {
		*v2[k].s += " v2"
		*v2[k].name += " v2"
	}
	writeFindState(t, e, v2)
	var delta bytes.Buffer
	if err := e.WriteDelta(&delta); err != nil {
		t.Fatal(err)
	}
	before := engine
	if err := engine.ApplyDelta(&delta); err != nil {
		t.Fatal(err)
	}
	find := func(engine read.Engine, set, value string) bool {
		typ, _ := engine.Type(set)
		for o := range typ.Set.Ordinals() {
			if _, ok := typ.Set.FindElementString(o, value); ok {
				return true
			}
		}
		return false
	}
	for _, set := range []string{"SetS", "SetName"} {
		if !find(before, set, *v1[3].name) && !find(before, set, *v1[3].s) {
			t.Errorf("%s: the engine before the delta lost version 1's key", set)
		}
		if find(engine, set, *v1[3].s) || find(engine, set, *v1[3].name) {
			t.Errorf("%s: version 2 still finds version 1's key", set)
		}
		if !find(engine, set, *v2[40].s) && !find(engine, set, *v2[40].name) {
			t.Errorf("%s: version 2's key not found", set)
		}
	}
}

func TestHashKeyLookupsDoNotAllocate(t *testing.T) {
	f := buildFindFixture(t, findRecs(40), nil)
	r := f.recs[7]
	si, o := f.set(t, "SetI")
	ss, _ := f.set(t, "SetS")
	sc, _ := f.set(t, "SetComp")
	ms, _ := f.mapState(t, "MapS")
	mc, _ := f.mapState(t, "MapComp")
	i, s, d, l, b := *r.i, *r.s, *r.d, *r.l, *r.b
	k := sc.HashKey()
	for name, fn := range map[string]func(){
		"SetState.FindElement(int)":       func() { si.FindElement(o, i) },
		"SetState.FindElement(string)":    func() { ss.FindElement(o, s) },
		"SetState.FindElement(composite)": func() { sc.FindElement(o, i, s, d) },
		"SetState.FindElementInt64":       func() { si.FindElementInt64(o, int64(i)) },
		"SetState.FindElementString":      func() { ss.FindElementString(o, s) },
		"SetState.Contains":               func() { sc.Contains(o, f.rec[7]) },
		"MapState.FindEntry(string)":      func() { ms.FindEntry(o, s) },
		"MapState.FindEntry(composite)":   func() { mc.FindEntry(o, l, b) },
		"MapState.FindEntryString":        func() { ms.FindEntryString(o, s) },
		"MapState.Get":                    func() { mc.Get(o, f.rec[7]) },
		"SetState.FindElementFunc(typed)": func() {
			sc.FindElementFunc(o, read.KeyHash(0).Int(i).String(s).Double(d), func(e int32) bool {
				return k.MatchInt(0, e, i) && k.MatchString(1, e, s) && k.MatchDouble(2, e, d)
			})
		},
	} {
		if n := testing.AllocsPerRun(100, fn); n != 0 {
			t.Errorf("%s: %v allocations per lookup", name, n)
		}
	}
}
