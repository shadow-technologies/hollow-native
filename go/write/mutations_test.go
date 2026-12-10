// SPDX-License-Identifier: Apache-2.0

package write_test

import (
	"slices"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// showEngine has a type keyed through a reference (title -> String.value)
// whose records own a set and a map of strings.
func showEngine(t *testing.T) *write.Engine {
	t.Helper()
	e := write.New()
	for _, s := range []schema.Schema{
		must(schema.Object("String", []schema.Field{{Name: "value", Type: schema.String}})),
		must(schema.Set("SetOfString", "String")),
		must(schema.Map("MapOfStringToString", "String", "String")),
		must(schema.Object("Show", []schema.Field{
			{Name: "title", Type: schema.Reference, ReferencedType: "String"},
			{Name: "genres", Type: schema.Reference, ReferencedType: "SetOfString"},
			{Name: "attrs", Type: schema.Reference, ReferencedType: "MapOfStringToString"},
		}, "title")),
	} {
		if err := e.AddType(s); err != nil {
			t.Fatal(err)
		}
	}
	return e
}

func flatShow(t *testing.T, e *write.Engine, title string, genres []string, attrs map[string]string) *write.FlatRecord {
	t.Helper()
	w := write.NewFlatRecordWriter(e)
	str := func(v string) write.Ref {
		r, _ := w.NewObjectRecord("String")
		r.SetString("value", v)
		o, err := w.AddObject(r)
		if err != nil {
			t.Fatal(err)
		}
		return write.Ref(o)
	}
	var refs []write.Ref
	for _, g := range genres {
		refs = append(refs, str(g))
	}
	set, err := w.AddSet("SetOfString", refs)
	if err != nil {
		t.Fatal(err)
	}
	var entries []write.MapEntry
	for k, v := range attrs {
		entries = append(entries, write.MapEntry{Key: str(k), Value: str(v)})
	}
	m, err := w.AddMap("MapOfStringToString", entries)
	if err != nil {
		t.Fatal(err)
	}
	show, _ := w.NewObjectRecord("Show")
	show.SetReference("title", int32(str(title)))
	show.SetReference("genres", set)
	show.SetReference("attrs", m)
	if _, err := w.AddObject(show); err != nil {
		t.Fatal(err)
	}
	f, err := w.Generate()
	if err != nil {
		t.Fatal(err)
	}
	return f
}

func strings_(t *testing.T, state *read.Engine) []string {
	t.Helper()
	st, _ := state.Type("String")
	var out []string
	for o := range st.Object.Ordinals() {
		v, _ := st.Object.ReadString(o, "value")
		out = append(out, v)
	}
	slices.Sort(out)
	return out
}

func TestApplyMutationsRemovesExclusiveReferencesOnly(t *testing.T) {
	e := showEngine(t)
	m := e.NewMutations()
	for _, f := range []*write.FlatRecord{
		flatShow(t, e, "A", []string{"x", "shared"}, map[string]string{"k": "v"}),
		flatShow(t, e, "B", []string{"shared"}, map[string]string{"k": "w"}),
	} {
		if err := m.AddOrModify(f); err != nil {
			t.Fatal(err)
		}
	}
	if err := e.ApplyMutations(m); err != nil {
		t.Fatal(err)
	}
	state := cycle(t, e, nil)
	if got := strings_(t, state); !slices.Equal(got, []string{"A", "B", "k", "shared", "v", "w", "x"}) {
		t.Fatalf("version 1 strings %v", got)
	}

	// Delete A by its key, which goes through the title reference: A's
	// title, its own genre "x", its map and the value "v" go; "shared" and
	// "k" stay, as B references them.
	m = e.NewMutations()
	if err := m.Delete(write.RecordKey{Type: "Show", Key: []any{"A"}}); err != nil {
		t.Fatal(err)
	}
	if removed, added := m.Counts(); removed != 1 || added != 0 || m.Len() != 1 {
		t.Fatalf("counts %d/%d", removed, added)
	}
	if err := e.ApplyMutations(m); err != nil {
		t.Fatal(err)
	}
	state = cycle(t, e, state)
	if got := strings_(t, state); !slices.Equal(got, []string{"B", "k", "shared", "w"}) {
		t.Fatalf("version 2 strings %v", got)
	}
	shows, _ := state.Type("Show")
	sets, _ := state.Type("SetOfString")
	maps, _ := state.Type("MapOfStringToString")
	if shows.Object.PopulatedCount() != 1 || sets.Set.PopulatedCount() != 1 || maps.Map.PopulatedCount() != 1 {
		t.Fatalf("shows %d, sets %d, maps %d", shows.Object.PopulatedCount(), sets.Set.PopulatedCount(), maps.Map.PopulatedCount())
	}

	// Modify B: the record replacing it shares nothing with the old one.
	m = e.NewMutations()
	if err := m.AddOrModify(flatShow(t, e, "B", []string{"new"}, nil)); err != nil {
		t.Fatal(err)
	}
	if err := e.ApplyMutations(m); err != nil {
		t.Fatal(err)
	}
	state = cycle(t, e, state)
	if got := strings_(t, state); !slices.Equal(got, []string{"B", "new"}) {
		t.Fatalf("version 3 strings %v", got)
	}
}

func TestMutationsReplaceEarlierChanges(t *testing.T) {
	e := showEngine(t)
	m := e.NewMutations()
	a1 := flatShow(t, e, "A", []string{"one"}, nil)
	a2 := flatShow(t, e, "A", []string{"two"}, nil)
	if err := m.AddOrModify(a1); err != nil {
		t.Fatal(err)
	}
	if err := m.AddIfAbsent(a2); err != nil { // the key already changed: ignored
		t.Fatal(err)
	}
	if err := m.AddOrModify(a2); err != nil { // replaces a1
		t.Fatal(err)
	}
	if m.Len() != 1 {
		t.Fatalf("Len() = %d", m.Len())
	}
	if err := e.ApplyMutations(m); err != nil {
		t.Fatal(err)
	}
	state := cycle(t, e, nil)
	if got := strings_(t, state); !slices.Equal(got, []string{"A", "two"}) {
		t.Fatalf("strings %v", got)
	}
	m = e.NewMutations()
	if err := m.AddOrModify(a1); err != nil {
		t.Fatal(err)
	}
	if err := m.DeleteRecord(a1); err != nil { // a later delete wins
		t.Fatal(err)
	}
	if err := e.ApplyMutations(m); err != nil {
		t.Fatal(err)
	}
	if state = cycle(t, e, state); len(strings_(t, state)) != 0 {
		t.Fatalf("strings left %v", strings_(t, state))
	}
	other := write.New()
	if err := other.ApplyMutations(e.NewMutations()); err == nil {
		t.Fatalf("mutations of another engine were applied")
	}
	if err := e.NewMutations().Delete(write.RecordKey{Type: "Show", Key: []any{"a", "b"}}); err == nil {
		t.Fatalf("a key with too many values was accepted")
	}
	if err := e.NewMutations().Delete(write.RecordKey{Type: "SetOfString", Key: []any{"a"}}); err == nil {
		t.Fatalf("a key of a set type was accepted")
	}
}

// TestCompactorRewritesCollections compacts String and checks the sets and
// maps that reference moved strings are rewritten into the same data.
func TestCompactorRewritesCollections(t *testing.T) {
	e := showEngine(t)
	add := func(title string, genres []string, attrs map[string]string) {
		if _, err := e.AddFlatRecord(flatShow(t, e, title, genres, attrs)); err != nil {
			t.Fatal(err)
		}
	}
	var titles []string
	for i := range 30 {
		titles = append(titles, string(rune('a'+i%26))+string(rune('A'+i/26)))
	}
	for _, title := range titles {
		add(title, []string{"g-" + title, "common"}, map[string]string{"k-" + title: "v-" + title})
	}
	state := cycle(t, e, nil)
	for _, title := range titles[20:] {
		add(title, []string{"g-" + title, "common"}, map[string]string{"k-" + title: "v-" + title})
	}
	state = cycle(t, e, state)
	before := strings_(t, state)

	c, err := write.NewCompactor(e, state, write.CompactionConfig{})
	if err != nil {
		t.Fatal(err)
	}
	if !c.NeedsCompaction() {
		t.Fatalf("no compaction needed with 80 of 121 strings gone")
	}
	remap, err := c.Compact()
	if err != nil {
		t.Fatal(err)
	}
	if len(remap["String"]) == 0 || len(remap["SetOfString"]) == 0 || len(remap["MapOfStringToString"]) == 0 || len(remap["Show"]) == 0 {
		t.Fatalf("remap = %v", remap)
	}
	state = cycle(t, e, state)
	if got := strings_(t, state); !slices.Equal(got, before) {
		t.Fatalf("compaction changed the strings")
	}
	st, _ := state.Type("String")
	n := st.Object.PopulatedCount()
	for o := range st.Object.Ordinals() {
		if int(o) >= n {
			t.Fatalf("string at ordinal %d of %d after compaction", o, n)
		}
	}
	// Every show still sees its own genres and attributes.
	shows, _ := state.Type("Show")
	sets, _ := state.Type("SetOfString")
	maps, _ := state.Type("MapOfStringToString")
	for o := range shows.Object.Ordinals() {
		tr, _ := shows.Object.ReadOrdinal(o, "title")
		title, _ := st.Object.ReadString(tr, "value")
		gr, _ := shows.Object.ReadOrdinal(o, "genres")
		var genres []string
		for _, el := range sets.Set.Elements(gr) {
			v, _ := st.Object.ReadString(el, "value")
			genres = append(genres, v)
		}
		slices.Sort(genres)
		if !slices.Equal(genres, []string{"common", "g-" + title}) {
			t.Fatalf("show %s genres %v", title, genres)
		}
		ar, _ := shows.Object.ReadOrdinal(o, "attrs")
		for _, en := range maps.Map.Entries(ar) {
			k, _ := st.Object.ReadString(en.KeyOrdinal, "value")
			v, _ := st.Object.ReadString(en.ValueOrdinal, "value")
			if k != "k-"+title || v != "v-"+title {
				t.Fatalf("show %s attrs %s=%s", title, k, v)
			}
		}
	}
	// A compactor serves one cycle: its read state is now stale.
	if _, err := c.Compact(); err == nil {
		t.Fatalf("a used compactor compacted again")
	}
}

// ApplyMutationsWithPriorState traverses the prior read state when its data
// model differs from the engine's (here Show gained a field). Over the same
// records it removes exactly what the engine's own traversal removes, for
// objects, sets and maps alike.
func TestApplyMutationsWithPriorStateMatchesTheEngineTraversal(t *testing.T) {
	e := showEngine(t)
	m := e.NewMutations()
	for _, f := range []*write.FlatRecord{
		flatShow(t, e, "A", []string{"x", "shared"}, map[string]string{"k": "v", "only-a": "shared"}),
		flatShow(t, e, "B", []string{"shared"}, map[string]string{"k": "w"}),
		flatShow(t, e, "C", []string{"x"}, nil),
	} {
		if err := m.AddOrModify(f); err != nil {
			t.Fatal(err)
		}
	}
	if err := e.ApplyMutations(m); err != nil {
		t.Fatal(err)
	}
	prior := cycle(t, e, nil)

	grown := write.New()
	for _, s := range e.Schemas() {
		if s.Name == "Show" {
			s.Fields = append(slices.Clone(s.Fields), schema.Field{Name: "rank", Type: schema.Int})
		}
		if err := grown.AddType(s); err != nil {
			t.Fatal(err)
		}
	}
	if err := grown.RestoreFrom(*prior); err != nil {
		t.Fatal(err)
	}
	for _, apply := range []struct {
		name   string
		engine *write.Engine
	}{
		{"engine traversal", e},
		{"prior-state traversal", grown},
	} {
		apply.engine.PrepareForNextCycle()
		m := apply.engine.NewMutations()
		if err := m.Delete(write.RecordKey{Type: "Show", Key: []any{"A"}}); err != nil {
			t.Fatal(err)
		}
		if err := apply.engine.ApplyMutationsWithPriorState(m, prior); err != nil {
			t.Fatal(err)
		}
		state := snapshot(t, apply.engine)
		if got := strings_(t, state); !slices.Equal(got, []string{"B", "C", "k", "shared", "w", "x"}) {
			t.Fatalf("%s: strings %v", apply.name, got)
		}
		shows, _ := state.Type("Show")
		sets, _ := state.Type("SetOfString")
		maps, _ := state.Type("MapOfStringToString")
		if shows.Object.PopulatedCount() != 2 || sets.Set.PopulatedCount() != 2 || maps.Map.PopulatedCount() != 2 {
			t.Fatalf("%s: shows %d, sets %d, maps %d", apply.name, shows.Object.PopulatedCount(), sets.Set.PopulatedCount(), maps.Map.PopulatedCount())
		}
	}
}
