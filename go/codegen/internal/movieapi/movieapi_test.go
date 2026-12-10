// SPDX-License-Identifier: Apache-2.0

package movieapi_test

import (
	"bytes"
	"context"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"sort"
	"strings"
	"sync"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/api"
	"github.com/shadow-technologies/hollow-native/go/codegen/internal/movieapi"
	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/read"
)

// checkVersion verifies that a reads exactly the movies of version v,
// through every kind of generated accessor.
func checkVersion(t *testing.T, a *movieapi.MovieAPI, v int, movies int) {
	t.Helper()
	want := map[int64]movieData{}
	for _, id := range movieIDs(v, movies) {
		want[id] = movie(v, id)
	}
	seen := 0
	for m := range a.AllMovie() {
		id, ok := m.ID()
		if !ok {
			t.Fatalf("movie at ordinal %d has a null id", m.Ordinal())
		}
		w, ok := want[id]
		if !ok {
			t.Fatalf("v%d: unexpected movie %d", v, id)
		}
		seen++
		checkMovie(t, m, w)
	}
	if seen != len(want) {
		t.Fatalf("v%d: read %d movies, want %d", v, seen, len(want))
	}
	if got := a.MovieTypeAPI().Count(); got != len(want) {
		t.Fatalf("v%d: Count() = %d, want %d", v, got, len(want))
	}
}

func checkMovie(t *testing.T, m movieapi.Movie, w movieData) {
	t.Helper()
	fail := func(field string, got, want any) {
		t.Helper()
		t.Fatalf("movie %d: %s = %v, want %v", w.id, field, got, want)
	}
	if title, ok := m.TitleAsString(); !ok || title != w.title {
		fail("TitleAsString", title, w.title)
	}
	if ts, ok := m.Title(); !ok {
		fail("Title", ok, true)
	} else if s, _ := ts.Value(); s != w.title || !ts.IsValueEqual(w.title) {
		fail("Title().Value", s, w.title)
	}
	if y, ok := m.ReleaseYear(); ok != (w.releaseYear != nil) || ok && y != *w.releaseYear {
		fail("ReleaseYear", y, w.releaseYear)
	}
	if adult, ok := m.Adult(); !ok || adult != w.adult {
		fail("Adult", adult, w.adult)
	}
	if r, ok := m.Rating(); !ok || r != w.rating {
		fail("Rating", r, w.rating)
	}
	if r, ok := m.Revenue(); ok != (w.revenue != nil) || ok && r != *w.revenue {
		fail("Revenue", r, w.revenue)
	}
	if p, ok := m.Poster(); !ok || !bytes.Equal(p, w.poster) {
		fail("Poster", p, w.poster)
	}
	if s, ok := m.Tagline(); ok != (w.tagline != nil) || ok && (s != *w.tagline || !m.IsTaglineEqual(*w.tagline)) {
		fail("Tagline", s, w.tagline)
	}
	if lead, ok := m.Lead(); ok != (w.lead != nil) {
		fail("Lead present", ok, w.lead != nil)
	} else if ok {
		checkActor(t, lead, *w.lead)
	}
	cast, ok := m.Cast()
	if !ok || cast.Len() != len(w.cast) {
		fail("Cast", cast.Len(), len(w.cast))
	}
	for i, a := range cast.All() {
		checkActor(t, a, w.cast[i])
		if got := cast.Get(i); got != a {
			fail("Cast.Get", got.Ordinal(), a.Ordinal())
		}
	}
	tags, ok := m.Tags()
	if !ok || tags.Len() != len(w.tags) {
		fail("Tags", tags.Len(), len(w.tags))
	}
	var gotTags []string
	for tg := range tags.All() {
		name, _ := tg.NameAsString()
		weight, _ := tg.Weight()
		gotTags = append(gotTags, fmt.Sprint(name, "/", weight))
		if !tags.Contains(tg) {
			fail("Tags.Contains", false, true)
		}
	}
	var wantTags []string
	for _, tg := range w.tags {
		wantTags = append(wantTags, fmt.Sprint(tg.name, "/", tg.weight))
		found, ok := tags.Find(tg.name)
		if name, _ := found.NameAsString(); !ok || name != tg.name {
			fail("Tags.Find("+tg.name+")", name, tg.name)
		}
	}
	if _, ok := tags.Find("no-such-tag"); ok {
		fail("Tags.Find(no-such-tag)", ok, false)
	}
	sort.Strings(gotTags)
	sort.Strings(wantTags)
	if !slices.Equal(gotTags, wantTags) {
		fail("Tags", gotTags, wantTags)
	}
	crew, _ := m.Crew()
	var gotCrew, wantCrew []int32
	for a := range crew.All() {
		id, _ := a.ID()
		gotCrew = append(gotCrew, id)
		if !crew.Contains(a) {
			fail("Crew.Contains", false, true)
		}
	}
	for _, a := range w.crew {
		wantCrew = append(wantCrew, a.id)
	}
	slices.Sort(gotCrew)
	slices.Sort(wantCrew)
	if !slices.Equal(gotCrew, wantCrew) {
		fail("Crew", gotCrew, wantCrew)
	}
	if lead, ok := m.Lead(); ok && crew.Contains(lead) {
		fail("Crew.Contains(lead)", true, false)
	}
	awards, ok := m.Awards()
	if ok != (w.awards != nil) {
		fail("Awards present", ok, w.awards != nil)
	}
	if !ok {
		return
	}
	if awards.Len() != len(w.awards) {
		fail("Awards.Len", awards.Len(), len(w.awards))
	}
	n := 0
	for k, aw := range awards.All() {
		key, _ := k.Value()
		wa, found := w.awards[key]
		year, _ := aw.Year()
		category, _ := aw.CategoryAsString()
		if !found || year != wa.year || category != wa.category {
			fail("Awards["+key+"]", fmt.Sprint(year, category), wa)
		}
		if got, ok := awards.Get(k); !ok || got != aw {
			fail("Awards.Get", got.Ordinal(), aw.Ordinal())
		}
		n++
	}
	if n != len(w.awards) {
		fail("Awards entries", n, len(w.awards))
	}
	for key, wa := range w.awards {
		v, ok := awards.FindValue(key)
		year, _ := v.Year()
		if !ok || year != wa.year {
			fail("Awards.FindValue("+key+")", year, wa.year)
		}
		k, ok := awards.FindKey(key)
		if s, _ := k.Value(); !ok || s != key {
			fail("Awards.FindKey("+key+")", s, key)
		}
	}
	honors, ok := m.Honors()
	if !ok || honors.Len() != len(w.awards) {
		fail("Honors", honors.Len(), len(w.awards))
	}
	for _, wa := range w.awards {
		h, ok := honors.Find(wa.year, wa.category)
		year, _ := h.Year()
		category, _ := h.CategoryAsString()
		if !ok || year != wa.year || category != wa.category {
			fail("Honors.Find", fmt.Sprint(year, category), wa)
		}
		if !honors.Contains(h) {
			fail("Honors.Contains", false, true)
		}
	}
	if _, ok := honors.Find(1999, "category 0"); ok {
		fail("Honors.Find(1999)", ok, false)
	}
	if _, ok := awards.FindValue("award-none"); ok {
		fail("Awards.FindValue(award-none)", ok, false)
	}
}

func checkActor(t *testing.T, a movieapi.Actor, w actorData) {
	t.Helper()
	id, ok := a.ID()
	name, _ := a.NameAsString()
	if !ok || id != w.id || name != w.name {
		t.Fatalf("actor = %d %q, want %d %q", id, name, w.id, w.name)
	}
}

func TestReadSnapshotsAndDeltas(t *testing.T) {
	const movies = 120
	c := buildChain(t, 4, movies)
	engine := c.snapshot(t, 1)
	checkVersion(t, movieapi.NewMovieAPI(engine), 1, movies)
	for v := 2; v <= 4; v++ {
		before := movieapi.NewMovieAPI(engine)
		c.applyDelta(t, &engine, int64(v-1), int64(v))
		checkVersion(t, movieapi.NewMovieAPI(engine), v, movies)
		// An API value keeps reading its own version.
		checkVersion(t, before, v-1, movies)
		checkVersion(t, movieapi.NewMovieAPI(c.snapshot(t, int64(v))), v, movies)
	}
	for v := 3; v >= 1; v-- {
		c.applyDelta(t, &engine, int64(v+1), int64(v))
		checkVersion(t, movieapi.NewMovieAPI(engine), v, movies)
	}
}

func TestMissingTypesAndFields(t *testing.T) {
	c := buildChain(t, 1, 20)
	f, err := openSnapshot(c, 1)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	// Keep Movie without its tagline and without the Actor type.
	filter := read.Filter{IncludeTypes: map[string]bool{}, IncludeFields: map[string]map[string]bool{"Movie": {}}}
	for _, s := range loadSchemas(t) {
		if s.Name != "Actor" {
			filter.IncludeTypes[s.Name] = true
		}
		if s.Name == "Movie" {
			for _, f := range s.Fields {
				if f.Name != "tagline" {
					filter.IncludeFields["Movie"][f.Name] = true
				}
			}
		}
	}
	engine, err := read.ReadSnapshotWithFilter(f, filter)
	if err != nil {
		t.Fatal(err)
	}
	a := movieapi.NewMovieAPI(engine)
	if a.ActorTypeAPI().Count() != 0 || a.ActorTypeAPI().MaxOrdinal() != -1 {
		t.Fatal("filtered-out type has records")
	}
	n := 0
	for m := range a.AllMovie() {
		n++
		if _, ok := m.Tagline(); ok {
			t.Fatal("filtered-out field reads as non-null")
		}
		if lead, ok := m.Lead(); ok {
			if _, ok := lead.ID(); ok {
				t.Fatal("record of a filtered-out type reads a field")
			}
		}
		if _, ok := m.ID(); !ok {
			t.Fatal("id is null")
		}
	}
	if n == 0 {
		t.Fatal("no movies")
	}
}

func TestBindingFollowsConsumer(t *testing.T) {
	const movies = 80
	c := buildChain(t, 5, movies)
	cons, err := consumer.New(consumer.FilesystemRetriever{Root: c.dir})
	if err != nil {
		t.Fatal(err)
	}
	b := movieapi.BindMovieAPI(cons)
	defer b.Close()
	if b.Current().MovieTypeAPI().Count() != 0 {
		t.Fatal("API of an empty consumer has movies")
	}
	ctx := context.Background()
	if err := cons.RefreshTo(ctx, 1); err != nil {
		t.Fatal(err)
	}
	pk, err := movieapi.NewMoviePrimaryKeyIndex(b)
	if err != nil {
		t.Fatal(err)
	}
	defer pk.Close()
	byYear, err := movieapi.NewMovieHashIndex(b, "releaseYear")
	if err != nil {
		t.Fatal(err)
	}
	defer byYear.Close()
	actors, err := movieapi.NewActorUniqueKeyIndex(b, "id")
	if err != nil {
		t.Fatal(err)
	}
	defer actors.Close()

	for _, v := range []int{1, 2, 3, 5, 4, 2, 5} {
		if err := cons.RefreshTo(ctx, int64(v)); err != nil {
			t.Fatal(err)
		}
		a := b.Current()
		checkVersion(t, a, v, movies)
		for id := int64(1); id <= movies+2; id++ {
			m, ok := pk.Find(id)
			wantOK := slices.Contains(movieIDs(v, movies), id)
			if ok != wantOK {
				t.Fatalf("v%d: pk.Find(%d) ok = %v, want %v", v, id, ok, wantOK)
			}
			if ok {
				if m.API() != a {
					t.Fatalf("v%d: pk.Find returned a record of another API version", v)
				}
				checkMovie(t, m, movie(v, id))
			}
		}
		year := int32(1950 + 13)
		var want []int64
		for _, id := range movieIDs(v, movies) {
			if w := movie(v, id); w.releaseYear != nil && *w.releaseYear == year {
				want = append(want, id)
			}
		}
		var got []int64
		for _, m := range byYear.Find(year) {
			id, _ := m.ID()
			got = append(got, id)
		}
		slices.Sort(got)
		if !slices.Equal(got, want) {
			t.Fatalf("v%d: movies of %d = %v, want %v", v, year, got, want)
		}
		if lead, ok := actors.Find(int32(5)); !ok {
			t.Fatalf("v%d: actor 5 not found", v)
		} else {
			checkActor(t, lead, actor(5))
		}
	}
}

// TestBindingConcurrentReaders reads through the binding and its indexes
// while the consumer refreshes back and forth; run it with -race.
func TestBindingConcurrentReaders(t *testing.T) {
	const movies = 60
	c := buildChain(t, 4, movies)
	cons, err := consumer.New(consumer.FilesystemRetriever{Root: c.dir})
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	if err := cons.RefreshTo(ctx, 1); err != nil {
		t.Fatal(err)
	}
	b := movieapi.BindMovieAPI(cons)
	defer b.Close()
	pk, err := movieapi.NewMoviePrimaryKeyIndex(b)
	if err != nil {
		t.Fatal(err)
	}
	stop := make(chan struct{})
	var wg sync.WaitGroup
	errs := make(chan error, 8)
	for r := 0; r < 4; r++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for {
				select {
				case <-stop:
					return
				default:
				}
				for id := int64(1); id <= movies; id++ {
					m, ok := pk.Find(id)
					if !ok {
						continue
					}
					// The record must belong to a version that holds it.
					if got, _ := m.ID(); got != id {
						errs <- fmt.Errorf("pk.Find(%d) returned movie %d", id, got)
						return
					}
				}
				a := b.Current()
				for m := range a.AllMovie() {
					if _, ok := m.TitleAsString(); !ok {
						errs <- fmt.Errorf("movie %d has no title", m.Ordinal())
						return
					}
				}
			}
		}()
	}
	for i := 0; i < 12; i++ {
		v := int64(1 + i%4)
		if i%8 >= 4 {
			v = int64(4 - i%4)
		}
		if err := cons.RefreshTo(ctx, v); err != nil {
			t.Fatal(err)
		}
	}
	close(stop)
	wg.Wait()
	close(errs)
	for err := range errs {
		t.Error(err)
	}
	checkVersion(t, b.Current(), int(cons.Version()), movies)
}

func TestStaticBindingIndexes(t *testing.T) {
	c := buildChain(t, 1, 30)
	a := movieapi.NewMovieAPI(c.snapshot(t, 1))
	pk, err := movieapi.NewMoviePrimaryKeyIndex(api.Static(a))
	if err != nil {
		t.Fatal(err)
	}
	m, ok := pk.Find(int64(3))
	if !ok || m.API() != a {
		t.Fatal("pk.Find(3) on a static binding")
	}
	checkMovie(t, m, movie(1, 3))
}

func TestHandlesDoNotAllocate(t *testing.T) {
	c := buildChain(t, 1, 50)
	a := movieapi.NewMovieAPI(c.snapshot(t, 1))
	allocs := testing.AllocsPerRun(20, func() {
		for m := range a.AllMovie() {
			m.ID()
			m.ReleaseYear()
			m.Adult()
			m.Rating()
			m.Revenue()
			if lead, ok := m.Lead(); ok {
				lead.ID()
			}
			if cast, ok := m.Cast(); ok {
				for _, x := range cast.All() {
					x.ID()
				}
				for x := range cast.Values() {
					x.ID()
				}
			}
			if tags, ok := m.Tags(); ok {
				for tg := range tags.All() {
					tg.Weight()
				}
				tags.Find("tag-3")
			}
			if awards, ok := m.Awards(); ok {
				for k, v := range awards.All() {
					k.Ordinal()
					v.Year()
				}
				awards.FindValue("award-1")
			}
		}
	})
	if allocs != 0 && strings.HasPrefix(runtime.Version(), "go1.23.") {
		// Go 1.23 moves the body of a range loop over these iterators to the
		// heap (they range over another iterator); Go 1.24 and later do not.
		t.Skipf("reading scalars, references and collections allocated %.1f times per pass: expected with %s, which keeps range-over-func loop bodies on the heap; Go 1.24 and later allocate nothing", allocs, runtime.Version())
	}
	if allocs != 0 {
		t.Fatalf("reading scalars, references and collections allocated %.1f times per pass", allocs)
	}
}

// TestBindingAfterFailedRefresh: a refresh that loads a snapshot and then
// fails on a delta restores the consumer's earlier state without a
// transition event; the binding must follow it back.
func TestBindingAfterFailedRefresh(t *testing.T) {
	c := buildChain(t, 3, 20)
	for _, name := range []string{"snapshot-1", "snapshot-3"} {
		if err := os.Remove(filepath.Join(c.dir, name)); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.WriteFile(filepath.Join(c.dir, "delta-2-3"), []byte("corrupt"), 0o644); err != nil {
		t.Fatal(err)
	}
	cons, err := consumer.New(consumer.FilesystemRetriever{Root: c.dir})
	if err != nil {
		t.Fatal(err)
	}
	b := movieapi.BindMovieAPI(cons)
	defer b.Close()
	if err := cons.RefreshTo(context.Background(), 3); err == nil {
		t.Fatal("refresh over a corrupt delta succeeded")
	}
	if got, want := b.Current().MovieTypeAPI().Count(), cons.Engine(); got != 0 || len(want.Types) != 0 {
		t.Fatalf("after the failed refresh the binding reads %d movies; the consumer holds %d types", got, len(want.Types))
	}
	if err := cons.RefreshTo(context.Background(), 2); err != nil {
		t.Fatal(err)
	}
	checkVersion(t, b.Current(), 2, 20)
}

// TestLookupsDoNotAllocate covers the generated lookups an application makes
// per request: hash-key finds in sets and maps, Contains and Get, and the
// primary-key and hash indexes over a binding that follows a consumer.
func TestLookupsDoNotAllocate(t *testing.T) {
	c := buildChain(t, 2, 40)
	cons, err := consumer.New(consumer.FilesystemRetriever{Root: c.dir})
	if err != nil {
		t.Fatal(err)
	}
	b := movieapi.BindMovieAPI(cons)
	defer b.Close()
	if err := cons.RefreshTo(context.Background(), 2); err != nil {
		t.Fatal(err)
	}
	moviePK, err := movieapi.NewMoviePrimaryKeyIndex(b)
	if err != nil {
		t.Fatal(err)
	}
	defer moviePK.Close()
	actorPK, err := movieapi.NewActorPrimaryKeyIndex(b)
	if err != nil {
		t.Fatal(err)
	}
	defer actorPK.Close()
	awardPK, err := movieapi.NewAwardPrimaryKeyIndex(b)
	if err != nil {
		t.Fatal(err)
	}
	defer awardPK.Close()
	byYear, err := movieapi.NewMovieHashIndex(b, "releaseYear")
	if err != nil {
		t.Fatal(err)
	}
	defer byYear.Close()
	byTitle, err := movieapi.NewMovieHashIndex(b, "title")
	if err != nil {
		t.Fatal(err)
	}
	defer byTitle.Close()
	byYearAndAdult, err := movieapi.NewMovieHashIndex(b, "releaseYear", "adult")
	if err != nil {
		t.Fatal(err)
	}
	defer byYearAndAdult.Close()
	actorsByName, err := movieapi.NewActorUniqueKeyIndex(b, "name")
	if err != nil {
		t.Fatal(err)
	}
	defer actorsByName.Close()

	m, ok := moviePK.Find(1) // id 1 has awards, honors, tags and a lead
	if !ok {
		t.Fatal("movie 1 not found")
	}
	tags, _ := m.Tags()
	awards, _ := m.Awards()
	honors, _ := m.Honors()
	crew, _ := m.Crew()
	tag, _ := tags.Find("tag-1")
	honor, ok := honors.Find(2000, "category 0")
	if !ok {
		t.Fatal("honor not found")
	}
	awardKey, ok := awards.FindKey("award-1")
	if !ok {
		t.Fatal("award not found")
	}
	if got, ok := awardPK.Find(2000, "category 0"); !ok || got != honor {
		t.Fatalf("AwardPrimaryKeyIndex.Find = %v, %t; want %v", got, ok, honor)
	}
	if got, ok := actorsByName.FindString("actor 3"); !ok {
		t.Fatal("actor 3 not found by name")
	} else if id, _ := got.ID(); id != 3 {
		t.Fatalf("actor by name: id %d", id)
	}
	if n := byYearAndAdult.FindMatches(int32(1951), false).Len(); n == 0 {
		t.Fatal("no movie of 1951 that is not adult")
	}

	var sink int
	for name, fn := range map[string]func(){
		"Set.Find":                        func() { _, ok := tags.Find("tag-1"); sink += btoi(ok) },
		"Set.Find composite":              func() { _, ok := honors.Find(2000, "category 0"); sink += btoi(ok) },
		"Set.Contains (hash key)":         func() { sink += btoi(tags.Contains(tag)) },
		"Set.Contains (no hash key)":      func() { sink += btoi(crew.Contains(movieapi.Actor{})) },
		"Map.FindEntry":                   func() { _, _, ok := awards.FindEntry("award-1"); sink += btoi(ok) },
		"Map.Get":                         func() { _, ok := awards.Get(awardKey); sink += btoi(ok) },
		"PrimaryKeyIndex.Find long":       func() { _, ok := moviePK.Find(7); sink += btoi(ok) },
		"PrimaryKeyIndex.Find int":        func() { _, ok := actorPK.Find(3); sink += btoi(ok) },
		"PrimaryKeyIndex.Find composite":  func() { _, ok := awardPK.Find(2000, "category 0"); sink += btoi(ok) },
		"PrimaryKeyIndex.Find miss":       func() { _, ok := moviePK.Find(123456); sink += btoi(ok) },
		"UniqueKeyIndex.Find":             func() { _, ok := actorsByName.Find("actor 3"); sink += btoi(ok) },
		"UniqueKeyIndex.FindString":       func() { _, ok := actorsByName.FindString("actor 3"); sink += btoi(ok) },
		"HashIndex.FindMatches":           func() { sink += byYear.FindMatches(int32(1951)).Len() },
		"HashIndex.FindMatchesInt64":      func() { sink += byYear.FindMatchesInt64(1951).Len() },
		"HashIndex.FindMatchesString":     func() { sink += byTitle.FindMatchesString("movie 3").Len() },
		"HashIndex.FindMatches composite": func() { sink += byYearAndAdult.FindMatches(int32(1951), false).Len() },
		"HashIndex.FindMatches iterate": func() {
			for r := range byYear.FindMatches(int32(1951)).All() {
				sink += int(r.Ordinal())
			}
		},
	} {
		if _, ok := cons.Engine().Type("Movie"); !ok {
			t.Fatal("no Movie type")
		}
		if n := testing.AllocsPerRun(100, fn); n != 0 {
			t.Errorf("%s: %v allocations per lookup", name, n)
		}
	}
	_ = sink
}

func btoi(b bool) int {
	if b {
		return 1
	}
	return 0
}

// api.NewHashIndexSelect selects another type than it queries: the leads of
// the movies of a year, as records of the API version they were found in.
func TestHashIndexSelectsAnotherType(t *testing.T) {
	c := buildChain(t, 3, 40)
	cons, err := consumer.New(consumer.FilesystemRetriever{Root: c.dir})
	if err != nil {
		t.Fatal(err)
	}
	b := movieapi.BindMovieAPI(cons)
	defer b.Close()
	ctx := context.Background()
	if err := cons.RefreshTo(ctx, 1); err != nil {
		t.Fatal(err)
	}
	leadsByYear, err := api.NewHashIndexSelect(b, "Movie", "lead", (*movieapi.MovieAPI).Actor, "releaseYear")
	if err != nil {
		t.Fatal(err)
	}
	defer leadsByYear.Close()
	for _, v := range []int64{1, 2, 3} {
		if err := cons.RefreshTo(ctx, v); err != nil {
			t.Fatal(err)
		}
		a := b.Current()
		checked := 0
		for movie := range a.AllMovie() {
			year, hasYear := movie.ReleaseYear()
			lead, ok := movie.Lead()
			if !ok || !hasYear {
				continue
			}
			m := leadsByYear.FindMatches(year)
			if m.API() != a {
				t.Fatalf("v%d: %d matches for year %d, of another API version", v, m.Len(), year)
			}
			found := false
			for actor := range m.All() {
				found = found || actor.Ordinal() == lead.Ordinal()
			}
			if !found {
				t.Fatalf("v%d: the lead of a %d movie is not among the leads of %d", v, year, year)
			}
			checked++
		}
		if checked == 0 {
			t.Fatalf("v%d: no movie has a lead", v)
		}
	}
}
