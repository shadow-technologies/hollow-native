// SPDX-License-Identifier: Apache-2.0

package perf

import (
	"bytes"
	"fmt"
	"strconv"
	"sync"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

const javaRoundTripRecordCount = 1000000

var (
	roundTripDatasets           sync.Map
	roundTripDatasetsJMHAligned sync.Map

	sinkReadEngine read.Engine
)

type roundTripDataset struct {
	writeV1 *write.Engine
}

func BenchmarkRoundTripSnapshotMemory(b *testing.B) {
	ds := loadRoundTripDataset(b, javaRoundTripRecordCount)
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
		engine, err := read.ReadSnapshot(bytes.NewReader(snapshot.Bytes()))
		if err != nil {
			b.Fatal(err)
		}
		sinkReadEngine = engine
	}
}

func loadRoundTripDataset(tb testing.TB, records int) *roundTripDataset {
	tb.Helper()
	if value, ok := roundTripDatasets.Load(records); ok {
		return value.(*roundTripDataset)
	}
	ds := &roundTripDataset{writeV1: buildState(tb, records)}
	actual, _ := roundTripDatasets.LoadOrStore(records, ds)
	return actual.(*roundTripDataset)
}

func buildState(tb testing.TB, records int) *write.Engine {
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
		base := int32(idx * 8)
		nestedOrdinal, err := engine.Add("NestedIntType", intRecord(base))
		if err != nil {
			tb.Fatalf("Add(NestedIntType) error: %v", err)
		}
		record := intRecord(base)
		record["nested"] = write.Ref(nestedOrdinal)
		if _, err := engine.Add("IntType", record); err != nil {
			tb.Fatalf("Add(IntType) error: %v", err)
		}
	}
	return engine
}

func intFields() []schema.Field {
	fields := make([]schema.Field, 8)
	for idx := 0; idx < len(fields); idx++ {
		fields[idx] = schema.Field{Name: fmt.Sprintf("field%d", idx+1), Type: schema.Int}
	}
	return fields
}

func intRecord(base int32) write.Record {
	record := write.Record{}
	for idx := 0; idx < 8; idx++ {
		record[fmt.Sprintf("field%d", idx+1)] = base + int32(idx)
	}
	return record
}

func loadRoundTripDatasetJMHAligned(tb testing.TB, records int) *roundTripDataset {
	tb.Helper()
	if value, ok := roundTripDatasetsJMHAligned.Load(records); ok {
		return value.(*roundTripDataset)
	}
	ds := &roundTripDataset{writeV1: buildRoundTripStateJMHAligned(tb, records)}
	actual, _ := roundTripDatasetsJMHAligned.LoadOrStore(records, ds)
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

func mustSchema(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}
