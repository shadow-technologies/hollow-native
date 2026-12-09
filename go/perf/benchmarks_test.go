package perf

import (
	"bytes"
	"fmt"
	"math/rand"
	"strconv"
	"sync"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

const (
	javaIndexRecordCount     = 1000
	javaRoundTripRecordCount = 1000000
	javaHashCardinality      = 1000
	lookupSampleCount        = 256
)

var (
	benchmarkDatasets sync.Map
	roundTripDatasets sync.Map

	sinkOrdinal      int32
	sinkOrdinals     []int32
	sinkReadEngine   read.Engine
	sinkPrimaryIndex *index.PrimaryKey
	sinkHashIndex    *index.HashIndex
)

type lookupMode string

const (
	lookupModeHits lookupMode = "hits"
	lookupModeJMH  lookupMode = "jmh"
)

type datasetKey struct {
	records        int
	keyCardinality int
	lookupMode     lookupMode
}

type dataset struct {
	writeV1        *write.Engine
	snapshotV1     []byte
	deltaV1ToV2    []byte
	readV1         read.Engine
	primaryLookups []int32
	hashLookups    []int32
}

type roundTripDataset struct {
	writeV1 *write.Engine
}

func BenchmarkBuildPrimaryKeyIndex(b *testing.B) {
	ds := loadDataset(b, javaIndexRecordCount)
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		idx, err := index.NewPrimaryKey(ds.readV1, "IntType")
		if err != nil {
			b.Fatal(err)
		}
		sinkPrimaryIndex = idx
	}
}

func BenchmarkLookupPrimaryKeyIndex(b *testing.B) {
	ds := loadDataset(b, javaIndexRecordCount)
	idx, err := index.NewPrimaryKey(ds.readV1, "IntType")
	if err != nil {
		b.Fatal(err)
	}
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		key := ds.primaryLookups[i%len(ds.primaryLookups)]
		ordinal, ok := idx.Find(key)
		if !ok {
			b.Fatalf("missing primary key %d", key)
		}
		sinkOrdinal = ordinal
	}
}

func BenchmarkBuildHashIndex(b *testing.B) {
	ds := loadDataset(b, javaIndexRecordCount)
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		idx, err := index.NewHashIndex(ds.readV1, "IntType", "", "field1")
		if err != nil {
			b.Fatal(err)
		}
		sinkHashIndex = idx
	}
}

func BenchmarkLookupHashIndex(b *testing.B) {
	ds := loadDataset(b, javaIndexRecordCount)
	idx, err := index.NewHashIndex(ds.readV1, "IntType", "", "field1")
	if err != nil {
		b.Fatal(err)
	}
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		key := ds.hashLookups[i%len(ds.hashLookups)]
		matches := idx.FindOrdinals(key)
		if len(matches) == 0 {
			b.Fatalf("missing hash match for %d", key)
		}
		sinkOrdinals = matches
	}
}

func BenchmarkBuildPrimaryKeyIndexJMHAligned(b *testing.B) {
	ds := loadJMHDataset(b, javaIndexRecordCount, 1)
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		idx, err := index.NewPrimaryKey(ds.readV1, "IntType")
		if err != nil {
			b.Fatal(err)
		}
		sinkPrimaryIndex = idx
	}
}

func BenchmarkLookupPrimaryKeyIndexJMHAligned(b *testing.B) {
	ds := loadJMHDataset(b, javaIndexRecordCount, 1)
	idx, err := index.NewPrimaryKey(ds.readV1, "IntType")
	if err != nil {
		b.Fatal(err)
	}
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		key := ds.primaryLookups[i%len(ds.primaryLookups)]
		ordinal, _ := idx.Find(key)
		sinkOrdinal = ordinal
	}
}

func BenchmarkBuildHashIndexJMHAligned(b *testing.B) {
	ds := loadJMHDataset(b, javaIndexRecordCount, javaHashCardinality)
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		idx, err := index.NewHashIndex(ds.readV1, "IntType", "", "field1")
		if err != nil {
			b.Fatal(err)
		}
		sinkHashIndex = idx
	}
}

func BenchmarkLookupHashIndexJMHAligned(b *testing.B) {
	ds := loadJMHDataset(b, javaIndexRecordCount, javaHashCardinality)
	idx, err := index.NewHashIndex(ds.readV1, "IntType", "", "field1")
	if err != nil {
		b.Fatal(err)
	}
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		key := ds.hashLookups[i%len(ds.hashLookups)]
		sinkOrdinals = idx.FindOrdinalsView(key)
	}
}

func BenchmarkRoundTripSnapshotMemory(b *testing.B) {
	ds := loadDataset(b, javaRoundTripRecordCount)
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		var snapshot bytes.Buffer
		if err := ds.writeV1.WriteSnapshot(&snapshot); err != nil {
			b.Fatal(err)
		}
		engine, err := read.ReadSnapshot(bytes.NewReader(snapshot.Bytes()))
		if err != nil {
			b.Fatal(err)
		}
		sinkReadEngine = engine
	}
}

func BenchmarkRoundTripSnapshotMemoryJMHAligned(b *testing.B) {
	ds := loadRoundTripDatasetJMHAligned(b, javaRoundTripRecordCount)
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		var snapshot bytes.Buffer
		if err := ds.writeV1.WriteSnapshot(&snapshot); err != nil {
			b.Fatal(err)
		}
		engine, err := read.ReadSnapshotWithoutRecords(bytes.NewReader(snapshot.Bytes()))
		if err != nil {
			b.Fatal(err)
		}
		sinkReadEngine = engine
	}
}

func BenchmarkApplyDeltaTransition(b *testing.B) {
	ds := loadDataset(b, javaIndexRecordCount)
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		engine, err := read.ReadSnapshot(bytes.NewReader(ds.snapshotV1))
		if err != nil {
			b.Fatal(err)
		}
		if err := engine.ApplyDelta(bytes.NewReader(ds.deltaV1ToV2)); err != nil {
			b.Fatal(err)
		}
		sinkReadEngine = engine
	}
}

func loadDataset(tb testing.TB, records int) *dataset {
	return loadDatasetWithKey(tb, datasetKey{
		records:        records,
		keyCardinality: 1,
		lookupMode:     lookupModeHits,
	})
}

func loadJMHDataset(tb testing.TB, records, keyCardinality int) *dataset {
	return loadDatasetWithKey(tb, datasetKey{
		records:        records,
		keyCardinality: keyCardinality,
		lookupMode:     lookupModeJMH,
	})
}

func loadDatasetWithKey(tb testing.TB, key datasetKey) *dataset {
	tb.Helper()
	if value, ok := benchmarkDatasets.Load(key); ok {
		return value.(*dataset)
	}
	ds := buildDataset(tb, key)
	actual, _ := benchmarkDatasets.LoadOrStore(key, ds)
	return actual.(*dataset)
}

func buildDataset(tb testing.TB, key datasetKey) *dataset {
	tb.Helper()
	writeV1 := buildState(tb, key.records, false, key.keyCardinality)
	writeV2 := buildState(tb, key.records, true, key.keyCardinality)
	snapshotV1 := mustWriteSnapshot(tb, writeV1)
	deltaV1ToV2 := mustWriteDelta(tb, writeV2, writeV1)
	readV1, err := read.ReadSnapshot(bytes.NewReader(snapshotV1))
	if err != nil {
		tb.Fatalf("ReadSnapshot(v1) error: %v", err)
	}
	rnd := rand.New(rand.NewSource(42))
	primaryLookups := make([]int32, lookupSampleCount)
	hashLookups := make([]int32, lookupSampleCount)
	for idx := range primaryLookups {
		switch key.lookupMode {
		case lookupModeJMH:
			lookup := normalizeKey(int32(rnd.Intn(key.records)), key.keyCardinality)
			primaryLookups[idx] = lookup
			hashLookups[idx] = lookup
		default:
			lookup := int32(rnd.Intn(key.records) * 8)
			primaryLookups[idx] = lookup
			hashLookups[idx] = lookup
		}
	}
	return &dataset{
		writeV1:        writeV1,
		snapshotV1:     snapshotV1,
		deltaV1ToV2:    deltaV1ToV2,
		readV1:         readV1,
		primaryLookups: primaryLookups,
		hashLookups:    hashLookups,
	}
}

func buildState(tb testing.TB, records int, mutated bool, keyCardinality int) *write.Engine {
	tb.Helper()
	engine := write.New()
	nestedSchema := mustSchema(schema.Object("NestedIntType", intFields()))
	intTypeFields := append(intFields(), schema.Field{
		Name:           "nested",
		Type:           schema.Reference,
		ReferencedType: "NestedIntType",
	})
	intTypeSchema := mustSchema(schema.Object("IntType", intTypeFields, "field1"))
	if err := engine.AddType(nestedSchema); err != nil {
		tb.Fatalf("AddType(NestedIntType) error: %v", err)
	}
	if err := engine.AddType(intTypeSchema); err != nil {
		tb.Fatalf("AddType(IntType) error: %v", err)
	}
	for idx := 0; idx < records; idx++ {
		base := normalizeKey(int32(idx*8), keyCardinality)
		nestedOrdinal, err := engine.Add("NestedIntType", intRecord(base, mutated && idx%10 == 0))
		if err != nil {
			tb.Fatalf("Add(NestedIntType) error: %v", err)
		}
		record := intRecord(base, mutated && idx%7 == 0)
		record["nested"] = write.Ref(nestedOrdinal)
		if _, err := engine.Add("IntType", record); err != nil {
			tb.Fatalf("Add(IntType) error: %v", err)
		}
	}
	return engine
}

func normalizeKey(value int32, cardinality int) int32 {
	if cardinality <= 1 {
		return value
	}
	mod := int32(cardinality)
	return value - value%mod
}

func intFields() []schema.Field {
	fields := make([]schema.Field, 8)
	for idx := 0; idx < len(fields); idx++ {
		fields[idx] = schema.Field{Name: fmt.Sprintf("field%d", idx+1), Type: schema.Int}
	}
	return fields
}

func intRecord(base int32, mutate bool) write.Record {
	record := write.Record{}
	for idx := 0; idx < 8; idx++ {
		value := base + int32(idx)
		if mutate && idx == 7 {
			value++
		}
		record[fmt.Sprintf("field%d", idx+1)] = value
	}
	return record
}

func loadRoundTripDatasetJMHAligned(tb testing.TB, records int) *roundTripDataset {
	tb.Helper()
	if value, ok := roundTripDatasets.Load(records); ok {
		return value.(*roundTripDataset)
	}
	ds := &roundTripDataset{writeV1: buildRoundTripStateJMHAligned(tb, records)}
	actual, _ := roundTripDatasets.LoadOrStore(records, ds)
	return actual.(*roundTripDataset)
}

func buildRoundTripStateJMHAligned(tb testing.TB, records int) *write.Engine {
	tb.Helper()
	engine := write.New()
	objectSchema := mustSchema(schema.Object("TestObject", []schema.Field{
		{Name: "f1", Type: schema.Int},
		{Name: "f2", Type: schema.String},
	}))
	if err := engine.AddType(objectSchema); err != nil {
		tb.Fatalf("AddType(TestObject) error: %v", err)
	}
	for idx := 0; idx < records; idx++ {
		if _, err := engine.Add("TestObject", write.Record{
			"f1": int32(1),
			"f2": strconv.Itoa(idx),
		}); err != nil {
			tb.Fatalf("Add(TestObject) error: %v", err)
		}
	}
	return engine
}

func mustWriteSnapshot(tb testing.TB, engine *write.Engine) []byte {
	tb.Helper()
	var snapshot bytes.Buffer
	if err := engine.WriteSnapshot(&snapshot); err != nil {
		tb.Fatalf("WriteSnapshot() error: %v", err)
	}
	return snapshot.Bytes()
}

func mustWriteDelta(tb testing.TB, current, previous *write.Engine) []byte {
	tb.Helper()
	var delta bytes.Buffer
	if err := current.WriteDeltaFrom(previous, &delta); err != nil {
		tb.Fatalf("WriteDeltaFrom() error: %v", err)
	}
	return delta.Bytes()
}

func mustSchema(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}
