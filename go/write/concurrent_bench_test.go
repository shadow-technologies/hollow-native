// SPDX-License-Identifier: Apache-2.0

package write_test

import (
	"fmt"
	"io"
	"sync"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// benchSchemas is a small model: Movie references a String title and a
// list of Actor, Actor references a String name. Actors and titles repeat,
// so adds both hit existing records and assign new ones.
var benchSchemas = []schema.Schema{
	must(schema.Object("String", []schema.Field{{Name: "value", Type: schema.String}})),
	must(schema.Object("Actor", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "name", Type: schema.Reference, ReferencedType: "String"},
	})),
	must(schema.List("ListOfActor", "Actor")),
	must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
		{Name: "year", Type: schema.Int},
		{Name: "rating", Type: schema.Double},
		{Name: "actors", Type: schema.Reference, ReferencedType: "ListOfActor"},
	})),
}

var (
	benchActorNames = benchStrings("actor ", 5000)
	benchTitles     = benchStrings("title ", 20000)
)

func benchStrings(prefix string, n int) []string {
	out := make([]string, n)
	for i := range out {
		out[i] = fmt.Sprint(prefix, i)
	}
	return out
}

// benchWorker adds movies with its own records.
type benchWorker struct {
	e                 *write.Engine
	str, actor, movie *write.ObjectRecord
	refs              []write.Ref
}

func newBenchWorker(b *testing.B, e *write.Engine) *benchWorker {
	w := &benchWorker{e: e}
	var err error
	if w.str, err = e.NewObjectRecord("String"); err != nil {
		b.Fatal(err)
	}
	if w.actor, err = e.NewObjectRecord("Actor"); err != nil {
		b.Fatal(err)
	}
	if w.movie, err = e.NewObjectRecord("Movie"); err != nil {
		b.Fatal(err)
	}
	return w
}

func (w *benchWorker) addString(s string) int32 {
	w.str.Reset()
	w.str.SetString("value", s)
	o, err := w.e.AddObject(w.str)
	if err != nil {
		panic(err)
	}
	return o
}

func (w *benchWorker) addMovie(i int) error {
	w.refs = w.refs[:0]
	for a := range 3 {
		id := (i*7 + a*13) % 5000 // actors repeat across movies
		w.actor.Reset()
		w.actor.SetLong("id", int64(id))
		w.actor.SetReference("name", w.addString(benchActorNames[id]))
		o, err := w.e.AddObject(w.actor)
		if err != nil {
			return err
		}
		w.refs = append(w.refs, write.Ref(o))
	}
	list, err := w.e.AddList("ListOfActor", w.refs)
	if err != nil {
		return err
	}
	w.movie.Reset()
	w.movie.SetLong("id", int64(i))
	w.movie.SetReference("title", w.addString(benchTitles[i%20000]))
	w.movie.SetInt("year", int32(1950+i%70))
	w.movie.SetDouble("rating", float64(i%100)/10)
	w.movie.SetReference("actors", list)
	_, err = w.e.AddObject(w.movie)
	return err
}

// BenchmarkConcurrentAdd populates a cycle of 40,000 movies (about 250,000
// adds, a third of them hitting existing records) from 1, 2 and 4
// goroutines adding to the same types. ns/op is per movie.
func BenchmarkConcurrentAdd(b *testing.B) {
	const movies = 40000
	for _, goroutines := range []int{1, 2, 4} {
		b.Run(fmt.Sprintf("goroutines=%d", goroutines), func(b *testing.B) {
			b.ReportAllocs()
			for range b.N {
				b.StopTimer()
				e := write.New()
				for _, s := range benchSchemas {
					if err := e.AddType(s); err != nil {
						b.Fatal(err)
					}
				}
				b.StartTimer()
				var wg sync.WaitGroup
				for g := range goroutines {
					wg.Add(1)
					go func() {
						defer wg.Done()
						// Each goroutine builds its own records: records
						// allocated together by one goroutine share cache
						// lines, which then bounce between the goroutines.
						w := newBenchWorker(b, e)
						for i := g; i < movies; i += goroutines {
							if err := w.addMovie(i); err != nil {
								panic(err)
							}
						}
					}()
				}
				wg.Wait()
			}
			b.ReportMetric(float64(b.Elapsed().Nanoseconds())/float64(b.N*movies), "ns/movie")
			b.ReportMetric(float64(b.N*movies)/b.Elapsed().Seconds(), "movies/s")
		})
	}
}

// BenchmarkConcurrentAddPrivate does the work of BenchmarkConcurrentAdd
// with one engine per goroutine, nothing shared: the scaling this machine
// allows for this workload, to compare the shared engine's against.
func BenchmarkConcurrentAddPrivate(b *testing.B) {
	const movies = 40000
	for _, goroutines := range []int{1, 2, 4} {
		b.Run(fmt.Sprintf("goroutines=%d", goroutines), func(b *testing.B) {
			for range b.N {
				b.StopTimer()
				engines := make([]*write.Engine, goroutines)
				for g := range engines {
					engines[g] = write.New()
					for _, s := range benchSchemas {
						_ = engines[g].AddType(s)
					}
				}
				b.StartTimer()
				var wg sync.WaitGroup
				for g, e := range engines {
					wg.Add(1)
					go func() {
						defer wg.Done()
						w := newBenchWorker(b, e)
						for i := g; i < movies; i += goroutines {
							_ = w.addMovie(i)
						}
					}()
				}
				wg.Wait()
			}
			b.ReportMetric(float64(b.Elapsed().Nanoseconds())/float64(b.N*movies), "ns/movie")
		})
	}
}

// BenchmarkConcurrentAddNextCycle populates the cycle after one with the
// same 40,000 movies, from 1, 2 and 4 goroutines: the common producer case,
// where nearly every add finds a record of the previous cycle. ns/op is
// per movie.
func BenchmarkConcurrentAddNextCycle(b *testing.B) {
	const movies = 40000
	populate := func(e *write.Engine, goroutines int) {
		var wg sync.WaitGroup
		for g := range goroutines {
			wg.Add(1)
			go func() {
				defer wg.Done()
				w := newBenchWorker(b, e)
				for i := g; i < movies; i += goroutines {
					if err := w.addMovie(i); err != nil {
						panic(err)
					}
				}
			}()
		}
		wg.Wait()
	}
	for _, goroutines := range []int{1, 2, 4} {
		b.Run(fmt.Sprintf("goroutines=%d", goroutines), func(b *testing.B) {
			for range b.N {
				b.StopTimer()
				e := write.New()
				for _, s := range benchSchemas {
					if err := e.AddType(s); err != nil {
						b.Fatal(err)
					}
				}
				populate(e, goroutines)
				if err := e.WriteSnapshot(io.Discard); err != nil {
					b.Fatal(err)
				}
				e.PrepareForNextCycle()
				b.StartTimer()
				populate(e, goroutines)
			}
			b.ReportMetric(float64(b.Elapsed().Nanoseconds())/float64(b.N*movies), "ns/movie")
		})
	}
}
