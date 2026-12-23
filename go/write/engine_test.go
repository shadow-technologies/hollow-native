// SPDX-License-Identifier: Apache-2.0

package write_test

import (
	"bytes"
	"errors"
	"math"
	"slices"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/blob"
	"github.com/shadow-technologies/hollow-native/go/checksum"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func must(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}

func snapshot(t *testing.T, e *write.Engine) *read.Engine {
	t.Helper()
	var buf bytes.Buffer
	if err := e.WriteSnapshot(&buf); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	state, err := read.ReadSnapshot(&buf)
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	return &state
}

// cycle writes the engine's snapshot, applies its delta to previous (when
// given) and checks the result equals the snapshot, and that the reverse
// delta leads back; it returns the snapshot's state.
func cycle(t *testing.T, e *write.Engine, previous *read.Engine) *read.Engine {
	t.Helper()
	next := snapshot(t, e)
	if previous != nil {
		before := checksum.ForEngine(*previous)
		var delta, reverse bytes.Buffer
		if err := e.WriteDelta(&delta); err != nil {
			t.Fatal(err)
		}
		if err := e.WriteReverseDelta(&reverse); err != nil {
			t.Fatal(err)
		}
		if err := previous.ApplyDelta(&delta); err != nil {
			t.Fatalf("ApplyDelta() error = %v", err)
		}
		if got, want := checksum.ForEngine(*previous), checksum.ForEngine(*next); got != want {
			t.Fatalf("delta leads to checksum %d, snapshot has %d", got, want)
		}
		if err := previous.ApplyDelta(&reverse); err != nil {
			t.Fatalf("apply reverse delta: %v", err)
		}
		if got := checksum.ForEngine(*previous); got != before {
			t.Fatalf("reverse delta leads to checksum %d, want %d", got, before)
		}
	}
	e.PrepareForNextCycle()
	return next
}

var allTypes = must(schema.Object("All", []schema.Field{
	{Name: "i", Type: schema.Int},
	{Name: "l", Type: schema.Long},
	{Name: "f", Type: schema.Float},
	{Name: "d", Type: schema.Double},
	{Name: "b", Type: schema.Boolean},
	{Name: "s", Type: schema.String},
	{Name: "y", Type: schema.Bytes},
	{Name: "r", Type: schema.Reference, ReferencedType: "All"},
}))

func TestEveryFieldTypeRoundTrips(t *testing.T) {
	e := write.New()
	if err := e.AddType(allTypes); err != nil {
		t.Fatal(err)
	}
	empty, err := e.Add("All", write.Record{})
	if err != nil {
		t.Fatal(err)
	}
	full, err := e.Add("All", write.Record{
		"i": int32(-42), "l": int64(math.MaxInt64), "f": float32(1.5), "d": -2.25, "b": true,
		"s": "héllo \x00 wörld 😀", "y": []byte{0, 1, 255}, "r": write.Ref(empty),
	})
	if err != nil {
		t.Fatal(err)
	}
	state := snapshot(t, e)
	all, _ := state.Type("All")
	o := all.Object
	if v, _ := o.ReadInt(full, "i"); v != -42 {
		t.Errorf("int = %d", v)
	}
	if v, _ := o.ReadLong(full, "l"); v != math.MaxInt64 {
		t.Errorf("long = %d", v)
	}
	if v, _ := o.ReadFloat(full, "f"); v != 1.5 {
		t.Errorf("float = %v", v)
	}
	if v, _ := o.ReadDouble(full, "d"); v != -2.25 {
		t.Errorf("double = %v", v)
	}
	if v, _ := o.ReadBool(full, "b"); !v {
		t.Errorf("boolean = %v", v)
	}
	if v, _ := o.ReadString(full, "s"); v != "héllo \x00 wörld 😀" {
		t.Errorf("string = %q", v)
	}
	if v, _ := o.ReadBytes(full, "y"); !bytes.Equal(v, []byte{0, 1, 255}) {
		t.Errorf("bytes = %v", v)
	}
	if v, _ := o.ReadOrdinal(full, "r"); v != empty {
		t.Errorf("reference = %d, want %d", v, empty)
	}
	for i := range allTypes.Fields {
		if !o.IsNull(empty, i) {
			t.Errorf("field %s of the empty record is not null", allTypes.Fields[i].Name)
		}
	}
}

func TestNullSentinels(t *testing.T) {
	e := write.New()
	if err := e.AddType(allTypes); err != nil {
		t.Fatal(err)
	}
	r, err := e.NewObjectRecord("All")
	if err != nil {
		t.Fatal(err)
	}
	// Java's null sentinels: MinInt32 and MinInt64 store null.
	r.SetInt("i", math.MinInt32)
	r.SetLong("l", math.MinInt64)
	// Any NaN is stored as Java's canonical NaN, which is not the null bit
	// pattern.
	r.SetFloat("f", math.Float32frombits(0x7fc00055))
	r.SetDouble("d", math.Float64frombits(0x7ff8000000000077))
	r.SetBytes("y", []byte{}) // empty, not null
	nan, err := e.AddObject(r)
	if err != nil {
		t.Fatal(err)
	}
	r.Reset()
	r.SetFloat("f", float32(math.Inf(-1)))
	r.SetDouble("d", math.Inf(1))
	r.SetString("s", "")
	inf, err := e.AddObject(r)
	if err != nil {
		t.Fatal(err)
	}
	empty, err := e.Add("All", write.Record{})
	if err != nil {
		t.Fatal(err)
	}
	if empty == nan {
		t.Fatalf("a record of sentinels was stored as the all-null record")
	}
	state := snapshot(t, e)
	all, _ := state.Type("All")
	o := all.Object
	if !o.IsNull(nan, 0) || !o.IsNull(nan, 1) {
		t.Fatalf("MinInt32/MinInt64 not stored as null")
	}
	if v, ok := o.ReadFloat(nan, "f"); !ok || math.Float32bits(v) != 0x7fc00000 {
		t.Fatalf("NaN float = %#x (%t), want canonical NaN", math.Float32bits(v), ok)
	}
	if v, ok := o.ReadDouble(nan, "d"); !ok || math.Float64bits(v) != 0x7ff8000000000000 {
		t.Fatalf("NaN double = %#x (%t), want canonical NaN", math.Float64bits(v), ok)
	}
	if v, ok := o.ReadBytes(nan, "y"); !ok || len(v) != 0 {
		t.Fatalf("empty bytes = %v (%t)", v, ok)
	}
	if v, ok := o.ReadFloat(inf, "f"); !ok || !math.IsInf(float64(v), -1) {
		t.Fatalf("-Inf float = %v", v)
	}
	if v, ok := o.ReadString(inf, "s"); !ok || v != "" {
		t.Fatalf("empty string = %q (%t)", v, ok)
	}
	if !o.IsNull(empty, 2) || !o.IsNull(empty, 3) {
		t.Fatalf("null float/double not null")
	}
}

func TestOrdinalsAreStableAndFreedOrdinalsReusedLater(t *testing.T) {
	s := must(schema.Object("T", []schema.Field{{Name: "v", Type: schema.Int}}))
	e := write.New()
	if err := e.AddType(s); err != nil {
		t.Fatal(err)
	}
	add := func(v int32) int32 {
		t.Helper()
		o, err := e.Add("T", write.Record{"v": v})
		if err != nil {
			t.Fatal(err)
		}
		return o
	}
	for v := range int32(4) {
		if o := add(v); o != v {
			t.Fatalf("value %d got ordinal %d", v, o)
		}
	}
	state := cycle(t, e, nil)
	// Cycle 2 drops 1 and 2 and adds 10: removed ordinals are not reused in
	// the cycle that removes them.
	if add(3) != 3 || add(0) != 0 {
		t.Fatalf("kept records moved")
	}
	if o := add(10); o != 4 {
		t.Fatalf("new record in the removing cycle got %d, want 4", o)
	}
	state = cycle(t, e, state)
	// Cycle 3 reuses the freed ordinals, smallest first.
	for _, v := range []int32{0, 3, 10} {
		add(v)
	}
	if a, b, c := add(20), add(21), add(22); a != 1 || b != 2 || c != 5 {
		t.Fatalf("new records got %d %d %d, want 1 2 5", a, b, c)
	}
	cycle(t, e, state)
}

func TestNoChangeAndReset(t *testing.T) {
	s := must(schema.Object("T", []schema.Field{{Name: "v", Type: schema.Int}}))
	e := write.New()
	if err := e.AddType(s); err != nil {
		t.Fatal(err)
	}
	if e.HasChangedSinceLastCycle() {
		t.Fatalf("an empty engine has changed")
	}
	_, _ = e.Add("T", write.Record{"v": int32(1)})
	state := cycle(t, e, nil)
	_, _ = e.Add("T", write.Record{"v": int32(1)})
	if e.HasChangedSinceLastCycle() {
		t.Fatalf("the same state reports a change")
	}
	_, _ = e.Add("T", write.Record{"v": int32(2)})
	if !e.HasChangedSinceLastCycle() {
		t.Fatalf("a new record reports no change")
	}
	e.ResetToLastPrepareForNextCycle()
	if e.PopulatedCount("T") != 0 {
		t.Fatalf("reset kept %d records", e.PopulatedCount("T"))
	}
	_, _ = e.Add("T", write.Record{"v": int32(1)})
	_, _ = e.Add("T", write.Record{"v": int32(3)})
	cycle(t, e, state)
	// A written cycle refuses records until the next one starts.
	if err := e.WriteSnapshot(&bytes.Buffer{}); err != nil {
		t.Fatal(err)
	}
	if _, err := e.Add("T", write.Record{"v": int32(4)}); !errors.Is(err, write.ErrNotAcceptingRecords) {
		t.Fatalf("Add after writing error = %v", err)
	}
}

func TestCollections(t *testing.T) {
	str := must(schema.Object("String", []schema.Field{{Name: "value", Type: schema.String}}))
	keyed := must(schema.Object("Keyed", []schema.Field{
		{Name: "id", Type: schema.Int},
		{Name: "name", Type: schema.Reference, ReferencedType: "String"},
	}, "id"))
	schemas := []schema.Schema{str, keyed,
		must(schema.List("ListOfString", "String")),
		must(schema.Set("SetOfString", "String")),
		must(schema.Set("SetOfKeyed", "Keyed", "id")),
		must(schema.Set("SetOfKeyedByName", "Keyed", "name")),
		must(schema.Map("MapOfStringToKeyed", "String", "Keyed")),
		must(schema.Map("MapOfKeyedToString", "Keyed", "String", "id", "name.value")),
	}
	e := write.New()
	for _, s := range schemas {
		if err := e.AddType(s); err != nil {
			t.Fatal(err)
		}
	}
	var strs, keys []write.Ref
	for i, v := range []string{"a", "b", "c", "d", "e"} {
		o, _ := e.AddString(v)
		strs = append(strs, write.Ref(o))
		k, err := e.Add("Keyed", write.Record{"id": int32(i * 7), "name": write.Ref(o)})
		if err != nil {
			t.Fatal(err)
		}
		keys = append(keys, write.Ref(k))
	}
	list, _ := e.AddList("ListOfString", []write.Ref{strs[2], strs[0], strs[2]})
	emptyList, _ := e.AddList("ListOfString", nil)
	set, _ := e.AddSet("SetOfString", []write.Ref{strs[3], strs[1]})
	sameSet, _ := e.AddSet("SetOfString", []write.Ref{strs[1], strs[3]})
	keyedSet, _ := e.AddSet("SetOfKeyed", keys)
	byName, _ := e.AddSet("SetOfKeyedByName", keys[1:])
	m1, _ := e.AddMap("MapOfStringToKeyed", []write.MapEntry{{Key: strs[0], Value: keys[4]}, {Key: strs[1], Value: keys[3]}})
	m2, _ := e.AddMap("MapOfKeyedToString", []write.MapEntry{{Key: keys[0], Value: strs[4]}, {Key: keys[2], Value: strs[0]}})
	if set != sameSet {
		t.Fatalf("the same set in another order got ordinals %d and %d", set, sameSet)
	}
	if _, err := e.AddList("ListOfString", []write.Ref{-1}); err == nil {
		t.Fatalf("a negative element was accepted")
	}
	if _, err := e.AddList("SetOfString", nil); err == nil {
		t.Fatalf("AddList accepted a set type")
	}
	state := cycle(t, e, nil)

	lists, _ := state.Type("ListOfString")
	if got := lists.List.Elements(list); !slices.Equal(got, []int32{int32(strs[2]), int32(strs[0]), int32(strs[2])}) {
		t.Fatalf("list = %v", got)
	}
	if lists.List.Size(emptyList) != 0 || !lists.List.IsPopulated(emptyList) {
		t.Fatalf("empty list not stored")
	}
	sortedEq := func(got []int32, want ...write.Ref) bool {
		g := slices.Clone(got)
		slices.Sort(g)
		w := make([]int32, len(want))
		for i, r := range want {
			w[i] = int32(r)
		}
		slices.Sort(w)
		return slices.Equal(g, w)
	}
	sets, _ := state.Type("SetOfString")
	if !sortedEq(sets.Set.Elements(set), strs[1], strs[3]) {
		t.Fatalf("set = %v", sets.Set.Elements(set))
	}
	ks, _ := state.Type("SetOfKeyed")
	if !sortedEq(ks.Set.Elements(keyedSet), keys...) {
		t.Fatalf("keyed set = %v", ks.Set.Elements(keyedSet))
	}
	bn, _ := state.Type("SetOfKeyedByName")
	if !sortedEq(bn.Set.Elements(byName), keys[1:]...) {
		t.Fatalf("set keyed by name = %v", bn.Set.Elements(byName))
	}
	for _, c := range []struct {
		name string
		o    int32
		want map[int32]int32
	}{
		{"MapOfStringToKeyed", m1, map[int32]int32{int32(strs[0]): int32(keys[4]), int32(strs[1]): int32(keys[3])}},
		{"MapOfKeyedToString", m2, map[int32]int32{int32(keys[0]): int32(strs[4]), int32(keys[2]): int32(strs[0])}},
	} {
		mt, _ := state.Type(c.name)
		got := map[int32]int32{}
		for _, en := range mt.Map.Entries(c.o) {
			got[en.KeyOrdinal] = en.ValueOrdinal
		}
		if len(got) != len(c.want) {
			t.Fatalf("%s = %v, want %v", c.name, got, c.want)
		}
		for k, v := range c.want {
			if got[k] != v {
				t.Fatalf("%s = %v, want %v", c.name, got, c.want)
			}
		}
	}
}

func TestSharding(t *testing.T) {
	s := must(schema.Object("T", []schema.Field{{Name: "v", Type: schema.Long}, {Name: "s", Type: schema.String}}))
	e := write.New()
	e.SetTargetMaxTypeShardSize(1024)
	pinned := must(schema.Object("P", []schema.Field{{Name: "v", Type: schema.Int}}))
	if err := e.AddTypeWithShards(pinned, 4); err != nil {
		t.Fatal(err)
	}
	if err := e.AddTypeWithShards(pinned, 3); err == nil {
		t.Fatalf("a shard count that is not a power of two was accepted")
	}
	if err := e.AddType(s); err != nil {
		t.Fatal(err)
	}
	for i := range 2000 {
		if _, err := e.Add("T", write.Record{"v": int64(i), "s": "some text to make the records bigger"}); err != nil {
			t.Fatal(err)
		}
		if i < 10 {
			if _, err := e.Add("P", write.Record{"v": int32(i)}); err != nil {
				t.Fatal(err)
			}
		}
	}
	state := cycle(t, e, nil)
	ts, _ := state.Type("T")
	ps, _ := state.Type("P")
	if ts.NumShards < 2 || ps.NumShards != 4 || e.NumShards("T") != ts.NumShards {
		t.Fatalf("shards: T %d (engine %d), P %d", ts.NumShards, e.NumShards("T"), ps.NumShards)
	}
	if ts.Object.PopulatedCount() != 2000 {
		t.Fatalf("T holds %d records", ts.Object.PopulatedCount())
	}
	for o := range ts.Object.Ordinals() {
		v, _ := ts.Object.ReadLong(o, "v")
		if v != int64(o) {
			t.Fatalf("ordinal %d holds %d", o, v)
		}
	}
	// The shard count stays across cycles; deltas work across shards.
	for i := range 1500 {
		_, _ = e.Add("T", write.Record{"v": int64(i * 2), "s": "some text to make the records bigger"})
	}
	cycle(t, e, state)
}

func TestRestoreFromStateWithHoles(t *testing.T) {
	s := must(schema.Object("T", []schema.Field{{Name: "v", Type: schema.Int}}))
	e := write.New()
	if err := e.AddType(s); err != nil {
		t.Fatal(err)
	}
	for v := range int32(6) {
		_, _ = e.Add("T", write.Record{"v": v})
	}
	state := cycle(t, e, nil)
	for _, v := range []int32{1, 4} {
		_, _ = e.Add("T", write.Record{"v": v})
	}
	state = cycle(t, e, state) // ordinals 1 and 4 populated, holes at 0, 2, 3, 5

	restored, err := write.RestoreFromRead(*state)
	if err != nil {
		t.Fatal(err)
	}
	add := func(v int32) int32 {
		o, err := restored.Add("T", write.Record{"v": v})
		if err != nil {
			t.Fatal(err)
		}
		return o
	}
	if add(4) != 4 || add(1) != 1 {
		t.Fatalf("restored records changed ordinals")
	}
	// New records fill the holes largest first in the first cycle after
	// the restore, as Java's FreeOrdinalTracker hands them out then
	// (refilled in ascending order, not sorted).
	if a, b := add(100), add(101); a != 3 || b != 2 {
		t.Fatalf("new records after restore got %d, %d; want 3, 2", a, b)
	}
	// A reset restores again (Java's resetToLastPrepareForNextCycle): the
	// same order.
	restored.ResetToLastPrepareForNextCycle()
	if got := []int32{add(4), add(1), add(100), add(101)}; !slices.Equal(got, []int32{4, 1, 3, 2}) {
		t.Fatalf("after a reset, ordinals %v; want [4 1 3 2]", got)
	}
	state = cycle(t, restored, state)
	// Later cycles fill holes smallest first.
	add(4)
	state = cycle(t, restored, state) // ordinal 4; holes at 0 to 3
	if got := []int32{add(4), add(7), add(8)}; !slices.Equal(got, []int32{4, 0, 1}) {
		t.Fatalf("in a later cycle, ordinals %v; want [4 0 1]", got)
	}
	cycle(t, restored, state)
}

func TestHeaderTagsInBlobs(t *testing.T) {
	s := must(schema.Object("T", []schema.Field{{Name: "v", Type: schema.Int}}))
	e := write.New()
	if err := e.AddType(s); err != nil {
		t.Fatal(err)
	}
	e.SetHeaderTags(map[string]string{"a": "1", "b": "2"})
	_, _ = e.Add("T", write.Record{"v": int32(1)})
	first := cycle(t, e, nil)
	if first.Header.HeaderTags["a"] != "1" || first.Header.HeaderTags["b"] != "2" {
		t.Fatalf("snapshot tags = %v", first.Header.HeaderTags)
	}
	e.SetHeaderTag("a", "changed")
	e.DeleteHeaderTag("b")
	_, _ = e.Add("T", write.Record{"v": int32(2)})
	var delta, reverse bytes.Buffer
	if err := e.WriteDelta(&delta); err != nil {
		t.Fatal(err)
	}
	if err := e.WriteReverseDelta(&reverse); err != nil {
		t.Fatal(err)
	}
	if err := first.ApplyDelta(&delta); err != nil {
		t.Fatal(err)
	}
	if got := first.Header.HeaderTags; got["a"] != "changed" || got["b"] != "" {
		t.Fatalf("delta tags = %v", got)
	}
	if err := first.ApplyDelta(&reverse); err != nil {
		t.Fatal(err)
	}
	if got := first.Header.HeaderTags; got["a"] != "1" || got["b"] != "2" {
		t.Fatalf("reverse delta tags = %v, want the previous state's", got)
	}
	var header bytes.Buffer
	if err := e.WriteHeader(&header); err != nil {
		t.Fatal(err)
	}
	r := bytes.NewReader(header.Bytes())
	h, err := blob.ReadHeader(r)
	if err != nil {
		t.Fatalf("header blob does not read as a header: %v", err)
	}
	if h.HeaderTags["a"] != "changed" || len(h.Schemas) != 1 {
		t.Fatalf("header blob = %+v", h)
	}
	if n, err := r.ReadByte(); err != nil || n != 1 || r.Len() != 0 {
		t.Fatalf("header blob ends with %d (%v) and %d more bytes; want the type count 1", n, err, r.Len())
	}
}

func TestRegistrationErrors(t *testing.T) {
	e := write.New()
	s := must(schema.Object("T", []schema.Field{{Name: "v", Type: schema.Int}}))
	if err := e.AddType(s); err != nil {
		t.Fatal(err)
	}
	if err := e.AddType(s); err != nil {
		t.Fatalf("registering the same schema again: %v", err)
	}
	other := must(schema.Object("T", []schema.Field{{Name: "w", Type: schema.Int}}))
	if err := e.AddType(other); err == nil {
		t.Fatalf("a different schema under the same name was accepted")
	}
	if _, err := e.Add("Missing", write.Record{}); err == nil {
		t.Fatalf("a record of an unregistered type was accepted")
	}
	if _, err := e.Add("T", write.Record{"nope": 1}); err == nil {
		t.Fatalf("an unknown field was accepted")
	}
	if _, err := e.Add("T", write.Record{"v": "text"}); err == nil {
		t.Fatalf("a string for an int field was accepted")
	}
	r, _ := e.NewObjectRecord("T")
	r.SetString("v", "x")
	if _, err := e.AddObject(r); err == nil {
		t.Fatalf("a record with a mistyped field was accepted")
	}
}

// A producer can reserve an ordinal and then drop it in the same cycle.
// The declared maximum can then exceed every record in either state.
func TestRoundTripWithTrailingHole(t *testing.T) {
	for _, shards := range []int32{1, 4} {
		e := write.New()
		s := must(schema.Object("T", []schema.Field{{Name: "id", Type: schema.Int}}))
		if err := e.AddTypeWithShards(s, shards); err != nil {
			t.Fatal(err)
		}
		add := func(n int32) {
			if _, err := e.Add("T", write.Record{"id": n}); err != nil {
				t.Fatal(err)
			}
		}
		add(0)
		state := readBytes(t, snapshotBytes(t, e))
		e.PrepareForNextCycle()
		add(0)
		add(1)
		add(2)
		if err := e.RemoveOrdinalFromThisCycle("T", 2); err != nil {
			t.Fatal(err)
		}
		after := readBytes(t, snapshotBytes(t, e))
		var forward, reverse bytes.Buffer
		if err := e.WriteDelta(&forward); err != nil {
			t.Fatal(err)
		}
		if err := e.WriteReverseDelta(&reverse); err != nil {
			t.Fatal(err)
		}
		if err := state.ApplyDelta(&forward); err != nil {
			t.Fatal(err)
		}
		if !slices.Equal(populated(t, state, "T"), populated(t, after, "T")) ||
			state.Types[0].Object.MaxOrdinal != after.Types[0].Object.MaxOrdinal {
			t.Fatal("forward delta disagrees with snapshot")
		}
		if err := state.ApplyDelta(&reverse); err != nil {
			t.Fatal(err)
		}
		if got := populated(t, state, "T"); !slices.Equal(got, []int32{0}) {
			t.Fatalf("after reverse: %v", got)
		}
	}
}
