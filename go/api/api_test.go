// SPDX-License-Identifier: Apache-2.0

package api

import (
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

func TestBindFields(t *testing.T) {
	s, err := schema.Object("T", []schema.Field{{Name: "a", Type: schema.Int}, {Name: "b", Type: schema.Long}})
	if err != nil {
		t.Fatal(err)
	}
	state := &read.ObjectState{Schema: s}
	dst := make([]int, 3)
	BindFields(state, []Field{{"b", schema.Long}, {"a", schema.Long}, {"c", schema.Int}}, dst)
	if dst[0] != 1 || dst[1] != -1 || dst[2] != -1 {
		t.Fatalf("BindFields = %v, want [1 -1 -1]", dst)
	}
}

func TestMissingTypesReadEmpty(t *testing.T) {
	b := NewBinder(read.Engine{})
	o := b.Object("X")
	if o.IsPopulated(0) || o.PopulatedCount() != 0 {
		t.Fatal("missing object type has records")
	}
	if _, ok := o.ReadLongByIndex(0, -1); ok {
		t.Fatal("missing object type reads a value")
	}
	if b.List("L").Size(0) != 0 || b.Set("S").Size(0) != 0 || b.Map("M").Size(0) != 0 {
		t.Fatal("missing collection type has elements")
	}
	if b.Set("S").HashKey() != nil || b.Map("M").HashKey() != nil {
		t.Fatal("missing collection type has a hash key")
	}
	if _, ok := b.Set("S").FindElementFunc(0, 0, func(int32) bool { return true }); ok {
		t.Fatal("found an element in a missing set")
	}
}

type fakeAPI struct{ engine read.Engine }

func (a *fakeAPI) Engine() read.Engine { return a.engine }

func TestStaticBinding(t *testing.T) {
	a := &fakeAPI{}
	b := Static(a)
	if b.Current() != a || b.Consumer() != nil {
		t.Fatal("static binding")
	}
	b.Close()
	got := b.lookup(func() {})
	if got != a {
		t.Fatal("lookup on a static binding")
	}
}
