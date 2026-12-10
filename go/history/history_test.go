// SPDX-License-Identifier: Apache-2.0

package history_test

import (
	"bytes"
	"context"
	"slices"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/diff"
	"github.com/shadow-technologies/hollow-native/go/history"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/read"
)

type movie struct {
	ID    int64  `hollow:"id,key"`
	Title string `hollow:"title"`
	Year  int32  `hollow:"year"`
	Tags  []tag  `hollow:"tags"`
}

func (movie) HollowTypeName() string { return "Movie" }

// tag has no primary key: it is compared by content.
type tag struct {
	Name string `hollow:"name,inline"`
}

func (tag) HollowTypeName() string { return "Tag" }

// chain publishes one version per state, in the order given, with a
// producer of its own, and returns the published blobs.
func chain(t *testing.T, states ...[]movie) *producer.InMemoryPublisher {
	t.Helper()
	pub := producer.NewInMemoryPublisher()
	v := int64(0)
	p, err := producer.New(pub, producer.WithVersionMinter(producer.VersionMinterFunc(func() int64 { v++; return v })))
	if err != nil {
		t.Fatal(err)
	}
	for _, state := range states {
		if _, err := p.RunCycle(context.Background(), func(s *producer.WriteState) error {
			for _, m := range state {
				if _, err := s.Add(m); err != nil {
					return err
				}
			}
			return nil
		}); err != nil {
			t.Fatal(err)
		}
	}
	return pub
}

func snapshot(t *testing.T, pub *producer.InMemoryPublisher, version int64) read.Engine {
	t.Helper()
	data, ok := pub.Snapshot(version)
	if !ok {
		t.Fatalf("no snapshot %d", version)
	}
	e, err := read.ReadSnapshot(bytes.NewReader(data))
	if err != nil {
		t.Fatal(err)
	}
	return e
}

func ordinalOf(t *testing.T, e read.Engine, id int64) int32 {
	t.Helper()
	movies, _ := e.Type("Movie")
	for o := range movies.Object.Ordinals() {
		if v, _ := movies.Object.ReadLong(o, "id"); v == id {
			return o
		}
	}
	t.Fatalf("no movie %d", id)
	return -1
}

var v1 = []movie{
	{1, "One", 2001, []tag{{"a"}}},
	{2, "Two", 2002, []tag{{"b"}}},
	{3, "Three", 2003, nil},
}

var v2 = []movie{
	{1, "One", 2011, []tag{{"a"}}},  // year changed
	{3, "Three!", 2003, nil},        // title (a referenced String) changed
	{4, "Four", 2004, []tag{{"c"}}}, // added; movie 2 removed
}

// Within a delta chain: the after state is reached by applying the delta,
// so unchanged records keep their ordinals and changed ones do not.
func TestDiffObjectsMatchesByPrimaryKeyAlongADeltaChain(t *testing.T) {
	pub := chain(t, v1, v2)
	before := snapshot(t, pub, 1)
	after := snapshot(t, pub, 1)
	delta, _ := pub.Delta(1, 2)
	if err := after.ApplyDelta(bytes.NewReader(delta)); err != nil {
		t.Fatal(err)
	}
	change, err := history.DiffObjects(before, after, "Movie")
	if err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(change.MatchedBy, []string{"id"}) {
		t.Fatalf("matched by %v", change.MatchedBy)
	}
	if !slices.Equal(change.Removed, []int32{ordinalOf(t, before, 2)}) || !slices.Equal(change.Added, []int32{ordinalOf(t, after, 4)}) {
		t.Fatalf("removed %v, added %v", change.Removed, change.Added)
	}
	want := []history.ModifiedRecord{
		{Before: ordinalOf(t, before, 1), After: ordinalOf(t, after, 1), Fields: []string{"year"}},
		{Before: ordinalOf(t, before, 3), After: ordinalOf(t, after, 3), Fields: []string{"title"}},
	}
	slices.SortFunc(want, func(a, b history.ModifiedRecord) int { return int(a.Before - b.Before) })
	if len(change.Modified) != 2 {
		t.Fatalf("modified %+v, want %+v", change.Modified, want)
	}
	for i := range want {
		got := change.Modified[i]
		if got.Before != want[i].Before || got.After != want[i].After || !slices.Equal(got.Fields, want[i].Fields) {
			t.Fatalf("modified %+v, want %+v", change.Modified, want)
		}
	}

	// Tag has no primary key: the tag of movie 2 (b) is gone and c is new.
	tags, err := history.DiffObjects(before, after, "Tag")
	if err != nil {
		t.Fatal(err)
	}
	if tags.MatchedBy != nil || len(tags.Removed) != 1 || len(tags.Added) != 1 || len(tags.Modified) != 0 {
		t.Fatalf("tags %+v", tags)
	}
}

// Across delta chains: two producers publish the same data with different
// ordinals; the states are equal. The changes of v2 are found by key.
func TestDiffObjectsAcrossDeltaChains(t *testing.T) {
	reversed := slices.Clone(v1)
	slices.Reverse(reversed)
	a := snapshot(t, chain(t, v1), 1)
	b := snapshot(t, chain(t, []movie{{9, "Nine", 2009, nil}}, reversed), 2)
	if ordinalOf(t, a, 1) == ordinalOf(t, b, 1) {
		t.Fatal("the two chains assign the same ordinals; the test needs different ones")
	}
	if r := diff.Objects(a, b); len(r.TypeChanges) != 0 {
		t.Fatalf("equal states differ: %+v", r.TypeChanges)
	}
	c := snapshot(t, chain(t, v2), 1)
	r := diff.Objects(b, c)
	var movies *history.TypeChange
	for i := range r.TypeChanges {
		if r.TypeChanges[i].Type == "Movie" {
			movies = &r.TypeChanges[i]
		}
	}
	if movies == nil || len(movies.Removed) != 1 || len(movies.Added) != 1 || len(movies.Modified) != 2 {
		t.Fatalf("Movie change %+v", movies)
	}
}

func TestDiffObjectsOfATypeOneStateLacks(t *testing.T) {
	pub := chain(t, v1)
	e := snapshot(t, pub, 1)
	change, err := history.DiffObjects(read.Engine{}, e, "Movie")
	if err != nil || len(change.Added) != 3 {
		t.Fatalf("against an empty state: %+v, %v", change, err)
	}
	if _, err := history.DiffObjects(read.Engine{}, read.Engine{}, "Movie"); err == nil {
		t.Fatal("a type neither state has was compared")
	}
}
