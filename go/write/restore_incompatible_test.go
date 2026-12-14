// SPDX-License-Identifier: Apache-2.0

package write_test

import (
	"errors"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// A field that keeps its name and changes its type cannot be carried over
// by a restore. Java refuses it (HollowObjectSchema.findCommonSchema throws
// IncompatibleSchemaException from HollowTypeWriteState.restoreFrom); the
// engine did restore such a field as null, which made every record of the
// type differ from the one a producer adds next.
func TestRestoreRefusesAFieldOfAnotherType(t *testing.T) {
	str := must(schema.Object("String", []schema.Field{{Name: "value", Type: schema.String}}))
	name := must(schema.Object("Name", []schema.Field{{Name: "value", Type: schema.String}}))
	old := must(schema.Object("T", []schema.Field{
		{Name: "id", Type: schema.Int},
		{Name: "v", Type: schema.Int},
		{Name: "ref", Type: schema.Reference, ReferencedType: "String"},
	}))
	source := engineWith(t, str, name, old)
	ref, err := source.Add("String", write.Record{"value": "a"})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := source.Add("T", write.Record{"id": int32(1), "v": int32(7), "ref": write.Ref(ref)}); err != nil {
		t.Fatal(err)
	}
	state := readBytes(t, snapshotBytes(t, source))

	for label, tc := range map[string]struct {
		fields []schema.Field
		want   string
	}{
		"a scalar of another type": {
			fields: []schema.Field{{Name: "id", Type: schema.Int}, {Name: "v", Type: schema.Long}, {Name: "ref", Type: schema.Reference, ReferencedType: "String"}},
			want:   "field v is long in the engine and int in the read state",
		},
		"a reference to another type": {
			fields: []schema.Field{{Name: "id", Type: schema.Int}, {Name: "v", Type: schema.Int}, {Name: "ref", Type: schema.Reference, ReferencedType: "Name"}},
			want:   "field ref is Name in the engine and String in the read state",
		},
	} {
		t.Run(label, func(t *testing.T) {
			e := engineWith(t, str, name, must(schema.Object("T", tc.fields)))
			err := e.RestoreFrom(*state)
			if !errors.Is(err, write.ErrIncompatibleSchema) {
				t.Fatalf("RestoreFrom() error = %v, want one wrapping write.ErrIncompatibleSchema", err)
			}
			if !strings.Contains(err.Error(), tc.want) {
				t.Fatalf("RestoreFrom() error = %q, want it to say %q", err, tc.want)
			}
			// Nothing was restored: the engine can still be restored from
			// a state it is compatible with, or used empty.
			if _, err := e.Add("T", write.Record{"id": int32(1)}); err != nil {
				t.Fatalf("Add() after a refused restore: %v", err)
			}
		})
	}

	// A field the read state lacks, and one it has that the engine lacks,
	// are not incompatible: the restore goes through as before.
	grown := engineWith(t, str, name, must(schema.Object("T", []schema.Field{
		{Name: "id", Type: schema.Int},
		{Name: "v", Type: schema.Int},
		{Name: "added", Type: schema.Long},
	})))
	if err := grown.RestoreFrom(*state); err != nil {
		t.Fatalf("RestoreFrom() with an added and a dropped field: %v", err)
	}
}

// A kind mismatch late in the schema must not leave earlier types seeded.
// A caller can retry with a compatible snapshot on the same empty engine.
func TestRestoreKindMismatchLeavesEngineEmpty(t *testing.T) {
	a := must(schema.Object("A", []schema.Field{{Name: "id", Type: schema.Int}}))
	b := must(schema.Object("B", []schema.Field{{Name: "id", Type: schema.Int}}))
	list := must(schema.List("B", "A"))
	snapshot := func(second schema.Schema) read.Engine {
		e := engineWith(t, a, second)
		if _, err := e.Add("A", write.Record{"id": int32(7)}); err != nil {
			t.Fatal(err)
		}
		return *readBytes(t, snapshotBytes(t, e))
	}
	e := engineWith(t, a, list)
	if err := e.RestoreFrom(snapshot(b)); err == nil {
		t.Fatal("restored a list from an object")
	}
	if err := e.RestoreFrom(snapshot(list)); err != nil {
		t.Fatalf("retry with matching schemas: %v", err)
	}
}
