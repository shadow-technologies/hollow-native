package producer

import (
	"bytes"
	"context"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func TestIncrementalProducerAddModifyDelete(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "rating", Type: schema.Int},
	}, "id"))
	incremental, err := NewIncremental(producer, movieSchema, "id")
	if err != nil {
		t.Fatalf("NewIncremental() error = %v", err)
	}
	if err := incremental.AddOrModify(write.Record{"id": int64(1), "rating": int32(10)}); err != nil {
		t.Fatalf("AddOrModify() error = %v", err)
	}
	if err := incremental.AddOrModify(write.Record{"id": int64(2), "rating": int32(20)}); err != nil {
		t.Fatalf("AddOrModify() error = %v", err)
	}
	if err := incremental.RunCycle(context.Background(), 1); err != nil {
		t.Fatalf("RunCycle(1) error = %v", err)
	}
	if err := incremental.AddOrModify(write.Record{"id": int64(1), "rating": int32(11)}); err != nil {
		t.Fatalf("modify error = %v", err)
	}
	incremental.Delete(int64(2))
	if err := incremental.RunCycle(context.Background(), 2); err != nil {
		t.Fatalf("RunCycle(2) error = %v", err)
	}
	data, ok := publisher.Snapshot(2)
	if !ok {
		t.Fatalf("snapshot version 2 missing")
	}
	engine, err := read.ReadSnapshot(bytesReader(data))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	movieType, _ := engine.Type("Movie")
	id, _ := movieType.Object.ReadLong(0, "id")
	rating, _ := movieType.Object.ReadInt(0, "rating")
	if id != 1 || rating != 11 {
		t.Fatalf("record = id %d rating %d, want id 1 rating 11", id, rating)
	}
}

func TestIncrementalProducerWithCompositePrimaryKey(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "region", Type: schema.String},
		{Name: "rating", Type: schema.Int},
	}, "id", "region"))
	incremental, err := NewIncrementalWithPrimaryKey(producer, movieSchema)
	if err != nil {
		t.Fatalf("NewIncrementalWithPrimaryKey() error = %v", err)
	}
	if err := incremental.AddOrModify(write.Record{"id": int64(1), "region": "us", "rating": int32(10)}); err != nil {
		t.Fatalf("AddOrModify(us) error = %v", err)
	}
	if err := incremental.AddOrModify(write.Record{"id": int64(1), "region": "eu", "rating": int32(20)}); err != nil {
		t.Fatalf("AddOrModify(eu) error = %v", err)
	}
	if err := incremental.RunCycle(context.Background(), 1); err != nil {
		t.Fatalf("RunCycle(1) error = %v", err)
	}
	if err := incremental.AddOrModify(write.Record{"id": int64(1), "region": "us", "rating": int32(11)}); err != nil {
		t.Fatalf("AddOrModify(us update) error = %v", err)
	}
	if err := incremental.DeleteByKey(int64(1), "eu"); err != nil {
		t.Fatalf("DeleteByKey(eu) error = %v", err)
	}
	if err := incremental.RunCycle(context.Background(), 2); err != nil {
		t.Fatalf("RunCycle(2) error = %v", err)
	}
	data, ok := publisher.Snapshot(2)
	if !ok {
		t.Fatalf("snapshot version 2 missing")
	}
	engine, err := read.ReadSnapshot(bytesReader(data))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	idx, err := index.NewUniqueKey(engine, "Movie", "id", "region")
	if err != nil {
		t.Fatalf("NewUniqueKey() error = %v", err)
	}
	ordinal, ok := idx.Find(int64(1), "us")
	if !ok {
		t.Fatalf("id=1,region=us missing")
	}
	movieType, _ := engine.Type("Movie")
	rating, ok := movieType.Object.ReadInt(ordinal, "rating")
	if !ok || rating != 11 {
		t.Fatalf("Movie[id=1,region=us].rating = %d/%v, want 11/true", rating, ok)
	}
	if _, ok := idx.Find(int64(1), "eu"); ok {
		t.Fatalf("id=1,region=eu should be deleted")
	}
}

func TestIncrementalProducerDeleteByKeyValidatesArity(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "region", Type: schema.String},
	}, "id", "region"))
	incremental, err := NewIncrementalWithPrimaryKey(producer, movieSchema)
	if err != nil {
		t.Fatalf("NewIncrementalWithPrimaryKey() error = %v", err)
	}
	if err := incremental.DeleteByKey(int64(1)); err == nil {
		t.Fatalf("DeleteByKey() error = nil, want arity error")
	}
}

func TestIncrementalProducerDeleteRecordUsesPrimaryKeyFields(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "region", Type: schema.String},
		{Name: "rating", Type: schema.Int},
	}, "id", "region"))
	incremental, err := NewIncrementalWithPrimaryKey(producer, movieSchema)
	if err != nil {
		t.Fatalf("NewIncrementalWithPrimaryKey() error = %v", err)
	}
	if err := incremental.AddOrModify(write.Record{"id": int64(1), "region": "us", "rating": int32(10)}); err != nil {
		t.Fatalf("AddOrModify(us) error = %v", err)
	}
	if err := incremental.AddOrModify(write.Record{"id": int64(2), "region": "eu", "rating": int32(20)}); err != nil {
		t.Fatalf("AddOrModify(eu) error = %v", err)
	}
	if err := incremental.DeleteRecord(write.Record{"id": int64(2), "region": "eu"}); err != nil {
		t.Fatalf("DeleteRecord() error = %v", err)
	}
	if err := incremental.RunCycle(context.Background(), 1); err != nil {
		t.Fatalf("RunCycle(1) error = %v", err)
	}
	data, ok := publisher.Snapshot(1)
	if !ok {
		t.Fatalf("snapshot version 1 missing")
	}
	engine, err := read.ReadSnapshot(bytesReader(data))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	idx, err := index.NewUniqueKey(engine, "Movie", "id", "region")
	if err != nil {
		t.Fatalf("NewUniqueKey() error = %v", err)
	}
	if _, ok := idx.Find(int64(2), "eu"); ok {
		t.Fatalf("id=2,region=eu should be deleted by DeleteRecord")
	}
	if _, ok := idx.Find(int64(1), "us"); !ok {
		t.Fatalf("id=1,region=us should remain")
	}
}

func TestIncrementalProducerDeleteRecordValidatesKeyFields(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "region", Type: schema.String},
	}, "id", "region"))
	incremental, err := NewIncrementalWithPrimaryKey(producer, movieSchema)
	if err != nil {
		t.Fatalf("NewIncrementalWithPrimaryKey() error = %v", err)
	}
	if err := incremental.DeleteRecord(write.Record{"id": int64(1)}); err == nil {
		t.Fatalf("DeleteRecord() error = nil, want missing key field error")
	}
}

func TestIncrementalProducerAddIfAbsentAndModify(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "rating", Type: schema.Int},
	}, "id"))
	incremental, err := NewIncrementalWithPrimaryKey(producer, movieSchema)
	if err != nil {
		t.Fatalf("NewIncrementalWithPrimaryKey() error = %v", err)
	}
	added, err := incremental.AddIfAbsent(write.Record{"id": int64(1), "rating": int32(10)})
	if err != nil {
		t.Fatalf("AddIfAbsent(first) error = %v", err)
	}
	if !added {
		t.Fatalf("AddIfAbsent(first) = false, want true")
	}
	added, err = incremental.AddIfAbsent(write.Record{"id": int64(1), "rating": int32(11)})
	if err != nil {
		t.Fatalf("AddIfAbsent(second) error = %v", err)
	}
	if added {
		t.Fatalf("AddIfAbsent(second) = true, want false")
	}
	if err := incremental.Modify(write.Record{"id": int64(1), "rating": int32(12)}); err != nil {
		t.Fatalf("Modify(existing) error = %v", err)
	}
	if err := incremental.RunCycle(context.Background(), 1); err != nil {
		t.Fatalf("RunCycle(1) error = %v", err)
	}
	data, ok := publisher.Snapshot(1)
	if !ok {
		t.Fatalf("snapshot version 1 missing")
	}
	engine, err := read.ReadSnapshot(bytesReader(data))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	idx, err := index.NewUniqueKey(engine, "Movie", "id")
	if err != nil {
		t.Fatalf("NewUniqueKey() error = %v", err)
	}
	ordinal, ok := idx.Find(int64(1))
	if !ok {
		t.Fatalf("id=1 missing")
	}
	movieType, _ := engine.Type("Movie")
	rating, ok := movieType.Object.ReadInt(ordinal, "rating")
	if !ok || rating != 12 {
		t.Fatalf("Movie[id=1].rating = %d/%v, want 12/true", rating, ok)
	}
}

func TestIncrementalProducerModifyRequiresExistingRecord(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "rating", Type: schema.Int},
	}, "id"))
	incremental, err := NewIncrementalWithPrimaryKey(producer, movieSchema)
	if err != nil {
		t.Fatalf("NewIncrementalWithPrimaryKey() error = %v", err)
	}
	if err := incremental.Modify(write.Record{"id": int64(1), "rating": int32(99)}); err == nil {
		t.Fatalf("Modify() error = nil, want missing record error")
	}
}

func TestIncrementalProducerRunCycleSkipsPublishWhenNoChanges(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "rating", Type: schema.Int},
	}, "id"))
	incremental, err := NewIncrementalWithPrimaryKey(producer, movieSchema)
	if err != nil {
		t.Fatalf("NewIncrementalWithPrimaryKey() error = %v", err)
	}
	if err := incremental.AddOrModify(write.Record{"id": int64(1), "rating": int32(10)}); err != nil {
		t.Fatalf("AddOrModify() error = %v", err)
	}
	if err := incremental.RunCycle(context.Background(), 1); err != nil {
		t.Fatalf("RunCycle(1) error = %v", err)
	}
	if err := incremental.RunCycle(context.Background(), 2); err != nil {
		t.Fatalf("RunCycle(2) error = %v", err)
	}
	if _, ok := publisher.Snapshot(2); ok {
		t.Fatalf("snapshot version 2 should not publish without changes")
	}
	if _, ok := publisher.Delta(1, 2); ok {
		t.Fatalf("delta 1->2 should not publish without changes")
	}
	if producer.LastVersion() != 1 {
		t.Fatalf("LastVersion() = %d, want 1", producer.LastVersion())
	}
}

func TestIncrementalProducerSameRecordDoesNotDirtyCycle(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "rating", Type: schema.Int},
	}, "id"))
	incremental, err := NewIncrementalWithPrimaryKey(producer, movieSchema)
	if err != nil {
		t.Fatalf("NewIncrementalWithPrimaryKey() error = %v", err)
	}
	record := write.Record{"id": int64(1), "rating": int32(10)}
	if err := incremental.AddOrModify(record); err != nil {
		t.Fatalf("AddOrModify(initial) error = %v", err)
	}
	if err := incremental.RunCycle(context.Background(), 1); err != nil {
		t.Fatalf("RunCycle(1) error = %v", err)
	}
	if err := incremental.AddOrModify(record); err != nil {
		t.Fatalf("AddOrModify(same) error = %v", err)
	}
	if err := incremental.RunCycle(context.Background(), 2); err != nil {
		t.Fatalf("RunCycle(2) error = %v", err)
	}
	if _, ok := publisher.Snapshot(2); ok {
		t.Fatalf("snapshot version 2 should not publish for unchanged record")
	}
}

func TestNewIncrementalWithPrimaryKeyRequiresPrimaryKey(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	noPrimarySchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
	}))
	if _, err := NewIncrementalWithPrimaryKey(producer, noPrimarySchema); err == nil {
		t.Fatalf("NewIncrementalWithPrimaryKey() error = nil, want missing primary key error")
	}
}

func TestNewIncrementalRejectsUnknownKeyField(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
	}))
	if _, err := NewIncremental(producer, movieSchema, "missing"); err == nil {
		t.Fatalf("NewIncremental() error = nil, want unknown key field error")
	}
}

func TestNewIncrementalWithPrimaryKeyRejectsUnknownKeyField(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	invalidPrimarySchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
	}, "missing"))
	if _, err := NewIncrementalWithPrimaryKey(producer, invalidPrimarySchema); err == nil {
		t.Fatalf("NewIncrementalWithPrimaryKey() error = nil, want unknown key field error")
	}
}

func TestIncrementalProducerPublishesForwardAndReverseDeltas(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "rating", Type: schema.Int},
	}, "id"))
	incremental, err := NewIncremental(producer, movieSchema, "id")
	if err != nil {
		t.Fatalf("NewIncremental() error = %v", err)
	}
	if err := incremental.AddOrModify(write.Record{"id": int64(1), "rating": int32(10)}); err != nil {
		t.Fatalf("AddOrModify(initial) error = %v", err)
	}
	if err := incremental.RunCycle(context.Background(), 1); err != nil {
		t.Fatalf("RunCycle(1) error = %v", err)
	}
	if err := incremental.AddOrModify(write.Record{"id": int64(1), "rating": int32(11)}); err != nil {
		t.Fatalf("AddOrModify(update) error = %v", err)
	}
	if err := incremental.RunCycle(context.Background(), 2); err != nil {
		t.Fatalf("RunCycle(2) error = %v", err)
	}
	snapshot1, ok := publisher.Snapshot(1)
	if !ok {
		t.Fatalf("snapshot 1 missing")
	}
	snapshot2, ok := publisher.Snapshot(2)
	if !ok {
		t.Fatalf("snapshot 2 missing")
	}
	delta, ok := publisher.Delta(1, 2)
	if !ok {
		t.Fatalf("delta 1->2 missing")
	}
	reverseDelta, ok := publisher.ReverseDelta(2, 1)
	if !ok {
		t.Fatalf("reverse delta 2->1 missing")
	}
	engineV1, err := read.ReadSnapshot(bytes.NewReader(snapshot1))
	if err != nil {
		t.Fatalf("ReadSnapshot(1) error = %v", err)
	}
	if err := engineV1.ApplyDelta(bytes.NewReader(delta)); err != nil {
		t.Fatalf("ApplyDelta(1->2) error = %v", err)
	}
	idx, err := index.NewUniqueKey(engineV1, "Movie", "id")
	if err != nil {
		t.Fatalf("NewUniqueKey(v1->2) error = %v", err)
	}
	ordinal, ok := idx.Find(int64(1))
	if !ok {
		t.Fatalf("id=1 missing after forward delta")
	}
	movieType, _ := engineV1.Type("Movie")
	rating, ok := movieType.Object.ReadInt(ordinal, "rating")
	if !ok || rating != 11 {
		t.Fatalf("rating after forward delta = %d/%v, want 11/true", rating, ok)
	}
	engineV2, err := read.ReadSnapshot(bytes.NewReader(snapshot2))
	if err != nil {
		t.Fatalf("ReadSnapshot(2) error = %v", err)
	}
	if err := engineV2.ApplyDelta(bytes.NewReader(reverseDelta)); err != nil {
		t.Fatalf("ApplyDelta(2->1 reverse) error = %v", err)
	}
	idx, err = index.NewUniqueKey(engineV2, "Movie", "id")
	if err != nil {
		t.Fatalf("NewUniqueKey(v2->1) error = %v", err)
	}
	ordinal, ok = idx.Find(int64(1))
	if !ok {
		t.Fatalf("id=1 missing after reverse delta")
	}
	movieType, _ = engineV2.Type("Movie")
	rating, ok = movieType.Object.ReadInt(ordinal, "rating")
	if !ok || rating != 10 {
		t.Fatalf("rating after reverse delta = %d/%v, want 10/true", rating, ok)
	}
}

func bytesReader(data []byte) *bytes.Reader {
	return bytes.NewReader(data)
}
