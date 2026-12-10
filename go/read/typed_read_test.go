// SPDX-License-Identifier: Apache-2.0

package read_test

import (
	"bytes"
	"fmt"
	"reflect"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// The by-name readers never reinterpret a field of another type: reading a
// LONG with ReadInt, say, reports ok=false instead of a meaningless value.
func TestByNameReadersCheckTheFieldType(t *testing.T) {
	s := must(schema.Object("Rec", []schema.Field{
		{Name: "ref", Type: schema.Reference, ReferencedType: "Rec"},
		{Name: "i", Type: schema.Int},
		{Name: "l", Type: schema.Long},
		{Name: "b", Type: schema.Boolean},
		{Name: "f", Type: schema.Float},
		{Name: "d", Type: schema.Double},
		{Name: "s", Type: schema.String},
		{Name: "y", Type: schema.Bytes},
	}))
	w := write.New()
	if err := w.AddType(s); err != nil {
		t.Fatal(err)
	}
	ordinal, err := w.Add("Rec", write.Record{
		"ref": int32(0), "i": int32(-7), "l": int64(1) << 40, "b": true,
		"f": float32(1.5), "d": 2.25, "s": "text", "y": []byte{1, 2},
	})
	if err != nil {
		t.Fatal(err)
	}
	var blob bytes.Buffer
	if err := w.WriteSnapshot(&blob); err != nil {
		t.Fatal(err)
	}
	e, err := read.ReadSnapshot(&blob)
	if err != nil {
		t.Fatal(err)
	}
	rec, _ := e.Type("Rec")
	o := rec.Object

	// Each reader, the one field of its type, and whether a read succeeded.
	readers := map[string]func(field string) bool{
		"ref": func(f string) bool { v, ok := o.ReadOrdinal(ordinal, f); return ok && (f != "ref" || v == 0) },
		"i":   func(f string) bool { v, ok := o.ReadInt(ordinal, f); return ok && (f != "i" || v == -7) },
		"l":   func(f string) bool { v, ok := o.ReadLong(ordinal, f); return ok && (f != "l" || v == 1<<40) },
		"b":   func(f string) bool { v, ok := o.ReadBool(ordinal, f); return ok && (f != "b" || v) },
		"f":   func(f string) bool { v, ok := o.ReadFloat(ordinal, f); return ok && (f != "f" || v == 1.5) },
		"d":   func(f string) bool { v, ok := o.ReadDouble(ordinal, f); return ok && (f != "d" || v == 2.25) },
		"s":   func(f string) bool { v, ok := o.ReadString(ordinal, f); return ok && (f != "s" || v == "text") },
		"y": func(f string) bool {
			v, ok := o.ReadBytes(ordinal, f)
			return ok && (f != "y" || bytes.Equal(v, []byte{1, 2}))
		},
	}
	for own, readField := range readers {
		for _, f := range s.Fields {
			got := readField(f.Name)
			if want := f.Name == own; got != want {
				t.Errorf("reader of field %q on field %q (%v): ok = %v, want %v", own, f.Name, f.Type, got, want)
			}
		}
		if readField("missing") {
			t.Errorf("reader of field %q on a missing field: ok = true", own)
		}
	}
}

// byNameReaders are the by-name readers, by the field type each one reads.
var byNameReaders = []struct {
	typ  schema.FieldType
	read func(o *read.ObjectState, ordinal int32, field string) (any, bool)
}{
	{schema.Reference, func(o *read.ObjectState, ordinal int32, f string) (any, bool) {
		v, ok := o.ReadOrdinal(ordinal, f)
		return v, ok
	}},
	{schema.Int, func(o *read.ObjectState, ordinal int32, f string) (any, bool) {
		v, ok := o.ReadInt(ordinal, f)
		return v, ok
	}},
	{schema.Long, func(o *read.ObjectState, ordinal int32, f string) (any, bool) {
		v, ok := o.ReadLong(ordinal, f)
		return v, ok
	}},
	{schema.Boolean, func(o *read.ObjectState, ordinal int32, f string) (any, bool) {
		v, ok := o.ReadBool(ordinal, f)
		return v, ok
	}},
	{schema.Float, func(o *read.ObjectState, ordinal int32, f string) (any, bool) {
		v, ok := o.ReadFloat(ordinal, f)
		return v, ok
	}},
	{schema.Double, func(o *read.ObjectState, ordinal int32, f string) (any, bool) {
		v, ok := o.ReadDouble(ordinal, f)
		return v, ok
	}},
	{schema.String, func(o *read.ObjectState, ordinal int32, f string) (any, bool) {
		v, ok := o.ReadString(ordinal, f)
		return v, ok
	}},
	{schema.Bytes, func(o *read.ObjectState, ordinal int32, f string) (any, bool) {
		v, ok := o.ReadBytes(ordinal, f)
		return v, ok
	}},
}

// byNameTestFields returns n fields of every type in turn, with names of 1
// to 22 bytes; the longest share their first and last 10 bytes.
func byNameTestFields(n int) []schema.Field {
	types := []schema.FieldType{schema.Reference, schema.Int, schema.Long, schema.Boolean, schema.Float, schema.Double, schema.String, schema.Bytes}
	fields := make([]schema.Field, n)
	for i := range fields {
		var name string
		switch i % 5 {
		case 0:
			name = string(rune('a' + i/5))
		case 1:
			name = fmt.Sprintf("f%d", i)
		case 2:
			name = fmt.Sprintf("field%02d", i)
		case 3:
			name = fmt.Sprintf("someField%03d", i)
		case 4:
			name = fmt.Sprintf("aaaaaaaaaa%02daaaaaaaaaa", i)
		}
		fields[i] = schema.Field{Name: name, Type: types[i%len(types)]}
		if fields[i].Type == schema.Reference {
			fields[i].ReferencedType = "Rec"
		}
	}
	return fields
}

// byNameTestMissing are names no test schema has, among them names of the
// same length and the same first and last bytes as some that it has.
var byNameTestMissing = []string{"", "Z", "ZZ", "f9999", "field9999", "someField9999", "aaaaaaaaaa98aaaaaaaaaa", "aaaaaaaaaa", "aaaaaaaaaa04aaaaaaaaab", "baaaaaaaaa04aaaaaaaaaa"}

// byNameTestValue is the value field i holds in the record that sets every
// field, as both write.Record and its reader take it.
func byNameTestValue(f schema.Field, i int) any {
	switch f.Type {
	case schema.Reference:
		return int32(0)
	case schema.Int:
		return int32(-7 - i)
	case schema.Long:
		return int64(i) << 40
	case schema.Boolean:
		return i%2 == 0
	case schema.Float:
		return float32(i) + 0.5
	case schema.Double:
		return float64(i) + 0.25
	case schema.String:
		return "text of " + f.Name
	default:
		return []byte{byte(i), 2}
	}
}

// checkByNameReaders checks every by-name reader on every name of fields
// and of missing, at ordinal set (a record with every field set, which
// reads back as byNameTestValue), at ordinal null (every field null) and at
// an ordinal that is not populated. A reader reads only the fields of its
// type; fields not in o (filtered out) read like missing names.
func checkByNameReaders(t *testing.T, label string, o *read.ObjectState, fields []schema.Field, set, null int32, missing []string) {
	t.Helper()
	present := map[string]bool{}
	for _, f := range o.Schema.Fields {
		present[f.Name] = true
	}
	for _, r := range byNameReaders {
		for i, f := range fields {
			v, ok := r.read(o, set, f.Name)
			if want := r.typ == f.Type && present[f.Name]; ok != want {
				t.Errorf("%s: %s reader on %s field %q: ok = %v, want %v", label, r.typ, f.Type, f.Name, ok, want)
			} else if ok && !reflect.DeepEqual(v, byNameTestValue(f, i)) {
				t.Errorf("%s: %s reader on field %q = %v, want %v", label, r.typ, f.Name, v, byNameTestValue(f, i))
			}
			for _, ordinal := range []int32{null, o.MaxOrdinal + 1, -1} {
				if v, ok := r.read(o, ordinal, f.Name); ok {
					t.Errorf("%s: %s reader on field %q at ordinal %d = %v, want ok=false", label, r.typ, f.Name, ordinal, v)
				}
			}
		}
		for _, name := range missing {
			if v, ok := r.read(o, set, name); ok {
				t.Errorf("%s: %s reader on missing field %q = %v, want ok=false", label, r.typ, name, v)
			}
		}
	}
}

// Every by-name reader on narrow and wide types (wider types find fields
// another way), after a delta, with a filter, on a copy of a state with
// other fields, and on a state built by hand.
func TestByNameReaders(t *testing.T) {
	for _, width := range []int{1, 3, 8, 9, 40, 300} {
		fields := byNameTestFields(width)
		s := must(schema.Object("Rec", fields))
		full := write.Record{}
		for i, f := range fields {
			full[f.Name] = byNameTestValue(f, i)
		}
		w := write.New()
		if err := w.AddType(s); err != nil {
			t.Fatal(err)
		}
		set, err := w.Add("Rec", full)
		if err != nil {
			t.Fatal(err)
		}
		null, err := w.Add("Rec", write.Record{})
		if err != nil {
			t.Fatal(err)
		}
		var snapshot bytes.Buffer
		if err := w.WriteSnapshot(&snapshot); err != nil {
			t.Fatal(err)
		}

		e, err := read.ReadSnapshot(bytes.NewReader(snapshot.Bytes()))
		if err != nil {
			t.Fatal(err)
		}
		rec, _ := e.Type("Rec")
		label := fmt.Sprintf("%d fields", width)
		checkByNameReaders(t, label, rec.Object, fields, set, null, byNameTestMissing)

		// A copy whose fields are another slice is read by its own fields.
		view := *rec.Object
		view.Schema.Fields = append([]schema.Field(nil), view.Schema.Fields...)
		checkByNameReaders(t, label+", copy with its own fields", &view, fields, set, null, byNameTestMissing)
		checkByNameReaders(t, label+", state built by hand", &read.ObjectState{Schema: s, MaxOrdinal: -1}, nil, set, null, append(fieldNames(fields), byNameTestMissing...))

		// A delta that removes the null record and adds one that sets only
		// its INT and REFERENCE fields (which may take the null record's
		// ordinal).
		w.PrepareForNextCycle()
		if _, err := w.Add("Rec", full); err != nil {
			t.Fatal(err)
		}
		other := write.Record{}
		for i, f := range fields {
			switch f.Type {
			case schema.Int:
				other[f.Name] = int32(i)
			case schema.Reference:
				other[f.Name] = int32(1)
			}
		}
		added, err := w.Add("Rec", other)
		if err != nil {
			t.Fatal(err)
		}
		var delta bytes.Buffer
		if err := w.WriteDelta(&delta); err != nil {
			t.Fatal(err)
		}
		if err := e.ApplyDelta(bytes.NewReader(delta.Bytes())); err != nil {
			t.Fatal(err)
		}
		after, _ := e.Type("Rec")
		if after.Object == rec.Object {
			t.Fatalf("%s: the delta did not build a new state", label)
		}
		checkByNameReaders(t, label+", after a delta", after.Object, fields, set, -1, byNameTestMissing)
		for i, f := range fields {
			if f.Type == schema.Int {
				if v, ok := after.Object.ReadInt(added, f.Name); !ok || v != int32(i) {
					t.Errorf("%s, after a delta: ReadInt(%d, %q) = %d, %v; want %d, true", label, added, f.Name, v, ok, i)
				}
			}
		}

		// A filter that keeps every other field.
		var kept []string
		for i, f := range fields {
			if i%2 == 0 {
				kept = append(kept, f.Name)
			}
		}
		filtered, err := read.ReadSnapshotWithFilter(bytes.NewReader(snapshot.Bytes()), read.IncludeFields("Rec", kept...))
		if err != nil {
			t.Fatal(err)
		}
		frec, _ := filtered.Type("Rec")
		if got := len(frec.Object.Schema.Fields); got != len(kept) {
			t.Fatalf("%s, filtered: %d fields, want %d", label, got, len(kept))
		}
		checkByNameReaders(t, label+", filtered", frec.Object, fields, set, null, byNameTestMissing)
	}
}

func fieldNames(fields []schema.Field) []string {
	names := make([]string, len(fields))
	for i, f := range fields {
		names[i] = f.Name
	}
	return names
}
