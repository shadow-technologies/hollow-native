// SPDX-License-Identifier: Apache-2.0

package index

import (
	"bytes"
	"math"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// edgeFixture is a state covering every field type, nulls, the values Hollow
// reads nulls as, duplicate keys, references that auto-expand, and lists,
// sets and maps. The expectations of the tests that use it were checked
// against Java's HollowPrimaryKeyIndex and HollowHashIndex on the same
// snapshot.
type edgeFixture struct {
	engine read.Engine
	blob   []byte
	// Ordinals of the records the tests refer to, by name.
	strings map[string]int32 // String records by value
	tags    map[string]int32 // Tag records by "label/weight"
	boxes   map[int32]int32  // Box records by n
	keyed   map[string]int32 // Keyed records by "code/other"
	lists   map[int64]int32  // each Rec's tags list, by Rec id
	recs    []int32          // Rec ordinals in insertion order
	holders []int32          // Holder ordinals in insertion order
}

func mustSchema(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}

// edgeRec describes one Rec record; nil fields are null.
type edgeRec struct {
	id     any
	i      any
	l      any
	f      any
	d      any
	b      any
	s      any
	by     any
	name   any // string, or nil
	box    any // int32 n, or nil
	kd     *[2]any
	two    *[2]int32
	tags   []edgeTag // nil: null list
	tagset []edgeTag
	m      []edgeEntry
	tagsOK bool // tags is an empty, not a null, list
	setOK  bool
	mapOK  bool
}

type edgeTag struct {
	label  any // string or nil
	weight int32
}

type edgeEntry struct {
	key string
	tag edgeTag
}

func newEdgeFixture(t testing.TB) *edgeFixture {
	t.Helper()
	w := write.New()
	add := func(s schema.Schema) {
		if err := w.AddType(s); err != nil {
			t.Fatal(err)
		}
	}
	add(mustSchema(schema.Object("String", []schema.Field{{Name: "value", Type: schema.String}})))
	add(mustSchema(schema.Object("Box", []schema.Field{{Name: "n", Type: schema.Int}})))
	add(mustSchema(schema.Object("Keyed", []schema.Field{{Name: "code", Type: schema.String}, {Name: "other", Type: schema.Int}}, "code")))
	add(mustSchema(schema.Object("Two", []schema.Field{{Name: "a", Type: schema.Int}, {Name: "b", Type: schema.Int}})))
	add(mustSchema(schema.Object("Tag", []schema.Field{
		{Name: "label", Type: schema.Reference, ReferencedType: "String"},
		{Name: "weight", Type: schema.Int},
	})))
	add(mustSchema(schema.List("ListOfTag", "Tag")))
	add(mustSchema(schema.Set("SetOfTag", "Tag")))
	add(mustSchema(schema.Map("MapOfStringToTag", "String", "Tag")))
	add(mustSchema(schema.Object("Rec", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "i", Type: schema.Int},
		{Name: "l", Type: schema.Long},
		{Name: "f", Type: schema.Float},
		{Name: "d", Type: schema.Double},
		{Name: "b", Type: schema.Boolean},
		{Name: "s", Type: schema.String},
		{Name: "by", Type: schema.Bytes},
		{Name: "name", Type: schema.Reference, ReferencedType: "String"},
		{Name: "box", Type: schema.Reference, ReferencedType: "Box"},
		{Name: "kd", Type: schema.Reference, ReferencedType: "Keyed"},
		{Name: "two", Type: schema.Reference, ReferencedType: "Two"},
		{Name: "tags", Type: schema.Reference, ReferencedType: "ListOfTag"},
		{Name: "tagset", Type: schema.Reference, ReferencedType: "SetOfTag"},
		{Name: "m", Type: schema.Reference, ReferencedType: "MapOfStringToTag"},
	}, "id")))
	add(mustSchema(schema.Object("Holder", []schema.Field{
		{Name: "box", Type: schema.Reference, ReferencedType: "Box"},
		{Name: "kd", Type: schema.Reference, ReferencedType: "Keyed"},
		{Name: "name", Type: schema.Reference, ReferencedType: "String"},
	}, "box")))
	add(mustSchema(schema.Object("Empty", []schema.Field{{Name: "x", Type: schema.Int}}, "x")))

	fx := &edgeFixture{
		strings: map[string]int32{},
		tags:    map[string]int32{},
		boxes:   map[int32]int32{},
		keyed:   map[string]int32{},
		lists:   map[int64]int32{},
	}
	must := func(o int32, err error) int32 {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
		return o
	}
	str := func(v string) write.Ref {
		o := must(w.AddString(v))
		fx.strings[v] = o
		return write.Ref(o)
	}
	tag := func(tg edgeTag) write.Ref {
		rec := write.Record{"weight": tg.weight}
		key := "null"
		if tg.label != nil {
			rec["label"] = str(tg.label.(string))
			key = tg.label.(string)
		}
		o := must(w.Add("Tag", rec))
		fx.tags[key+"/"+itoa(int64(tg.weight))] = o
		return write.Ref(o)
	}
	box := func(n int32) write.Ref {
		o := must(w.Add("Box", write.Record{"n": n}))
		fx.boxes[n] = o
		return write.Ref(o)
	}
	keyed := func(kd [2]any) write.Ref {
		o := must(w.Add("Keyed", write.Record{"code": kd[0], "other": kd[1]}))
		fx.keyed[kd[0].(string)+"/"+itoa(int64(kd[1].(int32)))] = o
		return write.Ref(o)
	}
	nan32, nan64 := float32(math.NaN()), math.NaN()
	recs := []edgeRec{
		{id: int64(0), i: int32(1), l: int64(10), f: float32(1.5), d: 2.5, b: true, s: "a", by: []byte{1}, name: "alice", box: int32(1),
			kd: &[2]any{"k1", int32(1)}, two: &[2]int32{1, 2},
			tags: []edgeTag{{"alice", 1}, {"bob", 2}}, tagset: []edgeTag{{"alice", 1}}, m: []edgeEntry{{"x", edgeTag{"bob", 2}}}},
		{id: int64(1), i: int32(1), l: int64(10), f: float32(math.Copysign(0, -1)), d: math.Copysign(0, -1), b: false, s: "héllo", by: []byte{}, name: "bob", box: int32(2),
			kd: &[2]any{"k2", int32(5)}, two: &[2]int32{1, 2},
			tags: []edgeTag{{"alice", 1}, {"alice", 1}}, setOK: true, m: []edgeEntry{{"x", edgeTag{"alice", 1}}, {"y", edgeTag{"bob", 2}}}},
		{id: int64(2)},
		{id: int64(3), i: int32(math.MinInt32), l: int64(math.MinInt64), f: nan32, d: nan64, b: true, s: "", by: []byte{1}, name: "alice", box: int32(1),
			kd: &[2]any{"k1", int32(2)}, tagsOK: true, tagset: []edgeTag{{"bob", 2}, {"carol", 3}}, mapOK: true},
		{id: int64(4), i: int32(0), f: float32(0), d: 0.0, b: false, s: "a", name: "carol",
			tags: []edgeTag{{"carol", 3}, {nil, 4}}},
		{id: int64(4), i: int32(7)},
		{id: int64(-1), i: int32(1), s: "a"},
	}
	for _, r := range recs {
		rec := write.Record{"id": r.id, "i": r.i, "l": r.l, "f": r.f, "d": r.d, "b": r.b, "s": r.s, "by": r.by}
		if r.name != nil {
			rec["name"] = str(r.name.(string))
		}
		if r.box != nil {
			rec["box"] = box(r.box.(int32))
		}
		if r.kd != nil {
			rec["kd"] = keyed(*r.kd)
		}
		if r.two != nil {
			rec["two"] = write.Ref(must(w.Add("Two", write.Record{"a": r.two[0], "b": r.two[1]})))
		}
		if r.tags != nil || r.tagsOK {
			refs := []write.Ref{}
			for _, tg := range r.tags {
				refs = append(refs, tag(tg))
			}
			o := must(w.AddList("ListOfTag", refs))
			rec["tags"] = write.Ref(o)
			fx.lists[r.id.(int64)] = o
		}
		if r.tagset != nil || r.setOK {
			refs := []write.Ref{}
			for _, tg := range r.tagset {
				refs = append(refs, tag(tg))
			}
			rec["tagset"] = write.Ref(must(w.AddSet("SetOfTag", refs)))
		}
		if r.m != nil || r.mapOK {
			entries := []write.MapEntry{}
			for _, e := range r.m {
				entries = append(entries, write.MapEntry{Key: str(e.key), Value: tag(e.tag)})
			}
			rec["m"] = write.Ref(must(w.AddMap("MapOfStringToTag", entries)))
		}
		for k, v := range rec {
			if v == nil {
				delete(rec, k)
			}
		}
		fx.recs = append(fx.recs, must(w.Add("Rec", rec)))
	}
	for _, h := range []struct {
		box  int32
		kd   [2]any
		name string
	}{{1, [2]any{"k1", int32(1)}, "alice"}, {2, [2]any{"k2", int32(5)}, "bob"}, {1, [2]any{"k1", int32(2)}, "carol"}} {
		fx.holders = append(fx.holders, must(w.Add("Holder", write.Record{"box": box(h.box), "kd": keyed(h.kd), "name": str(h.name)})))
	}
	var buf bytes.Buffer
	if err := w.WriteSnapshot(&buf); err != nil {
		t.Fatal(err)
	}
	fx.blob = buf.Bytes()
	engine, err := read.ReadSnapshot(bytes.NewReader(fx.blob))
	if err != nil {
		t.Fatal(err)
	}
	fx.engine = engine
	return fx
}

func itoa(n int64) string {
	if n < 0 {
		return "-" + itoa(-n)
	}
	if n < 10 {
		return string(rune('0' + n))
	}
	return itoa(n/10) + string(rune('0'+n%10))
}
