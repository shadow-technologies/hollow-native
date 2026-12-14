// SPDX-License-Identifier: Apache-2.0

package producer

import (
	"bytes"
	"context"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/checksum"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// Java's producer accepts the restore and checks shared collection schemas
// on the next publishing cycle, even if the collection has no records.
func TestCollectionSchemaIntegrity(t *testing.T) {
	for _, tc := range []struct {
		name, before, after string
		check, reject       bool
	}{
		{"list element", "Group List<A>;", "Group List<B>;", true, true},
		{"set element", "Group Set<A>;", "Group Set<B>;", true, true},
		{"map key", "Group Map<A,A>;", "Group Map<B,A>;", true, true},
		{"map value", "Group Map<A,A>;", "Group Map<A,B>;", true, true},
		{"add hash key", "Group Set<A>;", "Group Set<A> @HashKey(id);", true, true},
		{"drop hash key", "Group Map<A,B> @HashKey(id);", "Group Map<A,B>;", true, true},
		{"reorder hash key", "Group Set<A> @HashKey(id,alt);", "Group Set<A> @HashKey(alt,id);", true, true},
		{"change hash key", "Group Map<A,B> @HashKey(id);", "Group Map<A,B> @HashKey(alt);", true, true},
		{"same hash key", "Group Map<A,B> @HashKey(id);", "Group Map<A,B> @HashKey(id);", true, false},
		{"add type", "", "Group List<A>;", true, false},
		{"drop type", "Group List<A>;", "", true, false},
		{"check disabled", "Group List<A>;", "Group List<B>;", false, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			model := func(group string) []schema.Schema {
				t.Helper()
				schemas, err := schema.ParseAll("A { int id; int alt; } B { int id; int alt; } " + group)
				if err != nil {
					t.Fatal(err)
				}
				return schemas
			}
			previous := stateOf(t, model(tc.before), nil)
			pub := NewInMemoryPublisher()
			p, err := New(pub, WithBlobStager(NewInMemoryBlobStager()), WithIntegrityCheck(tc.check),
				WithVersionMinter(VersionMinterFunc(func() int64 { return 2 })))
			if err != nil {
				t.Fatal(err)
			}
			if err := p.InitializeDataModel(model(tc.after)...); err != nil {
				t.Fatal(err)
			}
			if err := p.RestoreState(1, previous); err != nil {
				t.Fatalf("restore: %v", err)
			}
			version, err := p.RunCycle(context.Background(), func(s *WriteState) error {
				_, err := s.Engine().Add("A", write.Record{"id": int32(2)})
				return err
			})
			if !tc.reject {
				if err != nil || version != 2 {
					t.Fatalf("cycle returned (%d, %v), want (2, nil)", version, err)
				}
				return
			}
			if !IsIntegrityCheckFailure(err) || !strings.Contains(err.Error(), "Group") {
				t.Fatalf("want integrity failure naming Group, got %v", err)
			}
			if p.LastVersion() != 1 || len(pub.Names()) != 0 {
				t.Fatalf("after failure, version %d and blobs %v, want 1 and no blobs", p.LastVersion(), pub.Names())
			}
		})
	}
}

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
	if got, want := commonChecksum(t, ours, grown), checksum.ForEngine(*ours); got != want {
		t.Errorf("against a grown model: checksum %d, want the full checksum %d", got, want)
	}
	// A state that differs in a common field of the changed type differs
	// in the checksum.
	other := stateOf(t, []schema.Schema{a, o}, fill(8))
	if commonChecksum(t, ours, grown) == commonChecksum(t, other, grown) {
		t.Errorf("states that differ in O.n have the same checksum against a grown model")
	}
}
