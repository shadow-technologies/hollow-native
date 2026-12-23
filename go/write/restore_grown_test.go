// SPDX-License-Identifier: Apache-2.0

package write_test

import (
	"bytes"
	"errors"
	"fmt"
	"slices"
	"sync"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// engineWith returns an engine with the given types registered.
func engineWith(t *testing.T, schemas ...schema.Schema) *write.Engine {
	t.Helper()
	e := write.New()
	for _, s := range schemas {
		if err := e.AddType(s); err != nil {
			t.Fatal(err)
		}
	}
	return e
}

// snapshotBytes writes the engine's snapshot.
func snapshotBytes(t *testing.T, e *write.Engine) []byte {
	t.Helper()
	var buf bytes.Buffer
	if err := e.WriteSnapshot(&buf); err != nil {
		t.Fatal(err)
	}
	return buf.Bytes()
}

func readBytes(t *testing.T, b []byte) *read.Engine {
	t.Helper()
	state, err := read.ReadSnapshot(bytes.NewReader(b))
	if err != nil {
		t.Fatal(err)
	}
	return &state
}

func populated(t *testing.T, state *read.Engine, typeName string) []int32 {
	t.Helper()
	ts, ok := state.Type(typeName)
	if !ok {
		t.Fatalf("no type %s", typeName)
	}
	return slices.Collect(ts.PopulatedOrdinals().All())
}

func TestRestoreRefusesDeltaThatSkippedNewType(t *testing.T) {
	id := []schema.Field{{Name: "id", Type: schema.Int}}
	movie := must(schema.Object("Movie", id))
	old := engineWith(t, movie)
	state := readBytes(t, snapshotBytes(t, old))
	grown := engineWith(t, movie, must(schema.Object("Actor", id)))
	if err := grown.RestoreFrom(*state); err != nil {
		t.Fatal(err)
	}
	if _, err := grown.Add("Actor", write.Record{"id": int32(42)}); err != nil {
		t.Fatal(err)
	}
	full := readBytes(t, snapshotBytes(t, grown))
	var delta bytes.Buffer
	if err := grown.WriteDelta(&delta); err != nil {
		t.Fatal(err)
	}
	// A failed delta must not mark the original state as incomplete.
	if err := state.ApplyDelta(bytes.NewReader(delta.Bytes()[:delta.Len()-1])); err == nil || state.Filtered() {
		t.Fatalf("truncated delta: err = %v, filtered = %v", err, state.Filtered())
	}
	if err := state.ApplyDelta(&delta); err != nil {
		t.Fatal(err)
	}
	if _, err := write.RestoreFromRead(*state); !errors.Is(err, write.ErrFilteredState) {
		t.Fatalf("restore after skipping Actor: %v", err)
	}
	if _, err := write.RestoreFromRead(*full); err != nil {
		t.Fatal(err)
	}
}

// After a restore under a schema with a field the restored state lacks, a
// record equal to a restored one in the fields both have keeps the
// restored ordinal, as Java's HollowTypeWriteState.reuseOrdinalFromRestoredState
// gives it: the delta leaves it, and the records referring to it, alone.
// Before, every record carrying the new field missed the restored records,
// so the first delta removed and added every record of the type again,
// and every record that referred to one.
func TestRestoreUnderAGrownModelKeepsOrdinals(t *testing.T) {
	r := must(schema.Object("R", []schema.Field{{Name: "t", Type: schema.Reference, ReferencedType: "T"}}))
	old := engineWith(t, must(schema.Object("T", []schema.Field{
		{Name: "id", Type: schema.Int},
		{Name: "s", Type: schema.String},
	})), r)
	for _, rec := range []struct {
		id int32
		s  string
	}{{1, "a"}, {2, "b"}, {3, "c"}} {
		o, err := old.Add("T", write.Record{"id": rec.id, "s": rec.s})
		if err != nil {
			t.Fatal(err)
		}
		if _, err := old.Add("R", write.Record{"t": write.Ref(o)}); err != nil {
			t.Fatal(err)
		}
	}
	restoredBytes := snapshotBytes(t, old)

	grown := engineWith(t, must(schema.Object("T", []schema.Field{
		{Name: "id", Type: schema.Int},
		{Name: "s", Type: schema.String},
		{Name: "flag", Type: schema.Boolean},
	})), r)
	if err := grown.RestoreFrom(*readBytes(t, restoredBytes)); err != nil {
		t.Fatal(err)
	}
	add := func(id int32, s string, flag *bool) [2]int32 {
		t.Helper()
		rec := write.Record{"id": id, "s": s}
		if flag != nil {
			rec["flag"] = *flag
		}
		o, err := grown.Add("T", rec)
		if err != nil {
			t.Fatal(err)
		}
		ro, err := grown.Add("R", write.Record{"t": write.Ref(o)})
		if err != nil {
			t.Fatal(err)
		}
		return [2]int32{o, ro}
	}
	yes, no := true, false
	for _, c := range []struct {
		what string
		got  [2]int32
		want int32
	}{
		// Unchanged in the common fields, with the new field set: kept.
		{"unchanged", add(1, "a", &yes), 0},
		{"unchanged", add(2, "b", &yes), 1},
		// The same, twice: the second cannot take the ordinal again.
		{"the same again", add(2, "b", &no), 3},
		// Changed in a common field, and new.
		{"changed", add(3, "c2", nil), 4},
		{"new", add(4, "d", &yes), 5},
	} {
		if c.got[0] != c.want {
			t.Errorf("%s: T at %d, want %d", c.what, c.got[0], c.want)
		}
	}
	if t.Failed() {
		t.FailNow()
	}
	after := readBytes(t, snapshotBytes(t, grown))
	var delta bytes.Buffer
	if err := grown.WriteDelta(&delta); err != nil {
		t.Fatal(err)
	}
	applied := readBytes(t, restoredBytes)
	if err := applied.ApplyDelta(&delta); err != nil {
		t.Fatal(err)
	}
	if _, err := write.RestoreFromRead(*applied); !errors.Is(err, write.ErrFilteredState) {
		t.Fatalf("restore after skipping new field: %v", err)
	}
	before := readBytes(t, restoredBytes)
	for _, name := range []string{"T", "R"} {
		was, now := populated(t, before, name), populated(t, applied, name)
		var removed, added []int32
		for _, o := range was {
			if !slices.Contains(now, o) {
				removed = append(removed, o)
			}
		}
		for _, o := range now {
			if !slices.Contains(was, o) {
				added = append(added, o)
			}
		}
		if got := fmt.Sprint(removed, added); got != "[2] [3 4 5]" {
			t.Errorf("%s: the delta removes and adds %s, want [2] [3 4 5]", name, got)
		}
		if got, want := now, populated(t, after, name); !slices.Equal(got, want) {
			t.Errorf("%s: the delta leads to %v, the snapshot holds %v", name, got, want)
		}
	}
	// The state the delta leads to holds the snapshot's records in the
	// fields it has (it keeps its own schema, without the new field).
	at, _ := applied.Type("T")
	st, _ := after.Type("T")
	for o := range st.Object.Ordinals() {
		id1, _ := at.Object.ReadInt(o, "id")
		id2, _ := st.Object.ReadInt(o, "id")
		s1, _ := at.Object.ReadString(o, "s")
		s2, _ := st.Object.ReadString(o, "s")
		if id1 != id2 || s1 != s2 {
			t.Errorf("T %d: (%d, %q) through the delta, (%d, %q) in the snapshot", o, id1, s1, id2, s2)
		}
	}
	if flag, ok := st.Object.ReadBool(0, "flag"); !ok || !flag {
		t.Errorf("the snapshot's T 0 has flag %v, %v; want true", flag, ok)
	}
}

// A reset after records took over restored ordinals puts the restored
// records back, so the next attempt sees the state as restored. Adds from
// many goroutines at once take every restored ordinal once.
func TestRestoreUnderAGrownModelResetsAndRunsConcurrently(t *testing.T) {
	old := engineWith(t, must(schema.Object("T", []schema.Field{{Name: "id", Type: schema.Int}})))
	for id := range int32(200) {
		if _, err := old.Add("T", write.Record{"id": id}); err != nil {
			t.Fatal(err)
		}
	}
	restoredBytes := snapshotBytes(t, old)
	grown := engineWith(t, must(schema.Object("T", []schema.Field{
		{Name: "id", Type: schema.Int},
		{Name: "added", Type: schema.Int},
	})))
	if err := grown.RestoreFrom(*readBytes(t, restoredBytes)); err != nil {
		t.Fatal(err)
	}
	add := func(id int32, added *int32) int32 {
		rec := write.Record{"id": id}
		if added != nil {
			rec["added"] = *added
		}
		o, err := grown.Add("T", rec)
		if err != nil {
			t.Error(err)
		}
		return o
	}
	one, two, seven := int32(1), int32(2), int32(7)
	if o := add(5, &one); o != 5 {
		t.Fatalf("id 5 at %d, want 5", o)
	}
	grown.ResetToLastPrepareForNextCycle()
	// The restored record is back under its ordinal, and found as such.
	if o := add(5, nil); o != 5 {
		t.Fatalf("after a reset, the restored id 5 at %d, want 5", o)
	}
	if o := add(5, &two); o != 200 {
		t.Fatalf("id 5 again at %d, want 200: ordinal 5 is taken", o)
	}
	grown.ResetToLastPrepareForNextCycle()
	// Every goroutine adds every id with the new field set: each id keeps
	// its ordinal, whichever goroutine got there first.
	var wg sync.WaitGroup
	for range 4 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for id := range int32(200) {
				if o := add(id, &seven); o != id {
					t.Errorf("id %d at %d", id, o)
					return
				}
			}
		}()
	}
	wg.Wait()
	if t.Failed() {
		t.FailNow()
	}
	after := readBytes(t, snapshotBytes(t, grown))
	st, _ := after.Type("T")
	if n := st.Object.PopulatedCount(); n != 200 {
		t.Fatalf("%d records, want 200", n)
	}
	for o := range st.Object.Ordinals() {
		id, _ := st.Object.ReadInt(o, "id")
		v, _ := st.Object.ReadInt(o, "added")
		if id != o || v != 7 {
			t.Fatalf("T %d holds (%d, %d), want (%d, 7)", o, id, v, o)
		}
	}
	var delta bytes.Buffer
	if err := grown.WriteDelta(&delta); err != nil {
		t.Fatal(err)
	}
	applied := readBytes(t, restoredBytes)
	if err := applied.ApplyDelta(&delta); err != nil {
		t.Fatal(err)
	}
	if got := populated(t, applied, "T"); len(got) != 200 || got[199] != 199 {
		t.Fatalf("nothing changed in the common fields, but the delta leads to %d records", len(got))
	}
	// The next cycle holds the records under their ordinals.
	grown.PrepareForNextCycle()
	if o := add(3, &seven); o != 3 {
		t.Fatalf("next cycle: id 3 at %d, want 3", o)
	}
	if o := add(4, nil); o != 200 {
		t.Fatalf("next cycle: id 4 without the field at %d, want 200", o)
	}
}
