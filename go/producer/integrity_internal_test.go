// SPDX-License-Identifier: Apache-2.0

package producer

import (
	"bytes"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/checksum"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// stateOf writes a snapshot of the given types, calling add to fill them,
// and reads it back.
func stateOf(t *testing.T, schemas []schema.Schema, add func(e *write.Engine)) *read.Engine {
	t.Helper()
	e := write.New()
	for _, s := range schemas {
		if err := e.AddType(s); err != nil {
			t.Fatal(err)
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
	return &state
}

func mustSchema(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}

// The integrity check compares states over what they have in common, as
// Java's HollowChecksum.forStateEngineWithCommonSchemas does: an object
// type whose schema gained or lost a field is compared over the fields both
// schemas have, so a delta that got those fields wrong fails the check.
// Before, such a type was left out of the check altogether.
func TestIntegrityChecksumCoversTheCommonFieldsOfAChangedObjectType(t *testing.T) {
	a := mustSchema(schema.Object("A", []schema.Field{{Name: "v", Type: schema.Int}}))
	o := mustSchema(schema.Object("O", []schema.Field{
		{Name: "r", Type: schema.Reference, ReferencedType: "A"},
		{Name: "n", Type: schema.Int},
	}))
	fill := func(n int32) func(e *write.Engine) {
		return func(e *write.Engine) {
			r, _ := e.Add("A", write.Record{"v": int32(1)})
			if _, err := e.Add("O", write.Record{"r": write.Ref(r), "n": n}); err != nil {
				t.Fatal(err)
			}
		}
	}
	ours := stateOf(t, []schema.Schema{a, o}, fill(7))
	grownO := o
	grownO.Fields = append(append([]schema.Field(nil), o.Fields...), schema.Field{Name: "extra", Type: schema.Long})
	grown := stateOf(t, []schema.Schema{a, grownO}, nil)
	// Every field of ours is common with the grown model: the whole state
	// is covered.
	if got, want := commonChecksum(ours, grown), checksum.ForEngine(*ours); got != want {
		t.Errorf("against a grown model: checksum %d, want the full checksum %d", got, want)
	}
	// A state that differs in a common field of the changed type differs
	// in the checksum.
	other := stateOf(t, []schema.Schema{a, o}, fill(8))
	if commonChecksum(ours, grown) == commonChecksum(other, grown) {
		t.Errorf("states that differ in O.n have the same checksum against a grown model")
	}
}
