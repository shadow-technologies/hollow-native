// SPDX-License-Identifier: Apache-2.0

package producer

import (
	"context"
	"errors"
	"slices"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

type Person struct {
	ID   int64 `hollow:"id,key"`
	Name string
}

type Film struct {
	ID       int64  `hollow:"id,key"`
	Title    string `hollow:"title,inline"`
	Cast     []Person
	Tags     []string `hollow:"tags,set"`
	Ratings  map[string]float64
	Director *Person
	Year     *int32 `hollow:"year,inline"`
}

func newIncremental(t *testing.T, pub Publisher, opts ...Option) *Incremental {
	t.Helper()
	opts = append([]Option{WithVersionMinter(counter()), WithBlobStager(NewInMemoryBlobStager())}, opts...)
	inc, err := NewIncremental(pub, opts...)
	if err != nil {
		t.Fatal(err)
	}
	if err := inc.InitializeDataModelFromStructs(Film{}); err != nil {
		t.Fatal(err)
	}
	return inc
}

func runIncremental(t *testing.T, inc *Incremental, populate func(*IncrementalWriteState) error) int64 {
	t.Helper()
	v, err := inc.RunIncrementalCycle(context.Background(), populate)
	if err != nil {
		t.Fatalf("RunIncrementalCycle() error = %v", err)
	}
	return v
}

// fullState publishes films through a regular producer and returns the
// logical view of the result: what the incremental producer must hold.
func fullState(t *testing.T, films ...Film) string {
	t.Helper()
	pub := NewInMemoryPublisher()
	p, err := New(pub, WithVersionMinter(counter()), WithBlobStager(NewInMemoryBlobStager()))
	if err != nil {
		t.Fatal(err)
	}
	if err := p.InitializeDataModelFromStructs(Film{}); err != nil {
		t.Fatal(err)
	}
	mustCycle(t, p, func(s *WriteState) error {
		for _, f := range films {
			if _, err := s.Add(f); err != nil {
				return err
			}
		}
		return nil
	})
	return logical(snapshotOf(t, pub, 1))
}

func year(y int32) *int32 { return &y }

var (
	alice = Person{ID: 1, Name: "Alice"}
	bob   = Person{ID: 2, Name: "Bob"}
	carol = Person{ID: 3, Name: "Carol"}
	film1 = Film{ID: 1, Title: "One", Cast: []Person{alice, bob}, Tags: []string{"drama"}, Ratings: map[string]float64{"imdb": 7.5}, Director: &carol, Year: year(1999)}
	film2 = Film{ID: 2, Title: "Two", Cast: []Person{bob}, Tags: []string{"comedy", "drama"}, Director: &alice}
	film3 = Film{ID: 3, Title: "Three"}
)

func TestIncrementalAddModifyDelete(t *testing.T) {
	pub := NewInMemoryPublisher()
	inc := newIncremental(t, pub)
	v := runIncremental(t, inc, func(s *IncrementalWriteState) error {
		for _, f := range []Film{film1, film2, film3} {
			if err := s.AddOrModify(f); err != nil {
				return err
			}
		}
		return nil
	})
	if v != 1 {
		t.Fatalf("first cycle = %d", v)
	}
	if got, want := logical(snapshotOf(t, pub, 1)), fullState(t, film1, film2, film3); got != want {
		t.Fatalf("version 1\n%s\nwant\n%s", got, want)
	}

	// Modify film 1 (Alice leaves its cast; Bob stays, shared with film 2)
	// and delete film 3.
	film1b := film1
	film1b.Cast = []Person{bob}
	film1b.Ratings = map[string]float64{"imdb": 8}
	runIncremental(t, inc, func(s *IncrementalWriteState) error {
		if err := s.AddOrModify(film1b); err != nil {
			return err
		}
		return s.DeleteKey(write.RecordKey{Type: "Film", Key: []any{int64(3)}})
	})
	if got, want := logical(snapshotOf(t, pub, 2)), fullState(t, film1b, film2); got != want {
		t.Fatalf("version 2\n%s\nwant\n%s", got, want)
	}

	// Deleting film 2 removes Bob's Person only if nothing else references
	// it: film 1 still does.
	runIncremental(t, inc, func(s *IncrementalWriteState) error { return s.Delete(film2) })
	if got, want := logical(snapshotOf(t, pub, 3)), fullState(t, film1b); got != want {
		t.Fatalf("version 3\n%s\nwant\n%s", got, want)
	}
	requireChain(t, pub, 1, 2, 3)
}

// The modified record is added under a new ordinal: the old ordinal is
// removed in this cycle and only freed in the next (Hollow's ordinal
// semantics), so lookups must go by key, not by ordinal.
func TestIncrementalModifiedRecordGetsANewOrdinal(t *testing.T) {
	pub := NewInMemoryPublisher()
	inc := newIncremental(t, pub)
	runIncremental(t, inc, func(s *IncrementalWriteState) error {
		if err := s.AddOrModify(film3); err != nil {
			return err
		}
		return s.AddOrModify(Film{ID: 4, Title: "Four"})
	})
	runIncremental(t, inc, func(s *IncrementalWriteState) error {
		return s.AddOrModify(Film{ID: 3, Title: "Three, revised"})
	})
	state := snapshotOf(t, pub, 2)
	films, _ := state.Type("Film")
	found := false
	for o := range films.Object.Ordinals() {
		id, _ := films.Object.ReadLong(o, "id")
		title, _ := films.Object.ReadString(o, "title")
		if id == 3 {
			if title != "Three, revised" || o < 2 {
				t.Fatalf("film 3 = %q at ordinal %d; want the revision at a new ordinal", title, o)
			}
			found = true
		}
	}
	if !found || films.Object.PopulatedCount() != 2 {
		t.Fatalf("version 2 holds %d films, film 3 found %t", films.Object.PopulatedCount(), found)
	}
}

func TestIncrementalAddIfAbsent(t *testing.T) {
	pub := NewInMemoryPublisher()
	inc := newIncremental(t, pub)
	runIncremental(t, inc, func(s *IncrementalWriteState) error { return s.AddOrModify(film3) })
	runIncremental(t, inc, func(s *IncrementalWriteState) error {
		// Present in the previous state: ignored.
		if err := s.AddIfAbsent(Film{ID: 3, Title: "ignored"}); err != nil {
			return err
		}
		// A key already changed this cycle: ignored.
		if err := s.AddOrModify(Film{ID: 4, Title: "Four"}); err != nil {
			return err
		}
		if err := s.AddIfAbsent(Film{ID: 4, Title: "ignored too"}); err != nil {
			return err
		}
		// Absent: added.
		return s.AddIfAbsent(Film{ID: 5, Title: "Five"})
	})
	if got, want := logical(snapshotOf(t, pub, 2)), fullState(t, film3, Film{ID: 4, Title: "Four"}, Film{ID: 5, Title: "Five"}); got != want {
		t.Fatalf("version 2\n%s\nwant\n%s", got, want)
	}
}

func TestIncrementalCycleWithoutChangesPublishesNothing(t *testing.T) {
	pub := NewInMemoryPublisher()
	rec := &recorder{}
	inc := newIncremental(t, pub, WithListener(rec))
	runIncremental(t, inc, func(s *IncrementalWriteState) error { return s.AddOrModify(film1) })
	names := pub.Names()
	// No changes, an identical record and a delete of an unknown key all
	// leave the state as it was.
	for _, populate := range []func(*IncrementalWriteState) error{
		func(*IncrementalWriteState) error { return nil },
		func(s *IncrementalWriteState) error { return s.AddOrModify(film1) },
		func(s *IncrementalWriteState) error {
			return s.DeleteKey(write.RecordKey{Type: "Film", Key: []any{int64(99)}})
		},
	} {
		if v := runIncremental(t, inc, populate); v != 1 {
			t.Fatalf("unchanged incremental cycle = %d, want 1", v)
		}
	}
	if !slices.Equal(pub.Names(), names) {
		t.Fatalf("unchanged cycles published %v", pub.Names())
	}
	if !contains(rec.events, "incrementalComplete 4 removed=1 addedOrModified=0") {
		t.Fatalf("events %v", rec.events)
	}
}

func TestIncrementalFlatRecordsAndRestore(t *testing.T) {
	pub := NewInMemoryPublisher()
	inc := newIncremental(t, pub)
	runIncremental(t, inc, func(s *IncrementalWriteState) error {
		for _, f := range []Film{film1, film2} {
			if err := s.AddOrModify(f); err != nil {
				return err
			}
		}
		return nil
	})

	// A new producer restores version 1 and continues with flat records
	// built from write records.
	restored := newIncremental(t, pub, WithVersionMinter(VersionMinterFunc(func() int64 { return 2 })))
	if err := restored.RestoreState(1, snapshotOf(t, pub, 1)); err != nil {
		t.Fatal(err)
	}
	runIncremental(t, restored, func(s *IncrementalWriteState) error {
		w := write.NewFlatRecordWriter(s.Engine())
		r, err := w.NewObjectRecord("Film")
		if err != nil {
			return err
		}
		r.SetLong("id", 2)
		r.SetString("title", "Two, flat")
		if _, err := w.AddObject(r); err != nil {
			return err
		}
		flat, err := w.Generate()
		if err != nil {
			return err
		}
		return s.AddOrModify(flat)
	})
	if got, want := logical(snapshotOf(t, pub, 2)), fullState(t, film1, Film{ID: 2, Title: "Two, flat"}); got != want {
		t.Fatalf("version 2\n%s\nwant\n%s", got, want)
	}
	requireChain(t, pub, 1, 2)
}

func TestIncrementalWriteStateClosesAfterItsCycle(t *testing.T) {
	inc := newIncremental(t, NewInMemoryPublisher())
	var kept *IncrementalWriteState
	runIncremental(t, inc, func(s *IncrementalWriteState) error { kept = s; return s.AddOrModify(film3) })
	if err := kept.AddOrModify(film1); !errors.Is(err, ErrWriteStateClosed) {
		t.Fatalf("AddOrModify after the cycle error = %v", err)
	}
}

func TestIncrementalRejectsTypesWithoutPrimaryKey(t *testing.T) {
	inc := newIncremental(t, NewInMemoryPublisher())
	noKey := must(schema.Object("NoKey", []schema.Field{{Name: "v", Type: schema.Int}}))
	if err := inc.InitializeDataModel(noKey); err != nil {
		t.Fatal(err)
	}
	_, err := inc.RunIncrementalCycle(context.Background(), func(s *IncrementalWriteState) error {
		return s.DeleteKey(write.RecordKey{Type: "NoKey", Key: []any{int32(1)}})
	})
	if err == nil || !strings.Contains(err.Error(), "primary key") {
		t.Fatalf("delete from a type without a primary key error = %v", err)
	}
	// The failed cycle left nothing behind.
	runIncremental(t, inc, func(s *IncrementalWriteState) error { return s.AddOrModify(film3) })
}

func TestIncrementalKeyConversions(t *testing.T) {
	pub := NewInMemoryPublisher()
	inc := newIncremental(t, pub)
	runIncremental(t, inc, func(s *IncrementalWriteState) error { return s.AddOrModify(film3) })
	// An int key value deletes the long-keyed record.
	runIncremental(t, inc, func(s *IncrementalWriteState) error {
		return s.DeleteKey(write.RecordKey{Type: "Film", Key: []any{3}})
	})
	films, _ := snapshotOf(t, pub, 2).Type("Film")
	if films.Object.PopulatedCount() != 0 {
		t.Fatalf("film 3 not deleted")
	}
	if _, err := inc.RunIncrementalCycle(context.Background(), func(s *IncrementalWriteState) error {
		return s.DeleteKey(write.RecordKey{Type: "Film", Key: []any{"three"}})
	}); err == nil {
		t.Fatalf("a string key for a long field was accepted")
	}
}

// After a restore under a data model that lost a field, the first
// incremental cycle finds what a removed record alone referenced through
// the restored read state, which still has the old model, as Java's
// HollowIncrementalCyclePopulator does: records reachable only through the
// removed field (and the type only it referenced) go with the record.
func TestIncrementalAfterRestoreUnderAShrunkDataModel(t *testing.T) {
	oldModel, err := schema.ParseAll(`
		Movie @PrimaryKey(id) { long id; String title; ListOfString aliases; }
		String { string value; }
		ListOfString List<String>;`)
	if err != nil {
		t.Fatal(err)
	}
	newModel, err := schema.ParseAll(`
		Movie @PrimaryKey(id) { long id; String title; }
		String { string value; }`)
	if err != nil {
		t.Fatal(err)
	}
	pub := NewInMemoryPublisher()
	p, err := New(pub, WithVersionMinter(counter()), WithBlobStager(NewInMemoryBlobStager()))
	if err != nil {
		t.Fatal(err)
	}
	if err := p.InitializeDataModel(oldModel...); err != nil {
		t.Fatal(err)
	}
	// Movie 1 is aliased "shared" and "only-1"; movie 2 is titled "shared"
	// and aliased "only-2".
	mustCycle(t, p, func(s *WriteState) error {
		e := s.Engine()
		add := func(id int64, title string, aliases ...string) error {
			tr, err := e.AddString(title)
			if err != nil {
				return err
			}
			var refs []write.Ref
			for _, a := range aliases {
				r, err := e.AddString(a)
				if err != nil {
					return err
				}
				refs = append(refs, write.Ref(r))
			}
			l, err := e.AddList("ListOfString", refs)
			if err != nil {
				return err
			}
			_, err = e.Add("Movie", write.Record{"id": id, "title": write.Ref(tr), "aliases": write.Ref(l)})
			return err
		}
		if err := add(1, "one", "shared", "only-1"); err != nil {
			return err
		}
		return add(2, "shared", "only-2")
	})

	inc, err := NewIncremental(pub, WithVersionMinter(VersionMinterFunc(func() int64 { return 2 })),
		WithBlobStager(NewInMemoryBlobStager()))
	if err != nil {
		t.Fatal(err)
	}
	if err := inc.InitializeDataModel(newModel...); err != nil {
		t.Fatal(err)
	}
	if err := inc.RestoreState(1, snapshotOf(t, pub, 1)); err != nil {
		t.Fatal(err)
	}
	runIncremental(t, inc, func(s *IncrementalWriteState) error {
		return s.DeleteKey(write.RecordKey{Type: "Movie", Key: []any{int64(1)}})
	})
	// "one" and "only-1" went with movie 1; "shared" stays, movie 2 still
	// references it; "only-2" stays, as movie 2 was not changed.
	got := logical(snapshotOf(t, pub, 2))
	want := `Movie: (2,("shared"))` + "\n" + `String: ("only-2") ("shared")`
	if got != want {
		t.Fatalf("version 2\n%s\nwant\n%s", got, want)
	}
	// The delta removes the same strings. (A state the delta is applied to
	// keeps the old model's types and fields, so only String compares.)
	state := snapshotOf(t, pub, 1)
	data, ok := pub.Delta(1, 2)
	applyDelta(t, state, data, ok, "delta 1-2")
	onlyStrings := func(name string) bool { return name == "String" }
	if got, want := logicalOf(state, onlyStrings), logicalOf(snapshotOf(t, pub, 2), onlyStrings); got != want {
		t.Fatalf("delta-applied version 2\n%s\nwant\n%s", got, want)
	}
}
