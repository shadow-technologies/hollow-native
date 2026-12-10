// SPDX-License-Identifier: Apache-2.0

package index

import (
	"bytes"
	"fmt"
	"math/rand"
	"runtime"
	"sync"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// The benchmarks mirror the parity suite's primary-key-index and hash-index
// workloads: Title records with a unique LONG id and an INT year of 120
// values.

const benchRecords = 40000

var (
	benchOnce   sync.Once
	benchBlob   []byte
	benchIDs    []int64
	benchYears  []int32
	sinkOrdinal int32
	sinkSum     uint64
)

func benchSnapshot(b *testing.B) read.Engine {
	b.Helper()
	benchOnce.Do(func() {
		title, err := schema.Object("Title", []schema.Field{
			{Name: "id", Type: schema.Long},
			{Name: "name", Type: schema.String},
			{Name: "year", Type: schema.Int},
			{Name: "rating", Type: schema.Float},
		}, "id")
		if err != nil {
			panic(err)
		}
		w := write.New()
		if err := w.AddType(title); err != nil {
			panic(err)
		}
		rng := rand.New(rand.NewSource(1))
		for n := 0; n < benchRecords; n++ {
			id := rng.Int63n(1 << 40)
			year := int32(1900 + rng.Intn(120))
			if _, err := w.Add("Title", write.Record{"id": id, "name": fmt.Sprintf("title %d", id), "year": year, "rating": float32(n % 10)}); err != nil {
				panic(err)
			}
			benchIDs = append(benchIDs, id, -id-1)
			benchYears = append(benchYears, year)
		}
		var buf bytes.Buffer
		if err := w.WriteSnapshot(&buf); err != nil {
			panic(err)
		}
		benchBlob = buf.Bytes()
	})
	engine, err := read.ReadSnapshot(bytes.NewReader(benchBlob))
	if err != nil {
		b.Fatal(err)
	}
	return engine
}

func heapInUse() uint64 {
	var m runtime.MemStats
	for range 3 {
		runtime.GC()
	}
	runtime.ReadMemStats(&m)
	return m.HeapAlloc
}

func BenchmarkUniqueKeyBuild(b *testing.B) {
	engine := benchSnapshot(b)
	b.ReportAllocs()
	b.ResetTimer()
	for range b.N {
		if _, err := NewUniqueKey(engine, "Title", "id"); err != nil {
			b.Fatal(err)
		}
	}
	base := heapInUse()
	idx, _ := NewUniqueKey(engine, "Title", "id")
	b.ReportMetric(float64(heapInUse()-base), "index-B")
	runtime.KeepAlive(idx)
}

func BenchmarkUniqueKeyFind(b *testing.B) {
	engine := benchSnapshot(b)
	idx, _ := NewUniqueKey(engine, "Title", "id")
	b.ReportAllocs()
	n := 0
	b.ResetTimer()
	for range b.N {
		o, _ := idx.Find(benchIDs[n])
		sinkOrdinal += o
		if n++; n == len(benchIDs) {
			n = 0
		}
	}
}

func BenchmarkUniqueKeyFindInt64(b *testing.B) {
	engine := benchSnapshot(b)
	idx, _ := NewUniqueKey(engine, "Title", "id")
	b.ReportAllocs()
	n := 0
	b.ResetTimer()
	for range b.N {
		o, _ := idx.FindInt64(benchIDs[n])
		sinkOrdinal += o
		if n++; n == len(benchIDs) {
			n = 0
		}
	}
}

func BenchmarkHashIndexBuild(b *testing.B) {
	engine := benchSnapshot(b)
	b.ReportAllocs()
	b.ResetTimer()
	for range b.N {
		if _, err := NewHashIndex(engine, "Title", "", "year"); err != nil {
			b.Fatal(err)
		}
	}
	base := heapInUse()
	idx, _ := NewHashIndex(engine, "Title", "", "year")
	b.ReportMetric(float64(heapInUse()-base), "index-B")
	runtime.KeepAlive(idx)
}

func BenchmarkHashIndexFindMatches(b *testing.B) {
	engine := benchSnapshot(b)
	idx, _ := NewHashIndex(engine, "Title", "", "year")
	b.ReportAllocs()
	n := 0
	b.ResetTimer()
	for range b.N {
		var sum uint64
		for o := range idx.FindMatches(benchYears[n]).All() {
			sum += uint64(o)
		}
		sinkSum += sum
		if n++; n == len(benchYears) {
			n = 0
		}
	}
}

func BenchmarkHashIndexFindMatchesInt64(b *testing.B) {
	engine := benchSnapshot(b)
	idx, _ := NewHashIndex(engine, "Title", "", "year")
	b.ReportAllocs()
	n := 0
	b.ResetTimer()
	for range b.N {
		m := idx.FindMatchesInt64(int64(benchYears[n]))
		var sum uint64
		for i := range m.Len() {
			sum += uint64(m.At(i))
		}
		sinkSum += sum
		if n++; n == len(benchYears) {
			n = 0
		}
	}
}
