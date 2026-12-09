package producer

import (
	"bytes"
	"context"
	"errors"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

type cycleMovie struct {
	ID    int64  `hollow:"id,key"`
	Title string `hollow:"title"`
}

func TestRunCycleAutoVersionAndAddStruct(t *testing.T) {
	publisher := NewInMemoryPublisher()
	announcer := &InMemoryAnnouncer{}
	producer, err := New(publisher, WithAnnouncer(announcer))
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}

	version, err := producer.RunCycle(context.Background(), func(state *CycleState) error {
		_, err := state.AddStruct(cycleMovie{ID: 1, Title: "The Matrix"})
		return err
	})
	if err != nil {
		t.Fatalf("RunCycle() error = %v", err)
	}
	if version <= 0 {
		t.Fatalf("RunCycle() version = %d, want > 0", version)
	}
	if latest, err := announcer.Latest(context.Background()); err != nil || latest != version {
		t.Fatalf("Latest() = %d/%v, want %d/nil", latest, err, version)
	}
	snapshot, ok := publisher.Snapshot(version)
	if !ok {
		t.Fatalf("snapshot version %d missing", version)
	}
	engine, err := read.ReadSnapshot(bytes.NewReader(snapshot))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	typ, ok := engine.Type("cycleMovie")
	if !ok {
		t.Fatalf("cycleMovie type missing")
	}
	title, ok := typ.Object.ReadString(0, "title")
	if !ok || title != "The Matrix" {
		t.Fatalf("cycleMovie[0].title = %q/%v, want The Matrix/true", title, ok)
	}
}

func TestRunCycleVersionAcceptsStateCallback(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}

	if err := producer.RunCycleVersion(context.Background(), 77, func(state *CycleState) error {
		_, err := state.AddStruct(cycleMovie{ID: 7, Title: "Seven"})
		return err
	}); err != nil {
		t.Fatalf("RunCycleVersion() error = %v", err)
	}
	if _, ok := publisher.Snapshot(77); !ok {
		t.Fatalf("snapshot 77 missing")
	}
}

func TestRunCycleVersionRequiresPopulate(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := producer.RunCycleVersion(context.Background(), 10, nil); err == nil {
		t.Fatalf("RunCycleVersion() error = nil, want populate callback error")
	}
}

func TestRunCycleAutoVersionMonotonic(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}

	version1, err := producer.RunCycle(context.Background(), func(state *CycleState) error {
		_, err := state.AddStruct(cycleMovie{ID: 1, Title: "One"})
		return err
	})
	if err != nil {
		t.Fatalf("RunCycle(1) error = %v", err)
	}
	version2, err := producer.RunCycle(context.Background(), func(state *CycleState) error {
		_, err := state.AddStruct(cycleMovie{ID: 2, Title: "Two"})
		return err
	})
	if err != nil {
		t.Fatalf("RunCycle(2) error = %v", err)
	}
	if version2 <= version1 {
		t.Fatalf("versions = %d then %d, want strictly increasing", version1, version2)
	}
	if _, ok := publisher.Snapshot(version1); !ok {
		t.Fatalf("snapshot %d missing", version1)
	}
	if _, ok := publisher.Snapshot(version2); !ok {
		t.Fatalf("snapshot %d missing", version2)
	}
}

func TestRunSnapshotCyclePublishesAndAnnounces(t *testing.T) {
	publisher := NewInMemoryPublisher()
	announcer := &InMemoryAnnouncer{}
	producer, err := New(
		publisher,
		WithAnnouncer(announcer),
		WithValidator(ValidatorFunc(func(_ context.Context, version int64, engine read.Engine) error {
			if version != 42 {
				t.Fatalf("validator version = %d, want 42", version)
			}
			if _, ok := engine.Type("Movie"); !ok {
				t.Fatalf("validator did not see Movie type")
			}
			return nil
		})),
	)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}

	err = producer.RunSnapshotCycle(context.Background(), 42, func(engine *write.Engine) error {
		movieSchema := must(schema.Object("Movie", []schema.Field{
			{Name: "id", Type: schema.Long},
			{Name: "title", Type: schema.Reference, ReferencedType: "String"},
		}, "id"))
		if err := engine.AddType(movieSchema); err != nil {
			return err
		}
		title, err := engine.AddString("Produced")
		if err != nil {
			return err
		}
		_, err = engine.Add("Movie", write.Record{"id": int64(1), "title": write.Ref(title)})
		return err
	})
	if err != nil {
		t.Fatalf("RunSnapshotCycle() error = %v", err)
	}
	if latest, err := announcer.Latest(context.Background()); err != nil || latest != 42 {
		t.Fatalf("Latest() = %d/%v, want 42/nil", latest, err)
	}
	data, ok := publisher.Snapshot(42)
	if !ok {
		t.Fatalf("published snapshot missing")
	}
	if _, err := read.ReadSnapshot(bytes.NewReader(data)); err != nil {
		t.Fatalf("published snapshot is not readable: %v", err)
	}
}

func TestRunSnapshotCycleValidationFailureRollsBack(t *testing.T) {
	publisher := NewInMemoryPublisher()
	announcer := &InMemoryAnnouncer{}
	producer, err := New(
		publisher,
		WithAnnouncer(announcer),
		WithValidator(ValidatorFunc(func(context.Context, int64, read.Engine) error {
			return errors.New("validation failed")
		})),
	)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	err = producer.RunSnapshotCycle(context.Background(), 43, func(engine *write.Engine) error {
		movieSchema := must(schema.Object("Movie", []schema.Field{{Name: "id", Type: schema.Long}}, "id"))
		if err := engine.AddType(movieSchema); err != nil {
			return err
		}
		_, err := engine.Add("Movie", write.Record{"id": int64(1)})
		return err
	})
	if err == nil {
		t.Fatalf("RunSnapshotCycle() error = nil, want validation error")
	}
	if _, ok := publisher.Snapshot(43); ok {
		t.Fatalf("failed cycle published a snapshot")
	}
	if latest, err := announcer.Latest(context.Background()); err != nil || latest != 0 {
		t.Fatalf("Latest() = %d/%v, want 0/nil", latest, err)
	}
}

func TestRunSnapshotCycleNotifiesListener(t *testing.T) {
	publisher := NewInMemoryPublisher()
	listener := &recordingCycleListener{}
	producer, err := New(
		publisher,
		WithCycleListener(listener),
	)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := producer.RunSnapshotCycle(context.Background(), 42, func(engine *write.Engine) error {
		movieSchema := must(schema.Object("Movie", []schema.Field{{Name: "id", Type: schema.Long}}, "id"))
		if err := engine.AddType(movieSchema); err != nil {
			return err
		}
		_, err := engine.Add("Movie", write.Record{"id": int64(1)})
		return err
	}); err != nil {
		t.Fatalf("RunSnapshotCycle() error = %v", err)
	}
	if listener.begin != 42 {
		t.Fatalf("listener begin = %d, want 42", listener.begin)
	}
	if listener.success != 42 {
		t.Fatalf("listener success = %d, want 42", listener.success)
	}
	if listener.failed != nil {
		t.Fatalf("listener failed err = %v, want nil", listener.failed)
	}
}

func TestRunSnapshotCycleRecordsMetricsOnFailure(t *testing.T) {
	publisher := NewInMemoryPublisher()
	metrics := &recordingProducerMetrics{}
	producer, err := New(
		publisher,
		WithMetricsCollector(metrics),
		WithValidator(ValidatorFunc(func(context.Context, int64, read.Engine) error {
			return errors.New("validation failed")
		})),
	)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := producer.RunSnapshotCycle(context.Background(), 43, func(engine *write.Engine) error {
		movieSchema := must(schema.Object("Movie", []schema.Field{{Name: "id", Type: schema.Long}}, "id"))
		if err := engine.AddType(movieSchema); err != nil {
			return err
		}
		_, err := engine.Add("Movie", write.Record{"id": int64(1)})
		return err
	}); err == nil {
		t.Fatalf("RunSnapshotCycle() error = nil, want validation failure")
	}
	if metrics.started != 43 {
		t.Fatalf("metrics started = %d, want 43", metrics.started)
	}
	if metrics.succeeded != 0 {
		t.Fatalf("metrics succeeded = %d, want 0", metrics.succeeded)
	}
	if metrics.failed != 43 {
		t.Fatalf("metrics failed = %d, want 43", metrics.failed)
	}
}

func TestRunSnapshotCyclePublishesDeltaAndReverseDeltaWhenSupported(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	populate := func(records ...write.Record) func(*write.Engine) error {
		return func(engine *write.Engine) error {
			movieSchema := must(schema.Object("Movie", []schema.Field{
				{Name: "id", Type: schema.Long},
				{Name: "rating", Type: schema.Int},
			}, "id"))
			if err := engine.AddType(movieSchema); err != nil {
				return err
			}
			for _, record := range records {
				if _, err := engine.Add("Movie", record); err != nil {
					return err
				}
			}
			return nil
		}
	}
	if err := producer.RunSnapshotCycle(context.Background(), 1, populate(
		write.Record{"id": int64(1), "rating": int32(10)},
	)); err != nil {
		t.Fatalf("RunSnapshotCycle(1) error = %v", err)
	}
	if err := producer.RunSnapshotCycle(context.Background(), 2, populate(
		write.Record{"id": int64(1), "rating": int32(11)},
		write.Record{"id": int64(2), "rating": int32(20)},
	)); err != nil {
		t.Fatalf("RunSnapshotCycle(2) error = %v", err)
	}

	delta, ok := publisher.Delta(1, 2)
	if !ok {
		t.Fatalf("delta 1->2 missing")
	}
	reverseDelta, ok := publisher.ReverseDelta(2, 1)
	if !ok {
		t.Fatalf("reverse delta 2->1 missing")
	}
	snapshot1, ok := publisher.Snapshot(1)
	if !ok {
		t.Fatalf("snapshot 1 missing")
	}
	snapshot2, ok := publisher.Snapshot(2)
	if !ok {
		t.Fatalf("snapshot 2 missing")
	}

	engineFromV1, err := read.ReadSnapshot(bytes.NewReader(snapshot1))
	if err != nil {
		t.Fatalf("ReadSnapshot(version1) error = %v", err)
	}
	if err := engineFromV1.ApplyDelta(bytes.NewReader(delta)); err != nil {
		t.Fatalf("ApplyDelta(delta 1->2) error = %v", err)
	}
	idx, err := index.NewUniqueKey(engineFromV1, "Movie", "id")
	if err != nil {
		t.Fatalf("NewUniqueKey() error = %v", err)
	}
	ordinal, ok := idx.Find(int64(2))
	if !ok {
		t.Fatalf("id=2 missing after applying delta")
	}
	typ, _ := engineFromV1.Type("Movie")
	rating, ok := typ.Object.ReadInt(ordinal, "rating")
	if !ok || rating != 20 {
		t.Fatalf("Movie[id=2].rating = %d/%v, want 20/true", rating, ok)
	}

	engineFromV2, err := read.ReadSnapshot(bytes.NewReader(snapshot2))
	if err != nil {
		t.Fatalf("ReadSnapshot(version2) error = %v", err)
	}
	if err := engineFromV2.ApplyDelta(bytes.NewReader(reverseDelta)); err != nil {
		t.Fatalf("ApplyDelta(reverse 2->1) error = %v", err)
	}
	idx, err = index.NewUniqueKey(engineFromV2, "Movie", "id")
	if err != nil {
		t.Fatalf("NewUniqueKey() after reverse error = %v", err)
	}
	if _, ok := idx.Find(int64(2)); ok {
		t.Fatalf("id=2 should not exist after applying reverse delta")
	}
	ordinal, ok = idx.Find(int64(1))
	if !ok {
		t.Fatalf("id=1 missing after applying reverse delta")
	}
	typ, _ = engineFromV2.Type("Movie")
	rating, ok = typ.Object.ReadInt(ordinal, "rating")
	if !ok || rating != 10 {
		t.Fatalf("Movie[id=1].rating = %d/%v, want 10/true", rating, ok)
	}
}

func TestRunSnapshotCycleSupportsSnapshotOnlyPublishers(t *testing.T) {
	publisher := newSnapshotOnlyPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	populate := func(rating int32) func(*write.Engine) error {
		return func(engine *write.Engine) error {
			movieSchema := must(schema.Object("Movie", []schema.Field{
				{Name: "id", Type: schema.Long},
				{Name: "rating", Type: schema.Int},
			}, "id"))
			if err := engine.AddType(movieSchema); err != nil {
				return err
			}
			_, err := engine.Add("Movie", write.Record{"id": int64(1), "rating": rating})
			return err
		}
	}
	if err := producer.RunSnapshotCycle(context.Background(), 1, populate(10)); err != nil {
		t.Fatalf("RunSnapshotCycle(1) error = %v", err)
	}
	if err := producer.RunSnapshotCycle(context.Background(), 2, populate(11)); err != nil {
		t.Fatalf("RunSnapshotCycle(2) error = %v", err)
	}
	if _, ok := publisher.Snapshot(2); !ok {
		t.Fatalf("snapshot 2 missing")
	}
}

func TestRunSnapshotCycleWithNumStatesBetweenSnapshotsPublishesOnCadence(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher, WithNumStatesBetweenSnapshots(1))
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	populate := func(rating int32) func(*write.Engine) error {
		return func(engine *write.Engine) error {
			movieSchema := must(schema.Object("Movie", []schema.Field{
				{Name: "id", Type: schema.Long},
				{Name: "rating", Type: schema.Int},
			}, "id"))
			if err := engine.AddType(movieSchema); err != nil {
				return err
			}
			_, err := engine.Add("Movie", write.Record{"id": int64(1), "rating": rating})
			return err
		}
	}
	if err := producer.RunSnapshotCycle(context.Background(), 1, populate(10)); err != nil {
		t.Fatalf("RunSnapshotCycle(1) error = %v", err)
	}
	if err := producer.RunSnapshotCycle(context.Background(), 2, populate(11)); err != nil {
		t.Fatalf("RunSnapshotCycle(2) error = %v", err)
	}
	if err := producer.RunSnapshotCycle(context.Background(), 3, populate(12)); err != nil {
		t.Fatalf("RunSnapshotCycle(3) error = %v", err)
	}
	if _, ok := publisher.Snapshot(1); !ok {
		t.Fatalf("snapshot 1 missing")
	}
	if _, ok := publisher.Snapshot(2); ok {
		t.Fatalf("snapshot 2 should be skipped by cadence")
	}
	if _, ok := publisher.Snapshot(3); !ok {
		t.Fatalf("snapshot 3 missing")
	}
	if _, ok := publisher.Delta(1, 2); !ok {
		t.Fatalf("delta 1->2 missing")
	}
	if _, ok := publisher.Delta(2, 3); !ok {
		t.Fatalf("delta 2->3 missing")
	}
	if _, ok := publisher.ReverseDelta(2, 1); !ok {
		t.Fatalf("reverse delta 2->1 missing")
	}
	if _, ok := publisher.ReverseDelta(3, 2); !ok {
		t.Fatalf("reverse delta 3->2 missing")
	}
}

func TestRunSnapshotCycleSnapshotCadenceFallsBackWithoutDeltaPublisher(t *testing.T) {
	publisher := newSnapshotOnlyPublisher()
	producer, err := New(publisher, WithNumStatesBetweenSnapshots(10))
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	populate := func(version int64) func(*write.Engine) error {
		return func(engine *write.Engine) error {
			movieSchema := must(schema.Object("Movie", []schema.Field{
				{Name: "id", Type: schema.Long},
				{Name: "rating", Type: schema.Int},
			}, "id"))
			if err := engine.AddType(movieSchema); err != nil {
				return err
			}
			_, err := engine.Add("Movie", write.Record{"id": int64(1), "rating": int32(version)})
			return err
		}
	}
	if err := producer.RunSnapshotCycle(context.Background(), 1, populate(1)); err != nil {
		t.Fatalf("RunSnapshotCycle(1) error = %v", err)
	}
	if err := producer.RunSnapshotCycle(context.Background(), 2, populate(2)); err != nil {
		t.Fatalf("RunSnapshotCycle(2) error = %v", err)
	}
	if _, ok := publisher.Snapshot(1); !ok {
		t.Fatalf("snapshot 1 missing")
	}
	if _, ok := publisher.Snapshot(2); !ok {
		t.Fatalf("snapshot 2 should still publish without delta publisher")
	}
}

func TestRunCompactionCyclePublishesCompactedState(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	err = producer.RunSnapshotCycle(context.Background(), 1, func(engine *write.Engine) error {
		movieSchema := must(schema.Object("Movie", []schema.Field{
			{Name: "id", Type: schema.Long},
			{Name: "title", Type: schema.Reference, ReferencedType: "String"},
		}, "id"))
		if err := engine.AddType(movieSchema); err != nil {
			return err
		}
		if _, err := engine.AddString("a"); err != nil {
			return err
		}
		if _, err := engine.Add("String", nil); err != nil {
			return err
		}
		title, err := engine.AddString("c")
		if err != nil {
			return err
		}
		if _, err := engine.Add("Movie", write.Record{"id": int64(1), "title": write.Ref(title)}); err != nil {
			return err
		}
		if _, err := engine.Add("Movie", nil); err != nil {
			return err
		}
		_, err = engine.Add("Movie", write.Record{"id": int64(2), "title": write.Ref(title)})
		return err
	})
	if err != nil {
		t.Fatalf("RunSnapshotCycle() error = %v", err)
	}

	version, err := producer.RunCompactionCycle(context.Background(), 2, write.CompactionConfig{
		MinCandidateHoleCostInBytes: 0,
		MinCandidateHolePercentage:  0,
	})
	if err != nil {
		t.Fatalf("RunCompactionCycle() error = %v", err)
	}
	if version != 2 {
		t.Fatalf("RunCompactionCycle() version = %d, want 2", version)
	}
	if producer.LastVersion() != 2 {
		t.Fatalf("LastVersion() = %d, want 2", producer.LastVersion())
	}
	data, ok := publisher.Snapshot(2)
	if !ok {
		t.Fatalf("compacted snapshot missing")
	}
	engine, err := read.ReadSnapshot(bytes.NewReader(data))
	if err != nil {
		t.Fatalf("ReadSnapshot(compacted) error = %v", err)
	}
	movieType, _ := engine.Type("Movie")
	titleOrdinal, ok := movieType.Object.ReadOrdinal(1, "title")
	if !ok || titleOrdinal != 1 {
		t.Fatalf("Movie[1].title ordinal = %d/%v, want 1/true", titleOrdinal, ok)
	}
	stringType, _ := engine.Type("String")
	value, ok := stringType.Object.ReadString(titleOrdinal, "value")
	if !ok || value != "c" {
		t.Fatalf("String[%d].value = %q/%v, want c/true", titleOrdinal, value, ok)
	}
}

func TestRunCompactionCycleNotifiesListener(t *testing.T) {
	publisher := NewInMemoryPublisher()
	listener := &recordingCycleListener{}
	producer, err := New(publisher, WithCycleListener(listener))
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	err = producer.RunSnapshotCycle(context.Background(), 1, func(engine *write.Engine) error {
		return populateCompactionCandidate(engine)
	})
	if err != nil {
		t.Fatalf("RunSnapshotCycle() error = %v", err)
	}
	if _, err := producer.RunCompactionCycle(context.Background(), 2, write.CompactionConfig{
		MinCandidateHoleCostInBytes: 0,
		MinCandidateHolePercentage:  0,
	}); err != nil {
		t.Fatalf("RunCompactionCycle() error = %v", err)
	}
	if listener.begin != 2 {
		t.Fatalf("listener begin = %d, want 2", listener.begin)
	}
	if listener.success != 2 {
		t.Fatalf("listener success = %d, want 2", listener.success)
	}
	if listener.failed != nil {
		t.Fatalf("listener failed = %v, want nil", listener.failed)
	}
}

func TestRunCompactionCycleRecordsFailureMetrics(t *testing.T) {
	publisher := &failingPublisher{failVersion: 2}
	metrics := &recordingProducerMetrics{}
	producer, err := New(publisher, WithMetricsCollector(metrics))
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := producer.RunSnapshotCycle(context.Background(), 1, func(engine *write.Engine) error {
		return populateCompactionCandidate(engine)
	}); err != nil {
		t.Fatalf("RunSnapshotCycle() error = %v", err)
	}
	if _, err := producer.RunCompactionCycle(context.Background(), 2, write.CompactionConfig{
		MinCandidateHoleCostInBytes: 0,
		MinCandidateHolePercentage:  0,
	}); err == nil {
		t.Fatalf("RunCompactionCycle() error = nil, want publish error")
	}
	if metrics.started != 2 {
		t.Fatalf("metrics started = %d, want 2", metrics.started)
	}
	if metrics.succeeded != 1 {
		t.Fatalf("metrics succeeded = %d, want 1", metrics.succeeded)
	}
	if metrics.failed != 2 {
		t.Fatalf("metrics failed = %d, want 2", metrics.failed)
	}
}

func TestRunCompactionCycleNoopWhenNoCandidates(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	err = producer.RunSnapshotCycle(context.Background(), 1, func(engine *write.Engine) error {
		movieSchema := must(schema.Object("Movie", []schema.Field{{Name: "id", Type: schema.Long}}, "id"))
		if err := engine.AddType(movieSchema); err != nil {
			return err
		}
		_, err := engine.Add("Movie", write.Record{"id": int64(1)})
		return err
	})
	if err != nil {
		t.Fatalf("RunSnapshotCycle() error = %v", err)
	}
	version, err := producer.RunCompactionCycle(context.Background(), 2, write.CompactionConfig{
		MinCandidateHoleCostInBytes: 1 << 20,
		MinCandidateHolePercentage:  99,
	})
	if err != nil {
		t.Fatalf("RunCompactionCycle() error = %v", err)
	}
	if version != 0 {
		t.Fatalf("RunCompactionCycle() version = %d, want 0", version)
	}
	if producer.LastVersion() != 1 {
		t.Fatalf("LastVersion() = %d, want 1", producer.LastVersion())
	}
	if _, ok := publisher.Snapshot(2); ok {
		t.Fatalf("unexpected compacted snapshot when no candidates")
	}
}

func TestRunCompactionCycleNoopWithoutPriorState(t *testing.T) {
	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	version, err := producer.RunCompactionCycle(context.Background(), 1, write.CompactionConfig{
		MinCandidateHoleCostInBytes: 0,
		MinCandidateHolePercentage:  0,
	})
	if err != nil {
		t.Fatalf("RunCompactionCycle() error = %v", err)
	}
	if version != 0 {
		t.Fatalf("RunCompactionCycle() version = %d, want 0", version)
	}
}

func TestRestoreFromReadStateSeedsDeltaPublication(t *testing.T) {
	previous, _ := deltaProducerFixtureEngines(t)
	var snapshot bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot); err != nil {
		t.Fatalf("WriteSnapshot(previous) error = %v", err)
	}
	readState, err := read.ReadSnapshot(bytes.NewReader(snapshot.Bytes()))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}

	publisher := NewInMemoryPublisher()
	producer, err := New(publisher)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := producer.RestoreFromReadState(1, readState); err != nil {
		t.Fatalf("RestoreFromReadState() error = %v", err)
	}
	if producer.LastVersion() != 1 {
		t.Fatalf("LastVersion() after restore = %d, want 1", producer.LastVersion())
	}
	if err := producer.RunSnapshotCycle(context.Background(), 2, func(engine *write.Engine) error {
		movieSchema := must(schema.Object("Movie", []schema.Field{
			{Name: "id", Type: schema.Long},
			{Name: "title", Type: schema.Reference, ReferencedType: "String"},
			{Name: "rating", Type: schema.Int},
		}, "id"))
		if err := engine.AddType(movieSchema); err != nil {
			return err
		}
		title0, err := engine.AddString("Go title")
		if err != nil {
			return err
		}
		title1, err := engine.AddString("Delta title")
		if err != nil {
			return err
		}
		if _, err := engine.Add("Movie", write.Record{"id": int64(7), "title": write.Ref(title0), "rating": int32(42)}); err != nil {
			return err
		}
		if _, err := engine.Add("Movie", write.Record{"id": int64(8), "title": write.Ref(title1), "rating": int32(84)}); err != nil {
			return err
		}
		return nil
	}); err != nil {
		t.Fatalf("RunSnapshotCycle() error = %v", err)
	}

	delta, ok := publisher.Delta(1, 2)
	if !ok {
		t.Fatalf("delta 1->2 missing after restored cycle")
	}
	engineFromSnapshot, err := read.ReadSnapshot(bytes.NewReader(snapshot.Bytes()))
	if err != nil {
		t.Fatalf("ReadSnapshot(before) error = %v", err)
	}
	if err := engineFromSnapshot.ApplyDelta(bytes.NewReader(delta)); err != nil {
		t.Fatalf("ApplyDelta(1->2) error = %v", err)
	}
	movieType, ok := engineFromSnapshot.Type("Movie")
	if !ok {
		t.Fatalf("Movie type missing")
	}
	id, ok := movieType.Object.ReadLong(1, "id")
	if !ok || id != 8 {
		t.Fatalf("Movie[1].id = %d/%v, want 8/true", id, ok)
	}

}

func deltaProducerFixtureEngines(t *testing.T) (*write.Engine, *write.Engine) {
	t.Helper()
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
		{Name: "rating", Type: schema.Int},
	}, "id"))
	previous := write.New()
	if err := previous.AddType(movieSchema); err != nil {
		t.Fatalf("previous AddType() error = %v", err)
	}
	title0, err := previous.AddString("Go title")
	if err != nil {
		t.Fatalf("previous AddString() error = %v", err)
	}
	if _, err := previous.Add("Movie", write.Record{"id": int64(7), "title": write.Ref(title0), "rating": int32(42)}); err != nil {
		t.Fatalf("previous Add() error = %v", err)
	}
	current := write.New()
	if err := current.AddType(movieSchema); err != nil {
		t.Fatalf("current AddType() error = %v", err)
	}
	curTitle0, err := current.AddString("Go title")
	if err != nil {
		t.Fatalf("current AddString() error = %v", err)
	}
	curTitle1, err := current.AddString("Delta title")
	if err != nil {
		t.Fatalf("current AddString() error = %v", err)
	}
	if _, err := current.Add("Movie", write.Record{"id": int64(7), "title": write.Ref(curTitle0), "rating": int32(42)}); err != nil {
		t.Fatalf("current Add() first error = %v", err)
	}
	if _, err := current.Add("Movie", write.Record{"id": int64(8), "title": write.Ref(curTitle1), "rating": int32(84)}); err != nil {
		t.Fatalf("current Add() second error = %v", err)
	}
	return previous, current
}

func must(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}

type snapshotOnlyPublisher struct {
	snapshots map[int64][]byte
}

func newSnapshotOnlyPublisher() *snapshotOnlyPublisher {
	return &snapshotOnlyPublisher{snapshots: map[int64][]byte{}}
}

func (p *snapshotOnlyPublisher) PublishSnapshot(_ context.Context, version int64, data []byte) error {
	p.snapshots[version] = append([]byte(nil), data...)
	return nil
}

func (p *snapshotOnlyPublisher) Snapshot(version int64) ([]byte, bool) {
	data, ok := p.snapshots[version]
	return append([]byte(nil), data...), ok
}

type recordingCycleListener struct {
	begin   int64
	success int64
	failed  error
}

func (l *recordingCycleListener) BeginCycle(version int64) {
	l.begin = version
}

func (l *recordingCycleListener) CycleSucceeded(version int64) {
	l.success = version
}

func (l *recordingCycleListener) CycleFailed(_ int64, err error) {
	l.failed = err
}

type recordingProducerMetrics struct {
	started   int64
	succeeded int64
	failed    int64
}

func (m *recordingProducerMetrics) CycleStarted(version int64) {
	m.started = version
}

func (m *recordingProducerMetrics) CycleSucceeded(version int64) {
	m.succeeded = version
}

func (m *recordingProducerMetrics) CycleFailed(version int64) {
	m.failed = version
}

type failingPublisher struct {
	failVersion int64
}

func (p *failingPublisher) PublishSnapshot(_ context.Context, version int64, _ []byte) error {
	if version == p.failVersion {
		return errors.New("publish failed")
	}
	return nil
}

func populateCompactionCandidate(engine *write.Engine) error {
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
	}, "id"))
	if err := engine.AddType(movieSchema); err != nil {
		return err
	}
	if _, err := engine.AddString("a"); err != nil {
		return err
	}
	if _, err := engine.Add("String", nil); err != nil {
		return err
	}
	title, err := engine.AddString("c")
	if err != nil {
		return err
	}
	if _, err := engine.Add("Movie", write.Record{"id": int64(1), "title": write.Ref(title)}); err != nil {
		return err
	}
	if _, err := engine.Add("Movie", nil); err != nil {
		return err
	}
	_, err = engine.Add("Movie", write.Record{"id": int64(2), "title": write.Ref(title)})
	return err
}
