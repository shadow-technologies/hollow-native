// SPDX-License-Identifier: Apache-2.0

package history_test

import (
	"bytes"
	"math"
	"slices"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/diff"
	"github.com/shadow-technologies/hollow-native/go/history"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func modelState(t *testing.T, model string, records map[string][]write.Record) read.Engine {
	t.Helper()
	types, err := schema.ParseAll(model)
	if err != nil {
		t.Fatal(err)
	}
	return schemaState(t, types, records)
}

func schemaState(t *testing.T, types []schema.Schema, records map[string][]write.Record) read.Engine {
	t.Helper()
	w := write.New()
	for _, typ := range types {
		if err := w.AddType(typ); err != nil {
			t.Fatal(err)
		}
	}
	for name, group := range records {
		for _, record := range group {
			if _, err := w.Add(name, record); err != nil {
				t.Fatal(err)
			}
		}
	}
	var data bytes.Buffer
	if err := w.WriteSnapshot(&data); err != nil {
		t.Fatal(err)
	}
	state, err := read.ReadSnapshot(&data)
	if err != nil {
		t.Fatal(err)
	}
	return state
}

func TestDuplicateKeysConsumeDistinctOrdinals(t *testing.T) {
	first := Movie{1, "first", 1999}
	second := Movie{1, "second", 2000}
	third := Movie{1, "third", 2001}
	before := stateOf(first, second, third)
	if changes := diff.Objects(before, before).TypeChanges; len(changes) != 0 {
		t.Fatalf("self comparison reports changes: %+v", changes)
	}
	after := stateOf(first, Movie{1, "changed", 2000})
	change, err := history.DiffObjects(before, after, "Movie")
	if err != nil || len(change.Modified) != 1 || !slices.Equal(change.Removed, []int32{2}) || len(change.Added) != 0 {
		t.Fatalf("duplicate keys: %+v, %v", change, err)
	}
	if m := change.Modified[0]; m.Before != 1 || m.After != 1 || !slices.Equal(m.Fields, []string{"title"}) {
		t.Fatalf("second pair: %+v", m)
	}
	reverse, err := history.DiffObjects(after, before, "Movie")
	if err != nil || len(reverse.Modified) != 1 || !slices.Equal(reverse.Added, []int32{2}) || len(reverse.Removed) != 0 {
		t.Fatalf("reverse: %+v, %v", reverse, err)
	}
}

func TestContentMatchesByFieldNameAndIgnoresNulls(t *testing.T) {
	const root = "Root @PrimaryKey(id) { int id; Child child; } "
	data := map[string][]write.Record{
		"Root":  {{"id": int32(7), "child": write.Ref(0)}},
		"Child": {{"a": "x", "b": int32(4)}},
	}
	old := modelState(t, root+"Child { string a; int b; }", data)
	for _, model := range []string{"Child { int b; string a; }", "Child { string a; int b; long extra; }"} {
		newer := modelState(t, root+model, data)
		if changes := diff.Objects(old, newer).TypeChanges; len(changes) != 0 {
			t.Errorf("%s: child and parent differ: %+v", model, changes)
		}
	}
	data["Child"][0]["extra"] = int64(0)
	newer := modelState(t, root+"Child { int b; long extra; string a; }", data)
	if changes := diff.Objects(old, newer).TypeChanges; len(changes) != 2 {
		t.Fatalf("a non-null addition must change both child and parent: %+v", changes)
	}
}

func TestKeyDistinguishesUnreachableNullAndNaN(t *testing.T) {
	const model = "A @PrimaryKey(k.id, tag) { K k; bytes tag; int n; } K { double id; }"
	makeState := func(n int32, reachable bool) read.Engine {
		records := map[string][]write.Record{"A": {{"n": n, "tag": []byte{0, 1}}}}
		if reachable {
			records["K"] = []write.Record{{}, {"id": math.NaN()}}
			records["A"][0]["k"] = write.Ref(0)
			records["A"] = append(records["A"], write.Record{"k": write.Ref(1), "tag": []byte{0, 1}, "n": int32(5)})
			if n == 2 {
				slices.Reverse(records["A"])
			}
		}
		return modelState(t, model, records)
	}
	change, err := history.DiffObjects(makeState(1, false), makeState(2, false), "A")
	if err != nil || len(change.MatchedBy) != 0 || len(change.Added) != 1 || len(change.Removed) != 1 {
		t.Fatalf("unreachable key should force content comparison: %+v, %v", change, err)
	}
	change, err = history.DiffObjects(makeState(1, true), makeState(2, true), "A")
	if err != nil || len(change.MatchedBy) != 2 || len(change.Modified) != 1 || len(change.Added)+len(change.Removed) != 0 {
		t.Fatalf("nullable key: %+v, %v", change, err)
	}
	if m := change.Modified[0]; m.Before != 0 || m.After != 1 || !slices.Equal(m.Fields, []string{"n"}) {
		t.Fatalf("null and NaN must match separately: %+v", m)
	}
}

func TestExpandedKeyAndExplicitOrdinal(t *testing.T) {
	const model = "A @PrimaryKey(k) { K k; int n; } K { string value; }"
	makeState := func(reversed bool, path string) read.Engine {
		types, err := schema.ParseAll(model)
		if err != nil {
			t.Fatal(err)
		}
		types[0].PrimaryKey = []string{path}
		keys := []write.Record{{"value": "a\x00b"}, {"value": "a"}}
		if reversed {
			slices.Reverse(keys)
		}
		return schemaState(t, types, map[string][]write.Record{
			"K": keys,
			"A": {{"k": write.Ref(0), "n": int32(7)}, {"k": write.Ref(1), "n": int32(8)}},
		})
	}
	before := makeState(false, "k")
	check := func(path string, wantAfter int32, wantField string) {
		t.Helper()
		change, err := history.DiffObjects(before, makeState(true, path), "A")
		if err != nil || len(change.Modified) != 2 || len(change.Added)+len(change.Removed) != 0 {
			t.Fatalf("key comparison: %+v, %v", change, err)
		}
		if m := change.Modified[0]; m.Before != 0 || m.After != wantAfter || !slices.Equal(m.Fields, []string{wantField}) {
			t.Fatalf("first pair: %+v, want after %d and changed %q", m, wantAfter, wantField)
		}
	}
	check("k", 1, "n")
	// A path ending in ! stops before expanding K.value.
	check("k!", 0, "k")
}
