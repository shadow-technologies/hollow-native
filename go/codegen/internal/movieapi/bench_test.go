// SPDX-License-Identifier: Apache-2.0

package movieapi_test

import (
	"testing"

	"github.com/shadow-technologies/hollow-native/go/codegen/internal/movieapi"
	"github.com/shadow-technologies/hollow-native/go/read"
)

// The benchmarks read the same snapshot through the generated API and
// through the generic read API (with field positions resolved up front, the
// fastest way to use it), and report the cost per field read.

const benchMovies = 5000

var benchEngine read.Engine

func benchState(b *testing.B) read.Engine {
	if benchEngine.Types == nil {
		benchEngine = buildChain(b, 1, benchMovies).snapshot(b, 1)
	}
	return benchEngine
}

var sink int64

// scalarFields is how many fields each pass reads per movie.
const scalarFields = 11

func BenchmarkReadScalarsAndReferences(b *testing.B) {
	engine := benchState(b)
	b.Run("generated", func(b *testing.B) {
		a := movieapi.NewMovieAPI(engine)
		b.ReportAllocs()
		b.ResetTimer()
		var n int
		for range b.N {
			var acc int64
			for m := range a.AllMovie() {
				id, _ := m.ID()
				y, _ := m.ReleaseYear()
				adult, _ := m.Adult()
				r, _ := m.Rating()
				rev, _ := m.Revenue()
				title, _ := m.Title()
				lead, _ := m.Lead()
				cast, _ := m.Cast()
				tags, _ := m.Tags()
				crew, _ := m.Crew()
				awards, _ := m.Awards()
				acc += id + int64(y) + int64(r) + int64(rev) + int64(title.Ordinal()+lead.Ordinal()+cast.Ordinal()+tags.Ordinal()+crew.Ordinal()+awards.Ordinal())
				if adult {
					acc++
				}
				n++
			}
			sink += acc
		}
		b.ReportMetric(float64(b.Elapsed().Nanoseconds())/float64(n*scalarFields), "ns/field")
	})
	b.Run("generic", func(b *testing.B) {
		t, _ := engine.Type("Movie")
		s := t.Object
		fID, fYear, fAdult, fRating, fRevenue := s.FieldIndex("id"), s.FieldIndex("releaseYear"), s.FieldIndex("adult"), s.FieldIndex("rating"), s.FieldIndex("revenue")
		fTitle, fLead, fCast, fTags, fCrew, fAwards := s.FieldIndex("title"), s.FieldIndex("lead"), s.FieldIndex("cast"), s.FieldIndex("tags"), s.FieldIndex("crew"), s.FieldIndex("awards")
		b.ReportAllocs()
		b.ResetTimer()
		var n int
		for range b.N {
			var acc int64
			for o := range read.PopulatedOrdinals(s.Populated) {
				id, _ := s.ReadLongByIndex(o, fID)
				y, _ := s.ReadIntByIndex(o, fYear)
				adult, _ := s.ReadBoolByIndex(o, fAdult)
				r, _ := s.ReadFloatByIndex(o, fRating)
				rev, _ := s.ReadDoubleByIndex(o, fRevenue)
				title, _ := s.ReadOrdinalByIndex(o, fTitle)
				lead, _ := s.ReadOrdinalByIndex(o, fLead)
				cast, _ := s.ReadOrdinalByIndex(o, fCast)
				tags, _ := s.ReadOrdinalByIndex(o, fTags)
				crew, _ := s.ReadOrdinalByIndex(o, fCrew)
				awards, _ := s.ReadOrdinalByIndex(o, fAwards)
				acc += id + int64(y) + int64(r) + int64(rev) + int64(title+lead+cast+tags+crew+awards)
				if adult {
					acc++
				}
				n++
			}
			sink += acc
		}
		b.ReportMetric(float64(b.Elapsed().Nanoseconds())/float64(n*scalarFields), "ns/field")
	})
}

func BenchmarkReadStrings(b *testing.B) {
	engine := benchState(b)
	b.Run("generated", func(b *testing.B) {
		a := movieapi.NewMovieAPI(engine)
		b.ReportAllocs()
		b.ResetTimer()
		var n int
		for range b.N {
			for m := range a.AllMovie() {
				s, _ := m.Tagline()
				p, _ := m.Poster()
				sink += int64(len(s) + len(p))
				n++
			}
		}
		b.ReportMetric(float64(b.Elapsed().Nanoseconds())/float64(n*2), "ns/field")
	})
	b.Run("generic", func(b *testing.B) {
		t, _ := engine.Type("Movie")
		s := t.Object
		fTagline, fPoster := s.FieldIndex("tagline"), s.FieldIndex("poster")
		b.ReportAllocs()
		b.ResetTimer()
		var n int
		for range b.N {
			for o := range read.PopulatedOrdinals(s.Populated) {
				str, _ := s.ReadStringByIndex(o, fTagline)
				p, _ := s.ReadBytesByIndex(o, fPoster)
				sink += int64(len(str) + len(p))
				n++
			}
		}
		b.ReportMetric(float64(b.Elapsed().Nanoseconds())/float64(n*2), "ns/field")
	})
}

// BenchmarkReadCollections follows each movie's list, sets and map and reads
// an int field of every element.
func BenchmarkReadCollections(b *testing.B) {
	engine := benchState(b)
	b.Run("generated", func(b *testing.B) {
		a := movieapi.NewMovieAPI(engine)
		b.ReportAllocs()
		b.ResetTimer()
		var n int
		for range b.N {
			var acc int64
			for m := range a.AllMovie() {
				cast, _ := m.Cast()
				for x := range cast.Values() {
					id, _ := x.ID()
					acc += int64(id)
					n++
				}
				tags, _ := m.Tags()
				for tg := range tags.All() {
					w, _ := tg.Weight()
					acc += int64(w)
					n++
				}
				if awards, ok := m.Awards(); ok {
					for k, v := range awards.All() {
						y, _ := v.Year()
						acc += int64(y + k.Ordinal())
						n++
					}
				}
			}
			sink += acc
		}
		b.ReportMetric(float64(b.Elapsed().Nanoseconds())/float64(n), "ns/element")
	})
	b.Run("generic", func(b *testing.B) {
		mt, _ := engine.Type("Movie")
		lt, _ := engine.Type("ListOfActor")
		st, _ := engine.Type("SetOfTag")
		at, _ := engine.Type("MapOfStringToAward")
		act, _ := engine.Type("Actor")
		tag, _ := engine.Type("Tag")
		award, _ := engine.Type("Award")
		s := mt.Object
		fCast, fTags, fAwards := s.FieldIndex("cast"), s.FieldIndex("tags"), s.FieldIndex("awards")
		fActorID, fWeight, fYear := act.Object.FieldIndex("id"), tag.Object.FieldIndex("weight"), award.Object.FieldIndex("year")
		b.ReportAllocs()
		b.ResetTimer()
		var n int
		for range b.N {
			var acc int64
			for o := range read.PopulatedOrdinals(s.Populated) {
				cast, _ := s.ReadOrdinalByIndex(o, fCast)
				for e := range lt.List.Values(cast) {
					id, _ := act.Object.ReadIntByIndex(e, fActorID)
					acc += int64(id)
					n++
				}
				tags, _ := s.ReadOrdinalByIndex(o, fTags)
				for e := range st.Set.Values(tags) {
					w, _ := tag.Object.ReadIntByIndex(e, fWeight)
					acc += int64(w)
					n++
				}
				if awards, ok := s.ReadOrdinalByIndex(o, fAwards); ok {
					for k, v := range at.Map.All(awards) {
						y, _ := award.Object.ReadIntByIndex(v, fYear)
						acc += int64(y + k)
						n++
					}
				}
			}
			sink += acc
		}
		b.ReportMetric(float64(b.Elapsed().Nanoseconds())/float64(n), "ns/element")
	})
}
