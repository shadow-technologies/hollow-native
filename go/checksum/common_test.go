// SPDX-License-Identifier: Apache-2.0

package checksum

import (
	"bytes"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// commonModel is the data model checked, by type name.
func commonModel() map[string]schema.Schema {
	return map[string]schema.Schema{
		"A": must(schema.Object("A", []schema.Field{{Name: "v", Type: schema.Int}})),
		"B": must(schema.Object("B", []schema.Field{{Name: "v", Type: schema.Int}})),
		"L": must(schema.List("L", "A")),
		"S": must(schema.Set("S", "A", "v")),
		"M": must(schema.Map("M", "A", "A", "v")),
		"O": must(schema.Object("O", []schema.Field{
			{Name: "r", Type: schema.Reference, ReferencedType: "A"},
			{Name: "n", Type: schema.Int},
		})),
	}
}

// snapshotState writes the types of model, filled by add when not nil,
// and reads them back.
func snapshotState(t *testing.T, model map[string]schema.Schema, add func(e *write.Engine)) read.Engine {
	t.Helper()
	e := write.New()
	for _, name := range []string{"A", "B", "L", "S", "M", "O"} {
		if s, ok := model[name]; ok {
			if err := e.AddType(s); err != nil {
				t.Fatal(err)
			}
		}
	}
	if add != nil {
		add(e)
	}
	var buf bytes.Buffer
	if err := e.WriteSnapshot(&buf); err != nil {
		t.Fatal(err)
	}
	state, err := read.ReadSnapshot(&buf)
	if err != nil {
		t.Fatal(err)
	}
	return state
}

// The checksum over common schemas covers an object type over the fields
// both schemas have with the same type, as Java's does, and leaves out
// what Java refuses to compare (a list, set or map whose schemas differ, a
// type of another kind, an object field of another type), as Rust's does.
func TestTheChecksumLeavesOutWhatJavaRefusesToCompare(t *testing.T) {
	ours := snapshotState(t, commonModel(), func(e *write.Engine) {
		var a []write.Ref
		for v := range int32(5) {
			o, err := e.Add("A", write.Record{"v": v})
			if err != nil {
				t.Fatal(err)
			}
			a = append(a, write.Ref(o))
		}
		_, _ = e.Add("B", write.Record{"v": int32(9)})
		if _, err := e.AddList("L", []write.Ref{a[2], a[0], a[2]}); err != nil {
			t.Fatal(err)
		}
		if _, err := e.AddSet("S", a[1:4]); err != nil {
			t.Fatal(err)
		}
		if _, err := e.AddMap("M", []write.MapEntry{{Key: a[0], Value: a[4]}, {Key: a[3], Value: a[1]}}); err != nil {
			t.Fatal(err)
		}
		if _, err := e.Add("O", write.Record{"r": a[1], "n": int32(7)}); err != nil {
			t.Fatal(err)
		}
	})
	with := func(name string, s *schema.Schema) read.Engine {
		model := commonModel()
		if s == nil {
			delete(model, name)
		} else {
			model[name] = *s
		}
		return snapshotState(t, model, nil)
	}
	all := ForEngineWithCommonSchemas(ours, with("", nil)) // the whole model
	if all != ForEngine(ours) {
		t.Fatalf("against its own model: %d, ForEngine %d", all, ForEngine(ours))
	}
	o := commonModel()["O"]
	field := func(fields ...schema.Field) *schema.Schema {
		s := must(schema.Object("O", fields))
		return &s
	}
	n := schema.Field{Name: "n", Type: schema.Int}
	for _, c := range []struct {
		what    string
		name    string
		theirs  *schema.Schema
		without *schema.Schema // the same checksum as theirs
	}{
		{"a list of another element type", "L", ptr(must(schema.List("L", "B"))), nil},
		{"a set of another element type", "S", ptr(must(schema.Set("S", "B", "v"))), nil},
		{"a set without the hash key", "S", ptr(must(schema.Set("S", "A"))), nil},
		{"a map of another key type", "M", ptr(must(schema.Map("M", "B", "A", "v"))), nil},
		{"a map of another value type", "M", ptr(must(schema.Map("M", "A", "B", "v"))), nil},
		{"a map without the hash key", "M", ptr(must(schema.Map("M", "A", "A"))), nil},
		{"an object type that is a list", "B", ptr(must(schema.List("B", "A"))), nil},
		{"a list type that is an object", "L", ptr(must(schema.Object("L", []schema.Field{{Name: "v", Type: schema.Int}}))), nil},
		{"a reference to another type", "O", field(schema.Field{Name: "r", Type: schema.Reference, ReferencedType: "B"}, n), field(n)},
		{"a field of another type", "O", field(schema.Field{Name: "r", Type: schema.Long}, n), field(n)},
		{"a field fewer", "O", field(n), field(n)},
	} {
		got := ForEngineWithCommonSchemas(ours, with(c.name, c.theirs))
		want := ForEngineWithCommonSchemas(ours, with(c.name, c.without))
		if want == all {
			t.Errorf("%s: the case must leave something out", c.what)
		}
		if got != want {
			t.Errorf("%s: checksum %d, want %d", c.what, got, want)
		}
	}
	// A field more, in the other model: every field of ours is common.
	grown := o
	grown.Fields = append(append([]schema.Field(nil), o.Fields...), schema.Field{Name: "extra", Type: schema.String})
	if got := ForEngineWithCommonSchemas(ours, with("O", &grown)); got != all {
		t.Errorf("against a grown O: %d, want the full checksum %d", got, all)
	}
}

func ptr[T any](v T) *T { return &v }
