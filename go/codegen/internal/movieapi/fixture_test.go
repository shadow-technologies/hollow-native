// SPDX-License-Identifier: Apache-2.0

package movieapi_test

import (
	"bytes"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// The fixture is a chain of versions of a movie data set covering every
// field type, references, a list, sets with and without a hash key, and a
// hash-keyed map. Version v holds the movies movieIDs(v), each with the data
// movie(v, id).

type actorData struct {
	id   int32
	name string
}

type tagData struct {
	name   string
	weight int32
}

type awardData struct {
	year     int32
	category string
}

type movieData struct {
	id          int64
	title       string
	releaseYear *int32
	adult       bool
	rating      float32
	revenue     *float64
	poster      []byte
	tagline     *string
	lead        *actorData
	cast        []actorData
	tags        []tagData
	crew        []actorData
	awards      map[string]awardData
}

func movieIDs(v int, n int) []int64 {
	var ids []int64
	for id := int64(1); id <= int64(n); id++ {
		if (id+int64(v))%11 != 0 {
			ids = append(ids, id)
		}
	}
	return ids
}

func actor(id int32) actorData { return actorData{id: id, name: fmt.Sprintf("actor %d", id)} }

func movie(v int, id int64) movieData {
	m := movieData{
		id:     id,
		title:  fmt.Sprintf("movie %d", id),
		adult:  id%2 == 0,
		rating: float32(id%10) / 2,
		poster: []byte{byte(id), byte(id >> 8), 0xff},
	}
	if id%4 == 0 {
		m.title = fmt.Sprintf("movie %d (v%d)", id, v)
	}
	if id%7 != 0 {
		y := int32(1950 + id%70)
		m.releaseYear = &y
	}
	if id%5 != 0 {
		r := float64(id) * 1000.5
		m.revenue = &r
	}
	if id%3 != 0 {
		s := fmt.Sprintf("tagline %d é\U0001F600", id)
		m.tagline = &s
	}
	if id%6 != 0 {
		a := actor(int32(id % 17))
		m.lead = &a
	}
	for i := int64(0); i < id%5; i++ {
		m.cast = append(m.cast, actor(int32((id+i)%23)))
	}
	for i := int64(0); i < id%4; i++ {
		m.tags = append(m.tags, tagData{name: fmt.Sprintf("tag-%d", (id+i)%9), weight: int32(i)})
	}
	for i := int64(0); i < id%3; i++ {
		m.crew = append(m.crew, actor(int32(100+(id*3+i)%13)))
	}
	if id%2 == 1 {
		m.awards = map[string]awardData{}
		for i := int64(0); i < 1+id%3; i++ {
			m.awards[fmt.Sprintf("award-%d", (id+i)%7)] = awardData{year: int32(2000 + i), category: fmt.Sprintf("category %d", i)}
		}
	}
	return m
}

// chain is the blobs of versions 1..n in Hollow's filesystem layout.
type chain struct {
	dir      string
	versions []int64
	movies   int
}

func loadSchemas(t testing.TB) []schema.Schema {
	t.Helper()
	text, err := os.ReadFile("movie.hollow")
	if err != nil {
		t.Fatal(err)
	}
	schemas, err := schema.ParseAll(string(text))
	if err != nil {
		t.Fatal(err)
	}
	return schemas
}

// buildChain produces n versions of movies movies with one write engine, as
// a producer does.
func buildChain(t testing.TB, n, movies int) *chain {
	t.Helper()
	c := &chain{dir: t.TempDir(), movies: movies}
	e := write.New()
	for _, s := range loadSchemas(t) {
		if err := e.AddType(s); err != nil {
			t.Fatal(err)
		}
	}
	for v := 1; v <= n; v++ {
		if v > 1 {
			e.PrepareForNextCycle()
		}
		for _, id := range movieIDs(v, movies) {
			addMovie(t, e, movie(v, id))
		}
		write := func(name string, fn func(*bytes.Buffer) error) {
			var b bytes.Buffer
			if err := fn(&b); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(filepath.Join(c.dir, name), b.Bytes(), 0o644); err != nil {
				t.Fatal(err)
			}
		}
		write(fmt.Sprintf("snapshot-%d", v), func(b *bytes.Buffer) error { return e.WriteSnapshot(b) })
		if v > 1 {
			write(fmt.Sprintf("delta-%d-%d", v-1, v), func(b *bytes.Buffer) error { return e.WriteDelta(b) })
			write(fmt.Sprintf("reversedelta-%d-%d", v, v-1), func(b *bytes.Buffer) error { return e.WriteReverseDelta(b) })
		}
		c.versions = append(c.versions, int64(v))
	}
	return c
}

func (c *chain) snapshot(t testing.TB, v int64) read.Engine {
	t.Helper()
	f, err := os.Open(filepath.Join(c.dir, fmt.Sprintf("snapshot-%d", v)))
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	engine, err := read.ReadSnapshot(f)
	if err != nil {
		t.Fatal(err)
	}
	return engine
}

func (c *chain) applyDelta(t testing.TB, engine *read.Engine, from, to int64) {
	t.Helper()
	name := fmt.Sprintf("delta-%d-%d", from, to)
	if to < from {
		name = "reverse" + name
	}
	f, err := os.Open(filepath.Join(c.dir, name))
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	if err := engine.ApplyDelta(f); err != nil {
		t.Fatal(err)
	}
}

func addMovie(t testing.TB, e *write.Engine, m movieData) {
	t.Helper()
	str := func(s string) write.Ref {
		o, err := e.AddString(s)
		if err != nil {
			t.Fatal(err)
		}
		return write.Ref(o)
	}
	add := func(typ string, r write.Record) write.Ref {
		o, err := e.Add(typ, r)
		if err != nil {
			t.Fatal(err)
		}
		return write.Ref(o)
	}
	addActor := func(a actorData) write.Ref { return add("Actor", write.Record{"id": a.id, "name": str(a.name)}) }
	r := write.Record{
		"id":     m.id,
		"title":  str(m.title),
		"adult":  m.adult,
		"rating": m.rating,
		"poster": m.poster,
	}
	if m.releaseYear != nil {
		r["releaseYear"] = *m.releaseYear
	}
	if m.revenue != nil {
		r["revenue"] = *m.revenue
	}
	if m.tagline != nil {
		r["tagline"] = *m.tagline
	}
	if m.lead != nil {
		r["lead"] = addActor(*m.lead)
	}
	var cast, crew, tags []write.Ref
	for _, a := range m.cast {
		cast = append(cast, addActor(a))
	}
	for _, a := range m.crew {
		crew = append(crew, addActor(a))
	}
	for _, tg := range m.tags {
		tags = append(tags, add("Tag", write.Record{"name": str(tg.name), "weight": tg.weight}))
	}
	collection := func(o int32, err error) write.Ref {
		if err != nil {
			t.Fatal(err)
		}
		return write.Ref(o)
	}
	r["cast"] = collection(e.AddList("ListOfActor", cast))
	r["crew"] = collection(e.AddSet("SetOfActor", crew))
	r["tags"] = collection(e.AddSet("SetOfTag", tags))
	if m.awards != nil {
		keys := make([]string, 0, len(m.awards))
		for k := range m.awards {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		var entries []write.MapEntry
		for _, k := range keys {
			a := m.awards[k]
			entries = append(entries, write.MapEntry{Key: str(k), Value: add("Award", write.Record{"year": a.year, "category": str(a.category)})})
		}
		r["awards"] = collection(e.AddMap("MapOfStringToAward", entries))
		var honors []write.Ref
		for _, en := range entries {
			honors = append(honors, en.Value)
		}
		r["honors"] = collection(e.AddSet("SetOfAward", honors))
	}
	add("Movie", r)
}

func openSnapshot(c *chain, v int64) (*os.File, error) {
	return os.Open(filepath.Join(c.dir, fmt.Sprintf("snapshot-%d", v)))
}
