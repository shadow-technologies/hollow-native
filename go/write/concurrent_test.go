// SPDX-License-Identifier: Apache-2.0

package write_test

import (
	"bytes"
	"fmt"
	"io"
	"math/rand/v2"
	"slices"
	"strings"
	"sync"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

var concurrentSchemas = []schema.Schema{
	must(schema.Object("String", []schema.Field{{Name: "value", Type: schema.String}})),
	must(schema.Object("Actor", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "name", Type: schema.Reference, ReferencedType: "String"},
	})),
	must(schema.List("ListOfActor", "Actor")),
	must(schema.Set("SetOfString", "String")),
	must(schema.Map("MapOfStringToActor", "String", "Actor")),
	must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
		{Name: "actors", Type: schema.Reference, ReferencedType: "ListOfActor"},
		{Name: "tags", Type: schema.Reference, ReferencedType: "SetOfString"},
		{Name: "roles", Type: schema.Reference, ReferencedType: "MapOfStringToActor"},
	})),
}

// addConcurrentMovie adds movie id and everything it references. Actors,
// tags and titles repeat across movies. Goroutines alternate between the
// Record API and ObjectRecord.
func addConcurrentMovie(e *write.Engine, id int, useRecords bool) (int32, error) {
	str := func(s string) (write.Ref, error) {
		o, err := e.AddString(s)
		return write.Ref(o), err
	}
	actor := func(a int) (write.Ref, error) {
		name, err := str(fmt.Sprint("actor ", a))
		if err != nil {
			return 0, err
		}
		if useRecords {
			o, err := e.Add("Actor", write.Record{"id": int64(a), "name": name})
			return write.Ref(o), err
		}
		r, err := e.NewObjectRecord("Actor")
		if err != nil {
			return 0, err
		}
		r.SetLong("id", int64(a))
		r.SetReference("name", int32(name))
		o, err := e.AddObject(r)
		return write.Ref(o), err
	}
	var actors []write.Ref
	roles := []write.MapEntry{}
	tags := []write.Ref{}
	for k := range 3 {
		a, err := actor((id*7 + k*13) % 300)
		if err != nil {
			return -1, err
		}
		actors = append(actors, a)
		role, err := str(fmt.Sprint("role ", k))
		if err != nil {
			return -1, err
		}
		roles = append(roles, write.MapEntry{Key: role, Value: a})
		tag, err := str(fmt.Sprint("tag ", (id+k)%11))
		if err != nil {
			return -1, err
		}
		tags = append(tags, tag)
	}
	list, err := e.AddList("ListOfActor", actors)
	if err != nil {
		return -1, err
	}
	set, err := e.AddSet("SetOfString", tags)
	if err != nil {
		return -1, err
	}
	m, err := e.AddMap("MapOfStringToActor", roles)
	if err != nil {
		return -1, err
	}
	title, err := str(fmt.Sprint("title ", id))
	if err != nil {
		return -1, err
	}
	return e.Add("Movie", write.Record{"id": int64(id), "title": title, "actors": write.Ref(list), "tags": write.Ref(set), "roles": write.Ref(m)})
}

// renderMovie renders a movie of a read state with its references inlined.
func renderMovie(t *testing.T, state *read.Engine, ordinal int32) string {
	t.Helper()
	strs, _ := state.Type("String")
	str := func(o int32) string {
		v, _ := strs.Object.ReadString(o, "value")
		return v
	}
	actors, _ := state.Type("Actor")
	actor := func(o int32) string {
		id, _ := actors.Object.ReadLong(o, "id")
		name, _ := actors.Object.ReadOrdinal(o, "name")
		return fmt.Sprintf("%d:%s", id, str(name))
	}
	movies, _ := state.Type("Movie")
	id, _ := movies.Object.ReadLong(ordinal, "id")
	title, _ := movies.Object.ReadOrdinal(ordinal, "title")
	listO, _ := movies.Object.ReadOrdinal(ordinal, "actors")
	setO, _ := movies.Object.ReadOrdinal(ordinal, "tags")
	mapO, _ := movies.Object.ReadOrdinal(ordinal, "roles")
	lists, _ := state.Type("ListOfActor")
	sets, _ := state.Type("SetOfString")
	maps, _ := state.Type("MapOfStringToActor")
	var parts []string
	for _, a := range lists.List.Elements(listO) {
		parts = append(parts, actor(a))
	}
	var tags []string
	for _, s := range sets.Set.Elements(setO) {
		tags = append(tags, str(s))
	}
	slices.Sort(tags)
	var roles []string
	for _, en := range maps.Map.Entries(mapO) {
		roles = append(roles, str(en.KeyOrdinal)+"="+actor(en.ValueOrdinal))
	}
	slices.Sort(roles)
	return fmt.Sprintf("%d %q %v %v %v", id, str(title), parts, tags, roles)
}

func expectedMovie(id int) string {
	var parts, roles []string
	tags := map[string]bool{}
	for k := range 3 {
		a := (id*7 + k*13) % 300
		parts = append(parts, fmt.Sprintf("%d:actor %d", a, a))
		roles = append(roles, fmt.Sprintf("role %d=%d:actor %d", k, a, a))
		tags[fmt.Sprint("tag ", (id+k)%11)] = true
	}
	var ts []string
	for tag := range tags {
		ts = append(ts, tag)
	}
	slices.Sort(ts)
	slices.Sort(roles)
	return fmt.Sprintf("%d %q %v %v %v", id, fmt.Sprint("title ", id), parts, ts, roles)
}

// TestConcurrentAdd has many goroutines add overlapping records of every
// kind, each in its own order, while others read: every distinct record
// gets exactly one ordinal, every goroutine sees the same ordinal for the
// same record, and the references of the written state are valid. Run it
// with -race.
func TestConcurrentAdd(t *testing.T) {
	const goroutines, movies = 16, 3000
	e := write.New()
	for _, s := range concurrentSchemas {
		if err := e.AddType(s); err != nil {
			t.Fatal(err)
		}
	}
	got := make([][]int32, goroutines)
	var wg sync.WaitGroup
	errs := make(chan error, goroutines+1)
	for g := range goroutines {
		wg.Add(1)
		go func() {
			defer wg.Done()
			// Each goroutine adds every movie, in its own order, so
			// identical records race against each other.
			order := rand.New(rand.NewPCG(uint64(g), 1)).Perm(movies)
			got[g] = make([]int32, movies)
			for _, id := range order {
				o, err := addConcurrentMovie(e, id, g%2 == 0)
				if err != nil {
					errs <- err
					return
				}
				got[g][id] = o
			}
		}()
	}
	stop := make(chan struct{})
	var readers sync.WaitGroup
	readers.Add(1)
	go func() { // reads alongside the adds
		defer readers.Done()
		for {
			select {
			case <-stop:
				return
			default:
			}
			if o, err := e.Lookup("String", write.Record{"value": "tag 3"}); err != nil {
				errs <- err
				return
			} else if o >= 0 {
				if rec, ok := e.ObjectRecordAt("String", o); !ok || rec["value"] != "tag 3" {
					errs <- fmt.Errorf("ObjectRecordAt(%d) = %v, %t", o, rec, ok)
					return
				}
				if !e.IsPopulated("String", o) {
					errs <- fmt.Errorf("a looked-up record is not populated")
					return
				}
			}
			_ = e.PopulatedCount("Movie")
		}
	}()
	wg.Wait()
	close(stop)
	readers.Wait()
	close(errs)
	for err := range errs {
		t.Fatal(err)
	}

	seen := map[int32]int{}
	for id := range movies {
		o := got[0][id]
		for g := 1; g < goroutines; g++ {
			if got[g][id] != o {
				t.Fatalf("movie %d: goroutine 0 got ordinal %d, goroutine %d got %d", id, o, g, got[g][id])
			}
		}
		if other, dup := seen[o]; dup {
			t.Fatalf("movies %d and %d share ordinal %d", other, id, o)
		}
		seen[o] = id
	}
	wantCounts := map[string]int{"Movie": movies, "Actor": 300}
	for name, want := range wantCounts {
		if n := e.PopulatedCount(name); n != want {
			t.Fatalf("%s: %d records populated, want %d", name, n, want)
		}
	}
	// Populated from empty, every type's ordinals are dense, as from one
	// goroutine: no ordinal below the highest is left without a record.
	for _, s := range concurrentSchemas {
		n := e.PopulatedCount(s.Name)
		for o := range int32(n) {
			if !e.IsPopulated(s.Name, o) {
				t.Fatalf("%s: %d records, but ordinal %d holds none", s.Name, n, o)
			}
		}
	}
	state := snapshot(t, e)
	for name, want := range wantCounts {
		ts, _ := state.Type(name)
		if n := ts.Object.PopulatedCount(); n != want {
			t.Fatalf("%s: snapshot holds %d records, want %d", name, n, want)
		}
	}
	for id := range movies {
		if got, want := renderMovie(t, state, got[0][id]), expectedMovie(id); got != want {
			t.Fatalf("movie %d reads as\n%s\nwant\n%s", id, got, want)
		}
	}
	// Every distinct string once: titles, actor names, roles and tags.
	strs, _ := state.Type("String")
	values := map[string]int{}
	for o := range strs.Object.Ordinals() {
		v, _ := strs.Object.ReadString(o, "value")
		values[v]++
	}
	if want := movies + 300 + 3 + 11; len(values) != want || strs.Object.PopulatedCount() != want {
		t.Fatalf("%d distinct strings in %d records, want %d", len(values), strs.Object.PopulatedCount(), want)
	}
}

// TestConcurrentCyclesMatchSequential populates several cycles of one
// engine concurrently and of another sequentially, with records removed
// and changed between cycles: each cycle's snapshot holds the same data,
// and the concurrent engine's deltas lead from snapshot to snapshot.
func TestConcurrentCyclesMatchSequential(t *testing.T) {
	newEngine := func() *write.Engine {
		e := write.New()
		for _, s := range concurrentSchemas {
			if err := e.AddType(s); err != nil {
				t.Fatal(err)
			}
		}
		return e
	}
	seq, conc := newEngine(), newEngine()
	var seqState, concState *read.Engine
	for c, ids := range [][]int{rangeOf(0, 2000), rangeOf(500, 2500), rangeOf(0, 300), rangeOf(100, 3100)} {
		for _, id := range ids {
			if _, err := addConcurrentMovie(seq, id, true); err != nil {
				t.Fatal(err)
			}
		}
		const goroutines = 8
		var wg sync.WaitGroup
		errs := make(chan error, goroutines)
		for g := range goroutines {
			wg.Add(1)
			go func() {
				defer wg.Done()
				for i := g; i < len(ids); i += goroutines {
					if _, err := addConcurrentMovie(conc, ids[i], g%2 == 1); err != nil {
						errs <- err
						return
					}
				}
			}()
		}
		wg.Wait()
		close(errs)
		for err := range errs {
			t.Fatal(err)
		}
		seqState = cycle(t, seq, seqState)
		concState = cycle(t, conc, concState) // checks the delta and reverse delta
		if got, want := logicalMovies(t, concState), logicalMovies(t, seqState); got != want {
			t.Fatalf("cycle %d: the concurrently populated state differs from the sequential one", c)
		}
	}
}

func rangeOf(from, to int) []int {
	out := make([]int, 0, to-from)
	for i := from; i < to; i++ {
		out = append(out, i)
	}
	return out
}

func logicalMovies(t *testing.T, state *read.Engine) string {
	movies, _ := state.Type("Movie")
	var out []string
	for o := range movies.Object.Ordinals() {
		out = append(out, renderMovie(t, state, o))
	}
	slices.Sort(out)
	var b bytes.Buffer
	for _, ts := range state.Types {
		fmt.Fprintf(&b, "%s %d\n", ts.Schema.Name, ts.PopulatedOrdinals().Len())
	}
	return b.String() + strings.Join(out, "\n")
}

type concurrentCast struct {
	ID   int64 `hollow:"id"`
	Name string
}

type concurrentFilm struct {
	ID    int64 `hollow:"id,key"`
	Title string
	Cast  []concurrentCast
	Tags  []string `hollow:"tags,set"`
	Votes map[string]int64
}

// TestConcurrentAddStructAndFlatRecords adds structs (registering their
// types on first use, from several goroutines at once) and flat records
// concurrently, overlapping, and checks the result against a sequential
// engine.
func TestConcurrentAddStructAndFlatRecords(t *testing.T) {
	film := func(id int) concurrentFilm {
		return concurrentFilm{
			ID:    int64(id),
			Title: fmt.Sprint("film ", id),
			Cast:  []concurrentCast{{ID: int64(id % 40), Name: fmt.Sprint("cast ", id%40)}},
			Tags:  []string{fmt.Sprint("t", id%5), fmt.Sprint("u", id%3)},
			Votes: map[string]int64{"up": int64(id % 9)},
		}
	}
	const n, goroutines = 1500, 12
	seq, conc := write.New(), write.New()
	for id := range n {
		if _, err := write.AddStruct(seq, film(id)); err != nil {
			t.Fatal(err)
		}
	}
	var wg sync.WaitGroup
	errs := make(chan error, goroutines)
	for g := range goroutines {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for _, id := range rand.New(rand.NewPCG(uint64(g), 9)).Perm(n) {
				var err error
				if (id+g)%2 == 0 {
					_, err = write.AddStruct(conc, film(id))
				} else {
					var f *write.FlatRecord
					if f, err = write.FlatRecordFromStruct(conc, film(id)); err == nil {
						_, err = conc.AddFlatRecord(f)
					}
				}
				if err != nil {
					errs <- err
					return
				}
			}
		}()
	}
	wg.Wait()
	close(errs)
	for err := range errs {
		t.Fatal(err)
	}
	a, b := snapshot(t, seq), snapshot(t, conc)
	for _, ts := range a.Types {
		other, ok := b.Type(ts.Schema.Name)
		if !ok || ts.PopulatedOrdinals().Len() != other.PopulatedOrdinals().Len() {
			t.Fatalf("type %s: %d records sequentially, %d concurrently", ts.Schema.Name, ts.PopulatedOrdinals().Len(), other.PopulatedOrdinals().Len())
		}
	}
}

// TestConcurrentMutationsAlongsideAdds keeps records of the previous cycle,
// removes some of the cycle's records and reads the state, from several
// goroutines, while others add enough records to grow the type's tables:
// the state written holds exactly the records kept and added, less those
// removed.
func TestConcurrentMutationsAlongsideAdds(t *testing.T) {
	e := write.New()
	if err := e.AddType(must(schema.Object("T", []schema.Field{{Name: "id", Type: schema.Long}}))); err != nil {
		t.Fatal(err)
	}
	const previous, added, adders = 5000, 20000, 4
	prevOrdinal := make([]int32, previous)
	for id := range previous {
		o, err := e.Add("T", write.Record{"id": int64(id)})
		if err != nil {
			t.Fatal(err)
		}
		prevOrdinal[id] = o
	}
	if err := e.WriteSnapshot(io.Discard); err != nil {
		t.Fatal(err)
	}
	e.PrepareForNextCycle()

	var wg sync.WaitGroup
	errs := make(chan error, 16)
	fail := func(err error) {
		select {
		case errs <- err:
		default:
		}
	}
	// Adders: ids previous.. previous+added, each goroutine its share; every
	// tenth id is removed again by the goroutine that added it.
	for g := range adders {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for id := previous + g; id < previous+added; id += adders {
				o, err := e.Add("T", write.Record{"id": int64(id)})
				if err != nil {
					fail(err)
					return
				}
				if id%10 == 0 {
					if err := e.RemoveOrdinalFromThisCycle("T", o); err != nil {
						fail(err)
						return
					}
				}
				if rec, ok := e.ObjectRecordAt("T", o); !ok || rec["id"] != int64(id) {
					fail(fmt.Errorf("ordinal %d reads %v, want id %d", o, rec, id))
					return
				}
			}
		}()
	}
	// Keepers: the previous cycle's even ids.
	for g := range 2 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for id := g * 2; id < previous; id += 4 {
				if err := e.AddOrdinalFromPreviousCycle("T", prevOrdinal[id]); err != nil {
					fail(err)
					return
				}
				if !e.IsPopulated("T", prevOrdinal[id]) {
					fail(fmt.Errorf("kept ordinal %d is not populated", prevOrdinal[id]))
					return
				}
			}
		}()
	}
	// Readers.
	wg.Add(1)
	go func() {
		defer wg.Done()
		for id := 0; id < previous; id += 7 {
			if o, err := e.Lookup("T", write.Record{"id": int64(id)}); err != nil || o != prevOrdinal[id] {
				fail(fmt.Errorf("Lookup(id %d) = %d, %v; want %d", id, o, err, prevOrdinal[id]))
				return
			}
			_ = e.PopulatedCount("T")
		}
	}()
	wg.Wait()
	close(errs)
	if err := <-errs; err != nil {
		t.Fatal(err)
	}

	var buf bytes.Buffer
	if err := e.WriteSnapshot(&buf); err != nil {
		t.Fatal(err)
	}
	state, err := read.ReadSnapshot(&buf)
	if err != nil {
		t.Fatal(err)
	}
	ts, _ := state.Type("T")
	var got []int64
	for o := range ts.Object.Ordinals() {
		id, _ := ts.Object.ReadLong(o, "id")
		got = append(got, id)
	}
	slices.Sort(got)
	var want []int64
	for id := range previous + added {
		if (id < previous && id%2 == 0) || (id >= previous && id%10 != 0) {
			want = append(want, int64(id))
		}
	}
	if !slices.Equal(got, want) {
		t.Fatalf("the state holds %d records, want %d", len(got), len(want))
	}
	if n := e.PopulatedCount("T"); n != len(want) {
		t.Fatalf("PopulatedCount = %d, want %d", n, len(want))
	}
}
