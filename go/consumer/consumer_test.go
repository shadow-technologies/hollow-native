package consumer

import (
	"bytes"
	"context"
	"errors"
	"io"
	"path/filepath"
	"sync"
	"testing"
	"time"

	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func TestConsumerRefreshToJavaSnapshot(t *testing.T) {
	c, err := New(FilesystemRetriever{Root: filepath.Join("..", "testdata", "java-fixtures", "blobs")})
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 1); err != nil {
		t.Fatalf("RefreshTo() error = %v", err)
	}
	if c.Version() != 1 {
		t.Fatalf("Version() = %d, want 1", c.Version())
	}
	if _, ok := c.Engine().Type("MovieRecord"); !ok {
		t.Fatalf("MovieRecord type missing after refresh")
	}
}

func TestConsumerRefreshUsesAnnouncementWatcher(t *testing.T) {
	c, err := New(
		FilesystemRetriever{Root: filepath.Join("..", "testdata", "java-fixtures", "blobs")},
		WithAnnouncementWatcher(StaticAnnouncementWatcher{Version: 2}),
	)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := c.Refresh(context.Background()); err != nil {
		t.Fatalf("Refresh() error = %v", err)
	}
	if c.Version() != 2 {
		t.Fatalf("Version() = %d, want 2", c.Version())
	}
}

func TestConsumerRefreshToAppliesDelta(t *testing.T) {
	previous, current := deltaFixtureEngines(t)
	var snapshot bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	var delta bytes.Buffer
	if err := current.WriteDeltaFrom(previous, &delta); err != nil {
		t.Fatalf("WriteDeltaFrom() error = %v", err)
	}

	retriever := memoryRetriever{
		snapshots: map[int64][]byte{1: snapshot.Bytes()},
		deltas:    map[[2]int64][]byte{{1, 2}: delta.Bytes()},
	}
	c, err := New(retriever)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 1); err != nil {
		t.Fatalf("RefreshTo(1) error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 2); err != nil {
		t.Fatalf("RefreshTo(2) error = %v", err)
	}
	movieType, ok := c.Engine().Type("Movie")
	if !ok {
		t.Fatalf("Movie type missing")
	}
	id, ok := movieType.Object.ReadLong(1, "id")
	if !ok || id != 8 {
		t.Fatalf("Movie[1].id = %d/%v, want 8/true", id, ok)
	}
}

func TestConsumerRefreshToWithDoubleSnapshotSkipsDelta(t *testing.T) {
	previous, current := deltaFixtureEngines(t)
	var snapshot1 bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot1); err != nil {
		t.Fatalf("WriteSnapshot(previous) error = %v", err)
	}
	var snapshot2 bytes.Buffer
	if err := current.WriteSnapshot(&snapshot2); err != nil {
		t.Fatalf("WriteSnapshot(current) error = %v", err)
	}
	var delta bytes.Buffer
	if err := current.WriteDeltaFrom(previous, &delta); err != nil {
		t.Fatalf("WriteDeltaFrom() error = %v", err)
	}
	retriever := &trackingRetriever{
		memoryRetriever: memoryRetriever{
			snapshots: map[int64][]byte{
				1: snapshot1.Bytes(),
				2: snapshot2.Bytes(),
			},
			deltas: map[[2]int64][]byte{
				{1, 2}: delta.Bytes(),
			},
		},
	}
	c, err := New(retriever, WithDoubleSnapshot(true))
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 1); err != nil {
		t.Fatalf("RefreshTo(1) error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 2); err != nil {
		t.Fatalf("RefreshTo(2) error = %v", err)
	}
	if retriever.deltaCalls != 0 {
		t.Fatalf("delta calls = %d, want 0", retriever.deltaCalls)
	}
	if retriever.snapshotCalls != 2 {
		t.Fatalf("snapshot calls = %d, want 2", retriever.snapshotCalls)
	}
	movieType, ok := c.Engine().Type("Movie")
	if !ok {
		t.Fatalf("Movie type missing")
	}
	id, ok := movieType.Object.ReadLong(1, "id")
	if !ok || id != 8 {
		t.Fatalf("Movie[1].id = %d/%v, want 8/true", id, ok)
	}
}

func TestConsumerRefreshToWithMaxDeltasBeforeSnapshotZeroAlwaysUsesSnapshots(t *testing.T) {
	previous, current := deltaFixtureEngines(t)
	var snapshot1 bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot1); err != nil {
		t.Fatalf("WriteSnapshot(previous) error = %v", err)
	}
	var snapshot2 bytes.Buffer
	if err := current.WriteSnapshot(&snapshot2); err != nil {
		t.Fatalf("WriteSnapshot(current) error = %v", err)
	}
	var delta bytes.Buffer
	if err := current.WriteDeltaFrom(previous, &delta); err != nil {
		t.Fatalf("WriteDeltaFrom() error = %v", err)
	}
	retriever := &trackingRetriever{
		memoryRetriever: memoryRetriever{
			snapshots: map[int64][]byte{
				1: snapshot1.Bytes(),
				2: snapshot2.Bytes(),
			},
			deltas: map[[2]int64][]byte{
				{1, 2}: delta.Bytes(),
			},
		},
	}
	c, err := New(retriever, WithMaxDeltasBeforeSnapshot(0))
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 1); err != nil {
		t.Fatalf("RefreshTo(1) error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 2); err != nil {
		t.Fatalf("RefreshTo(2) error = %v", err)
	}
	if retriever.deltaCalls != 0 {
		t.Fatalf("delta calls = %d, want 0", retriever.deltaCalls)
	}
	if retriever.snapshotCalls != 2 {
		t.Fatalf("snapshot calls = %d, want 2", retriever.snapshotCalls)
	}
}

func TestConsumerRefreshToWithMaxDeltasBeforeSnapshotThreshold(t *testing.T) {
	v1, v2, v3 := deltaChainFixtureEngines(t)
	var snapshot1 bytes.Buffer
	if err := v1.WriteSnapshot(&snapshot1); err != nil {
		t.Fatalf("WriteSnapshot(v1) error = %v", err)
	}
	var snapshot3 bytes.Buffer
	if err := v3.WriteSnapshot(&snapshot3); err != nil {
		t.Fatalf("WriteSnapshot(v3) error = %v", err)
	}
	var delta12 bytes.Buffer
	if err := v2.WriteDeltaFrom(v1, &delta12); err != nil {
		t.Fatalf("WriteDeltaFrom(v1->v2) error = %v", err)
	}
	var delta23 bytes.Buffer
	if err := v3.WriteDeltaFrom(v2, &delta23); err != nil {
		t.Fatalf("WriteDeltaFrom(v2->v3) error = %v", err)
	}
	retriever := &trackingRetriever{
		memoryRetriever: memoryRetriever{
			snapshots: map[int64][]byte{
				1: snapshot1.Bytes(),
				3: snapshot3.Bytes(),
			},
			deltas: map[[2]int64][]byte{
				{1, 2}: delta12.Bytes(),
				{2, 3}: delta23.Bytes(),
			},
		},
	}
	c, err := New(retriever, WithMaxDeltasBeforeSnapshot(1))
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 1); err != nil {
		t.Fatalf("RefreshTo(1) error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 2); err != nil {
		t.Fatalf("RefreshTo(2) error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 3); err != nil {
		t.Fatalf("RefreshTo(3) error = %v", err)
	}
	if retriever.deltaCalls != 1 {
		t.Fatalf("delta calls = %d, want 1", retriever.deltaCalls)
	}
	if retriever.snapshotCalls != 2 {
		t.Fatalf("snapshot calls = %d, want 2", retriever.snapshotCalls)
	}
	movieType, ok := c.Engine().Type("Movie")
	if !ok {
		t.Fatalf("Movie type missing")
	}
	id, ok := movieType.Object.ReadLong(2, "id")
	if !ok || id != 9 {
		t.Fatalf("Movie[2].id = %d/%v, want 9/true", id, ok)
	}
}

func TestConsumerRefreshToSameVersionNoopDoesNotReload(t *testing.T) {
	previous, _ := deltaFixtureEngines(t)
	var snapshot bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	retriever := &trackingRetriever{
		memoryRetriever: memoryRetriever{
			snapshots: map[int64][]byte{1: snapshot.Bytes()},
		},
	}
	c, err := New(retriever)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 1); err != nil {
		t.Fatalf("RefreshTo(1) first error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 1); err != nil {
		t.Fatalf("RefreshTo(1) second error = %v", err)
	}
	if retriever.snapshotCalls != 1 {
		t.Fatalf("snapshot calls = %d, want 1", retriever.snapshotCalls)
	}
	if retriever.deltaCalls != 0 {
		t.Fatalf("delta calls = %d, want 0", retriever.deltaCalls)
	}
}

func TestConsumerRefreshToSerializesConcurrentRefreshes(t *testing.T) {
	previous, _ := deltaFixtureEngines(t)
	var snapshot bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	retriever := newBlockingRetriever(snapshot.Bytes())
	c, err := New(retriever)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	first := make(chan error, 1)
	go func() {
		first <- c.RefreshTo(context.Background(), 1)
	}()
	<-retriever.entered
	second := make(chan error, 1)
	go func() {
		second <- c.RefreshTo(context.Background(), 1)
	}()
	select {
	case <-retriever.secondEntered:
		t.Fatalf("second refresh reached snapshot retrieval before first completed")
	case <-time.After(30 * time.Millisecond):
	}
	close(retriever.release)
	if err := <-first; err != nil {
		t.Fatalf("first RefreshTo() error = %v", err)
	}
	if err := <-second; err != nil {
		t.Fatalf("second RefreshTo() error = %v", err)
	}
	if calls := retriever.calls(); calls != 1 {
		t.Fatalf("snapshot calls = %d, want 1", calls)
	}
}

func TestConsumerRefreshToRespectsContextWhileWaitingForRefreshLock(t *testing.T) {
	previous, _ := deltaFixtureEngines(t)
	var snapshot bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	retriever := newBlockingRetriever(snapshot.Bytes())
	c, err := New(retriever)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	first := make(chan error, 1)
	go func() {
		first <- c.RefreshTo(context.Background(), 1)
	}()
	<-retriever.entered
	blockedCtx, cancel := context.WithTimeout(context.Background(), 20*time.Millisecond)
	defer cancel()
	err = c.RefreshTo(blockedCtx, 1)
	if !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("blocked RefreshTo() error = %v, want context deadline exceeded", err)
	}
	if calls := retriever.calls(); calls != 1 {
		t.Fatalf("snapshot calls while blocked = %d, want 1", calls)
	}
	close(retriever.release)
	if err := <-first; err != nil {
		t.Fatalf("first RefreshTo() error = %v", err)
	}
}

func TestConsumerRefreshToWithTypeFilterLoadsFilteredSnapshot(t *testing.T) {
	c, err := New(
		FilesystemRetriever{Root: filepath.Join("..", "testdata", "java-fixtures", "blobs")},
		WithTypeFilter(read.NewTypeFilterBuilder().ExcludeAll().IncludeRecursive("MovieRecord").Build()),
	)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 1); err != nil {
		t.Fatalf("RefreshTo() error = %v", err)
	}
	if _, ok := c.Engine().Type("MovieRecord"); !ok {
		t.Fatalf("MovieRecord should be retained")
	}
	if _, ok := c.Engine().Type("String"); !ok {
		t.Fatalf("String should be retained by recursive type filter")
	}
	if _, ok := c.Engine().Type("CollectionRecord"); ok {
		t.Fatalf("CollectionRecord should be filtered out")
	}
}

func TestConsumerRefreshToWithTypeFilterSkipsDelta(t *testing.T) {
	previous, current := deltaFixtureEngines(t)
	var snapshot1 bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot1); err != nil {
		t.Fatalf("WriteSnapshot(previous) error = %v", err)
	}
	var snapshot2 bytes.Buffer
	if err := current.WriteSnapshot(&snapshot2); err != nil {
		t.Fatalf("WriteSnapshot(current) error = %v", err)
	}
	var delta bytes.Buffer
	if err := current.WriteDeltaFrom(previous, &delta); err != nil {
		t.Fatalf("WriteDeltaFrom() error = %v", err)
	}
	retriever := &trackingRetriever{
		memoryRetriever: memoryRetriever{
			snapshots: map[int64][]byte{
				1: snapshot1.Bytes(),
				2: snapshot2.Bytes(),
			},
			deltas: map[[2]int64][]byte{
				{1, 2}: delta.Bytes(),
			},
		},
	}
	c, err := New(retriever, WithTypeFilter(read.NewTypeFilterBuilder().ExcludeAll().Include("Movie").Build()))
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 1); err != nil {
		t.Fatalf("RefreshTo(1) error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 2); err != nil {
		t.Fatalf("RefreshTo(2) error = %v", err)
	}
	if retriever.deltaCalls != 0 {
		t.Fatalf("delta calls = %d, want 0", retriever.deltaCalls)
	}
	if retriever.snapshotCalls != 2 {
		t.Fatalf("snapshot calls = %d, want 2", retriever.snapshotCalls)
	}
	movieType, ok := c.Engine().Type("Movie")
	if !ok {
		t.Fatalf("Movie type missing")
	}
	if id, ok := movieType.Object.ReadLong(1, "id"); !ok || id != 8 {
		t.Fatalf("Movie[1].id = %d/%v, want 8/true", id, ok)
	}
}

func TestConsumerRefreshToWithObjectLongevityPreservesPriorEngineView(t *testing.T) {
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "rating", Type: schema.Int},
	}, "id"))
	previous := write.New()
	if err := previous.AddType(movieSchema); err != nil {
		t.Fatalf("previous AddType() error = %v", err)
	}
	if _, err := previous.Add("Movie", write.Record{"id": int64(1), "rating": int32(10)}); err != nil {
		t.Fatalf("previous Add() error = %v", err)
	}
	current := write.New()
	if err := current.AddType(movieSchema); err != nil {
		t.Fatalf("current AddType() error = %v", err)
	}
	if _, err := current.Add("Movie", write.Record{"id": int64(1), "rating": int32(11)}); err != nil {
		t.Fatalf("current Add() error = %v", err)
	}
	var snapshot bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot); err != nil {
		t.Fatalf("WriteSnapshot(previous) error = %v", err)
	}
	var delta bytes.Buffer
	if err := current.WriteDeltaFrom(previous, &delta); err != nil {
		t.Fatalf("WriteDeltaFrom() error = %v", err)
	}
	retriever := memoryRetriever{
		snapshots: map[int64][]byte{1: snapshot.Bytes()},
		deltas:    map[[2]int64][]byte{{1, 2}: delta.Bytes()},
	}
	c, err := New(retriever, WithObjectLongevity(true))
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 1); err != nil {
		t.Fatalf("RefreshTo(1) error = %v", err)
	}
	priorEngine := c.Engine()
	priorIndex, err := index.NewUniqueKey(priorEngine, "Movie", "id")
	if err != nil {
		t.Fatalf("NewUniqueKey(prior) error = %v", err)
	}
	priorOrdinal, ok := priorIndex.Find(int64(1))
	if !ok {
		t.Fatalf("prior id=1 missing")
	}
	priorMovieType, ok := priorEngine.Type("Movie")
	if !ok {
		t.Fatalf("Movie type missing in prior engine")
	}
	priorRating, ok := priorMovieType.Object.ReadInt(priorOrdinal, "rating")
	if !ok || priorRating != 10 {
		t.Fatalf("prior Movie[id=1].rating = %d/%v, want 10/true", priorRating, ok)
	}
	if err := c.RefreshTo(context.Background(), 2); err != nil {
		t.Fatalf("RefreshTo(2) error = %v", err)
	}
	currentEngine := c.Engine()
	currentMovieType, ok := currentEngine.Type("Movie")
	if !ok {
		t.Fatalf("Movie type missing in current engine")
	}
	currentIndex, err := index.NewUniqueKey(currentEngine, "Movie", "id")
	if err != nil {
		t.Fatalf("NewUniqueKey(current) error = %v", err)
	}
	currentOrdinal, ok := currentIndex.Find(int64(1))
	if !ok {
		t.Fatalf("current id=1 missing")
	}
	currentRating, ok := currentMovieType.Object.ReadInt(currentOrdinal, "rating")
	if !ok || currentRating != 11 {
		t.Fatalf("current Movie[id=1].rating = %d/%v, want 11/true", currentRating, ok)
	}
	priorRating, ok = priorMovieType.Object.ReadInt(priorOrdinal, "rating")
	if !ok || priorRating != 10 {
		t.Fatalf("prior Movie[id=1].rating after refresh = %d/%v, want 10/true", priorRating, ok)
	}
}

func TestConsumerRefreshToFallsBackToSnapshotWhenDeltaApplyFails(t *testing.T) {
	previous, current := deltaFixtureEngines(t)
	var snapshot1 bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot1); err != nil {
		t.Fatalf("WriteSnapshot(previous) error = %v", err)
	}
	var snapshot2 bytes.Buffer
	if err := current.WriteSnapshot(&snapshot2); err != nil {
		t.Fatalf("WriteSnapshot(current) error = %v", err)
	}
	retriever := &trackingRetriever{
		memoryRetriever: memoryRetriever{
			snapshots: map[int64][]byte{
				1: snapshot1.Bytes(),
				2: snapshot2.Bytes(),
			},
			deltas: map[[2]int64][]byte{
				{1, 2}: []byte("not-a-valid-hollow-delta"),
			},
		},
	}
	c, err := New(retriever)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 1); err != nil {
		t.Fatalf("RefreshTo(1) error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 2); err != nil {
		t.Fatalf("RefreshTo(2) with fallback error = %v", err)
	}
	if retriever.deltaCalls != 1 {
		t.Fatalf("delta calls = %d, want 1", retriever.deltaCalls)
	}
	if retriever.snapshotCalls != 2 {
		t.Fatalf("snapshot calls = %d, want 2", retriever.snapshotCalls)
	}
	movieType, ok := c.Engine().Type("Movie")
	if !ok {
		t.Fatalf("Movie type missing")
	}
	id, ok := movieType.Object.ReadLong(1, "id")
	if !ok || id != 8 {
		t.Fatalf("Movie[1].id = %d/%v, want 8/true", id, ok)
	}
}

func TestConsumerAsyncRefreshNotifiesListeners(t *testing.T) {
	previous, _ := deltaFixtureEngines(t)
	var snapshot bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	listener := &recordingListener{}
	c, err := New(
		memoryRetriever{snapshots: map[int64][]byte{1: snapshot.Bytes()}},
		WithAnnouncementWatcher(StaticAnnouncementWatcher{Version: 1}),
		WithRefreshListener(listener),
	)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := <-c.TriggerAsyncRefresh(context.Background()); err != nil {
		t.Fatalf("TriggerAsyncRefresh() error = %v", err)
	}
	if listener.begin != [2]int64{-1, 1} {
		t.Fatalf("begin = %v, want [-1 1]", listener.begin)
	}
	if listener.success != [2]int64{-1, 1} {
		t.Fatalf("success = %v, want [-1 1]", listener.success)
	}
}

func TestConsumerRefreshRecordsMetrics(t *testing.T) {
	previous, _ := deltaFixtureEngines(t)
	var snapshot bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	metrics := &recordingMetrics{}
	c, err := New(
		memoryRetriever{snapshots: map[int64][]byte{1: snapshot.Bytes()}},
		WithMetricsCollector(metrics),
	)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 1); err != nil {
		t.Fatalf("RefreshTo() error = %v", err)
	}
	if metrics.started != [2]int64{-1, 1} {
		t.Fatalf("started = %v, want [-1 1]", metrics.started)
	}
	if metrics.succeeded != [2]int64{-1, 1} {
		t.Fatalf("succeeded = %v, want [-1 1]", metrics.succeeded)
	}
	if metrics.failures != 0 {
		t.Fatalf("failures = %d, want 0", metrics.failures)
	}
}

func TestConsumerRefreshToNotifiesTransitionListenersForDeltaPath(t *testing.T) {
	previous, current := deltaFixtureEngines(t)
	var snapshot bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot); err != nil {
		t.Fatalf("WriteSnapshot(previous) error = %v", err)
	}
	var delta bytes.Buffer
	if err := current.WriteDeltaFrom(previous, &delta); err != nil {
		t.Fatalf("WriteDeltaFrom() error = %v", err)
	}
	transitions := &recordingTransitionListener{}
	c, err := New(
		memoryRetriever{
			snapshots: map[int64][]byte{1: snapshot.Bytes()},
			deltas:    map[[2]int64][]byte{{1, 2}: delta.Bytes()},
		},
		WithRefreshTransitionListener(transitions),
	)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 1); err != nil {
		t.Fatalf("RefreshTo(1) error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 2); err != nil {
		t.Fatalf("RefreshTo(2) error = %v", err)
	}
	if transitions.snapshotApplied != 1 {
		t.Fatalf("snapshotApplied = %d, want 1", transitions.snapshotApplied)
	}
	if transitions.deltaApplied != 1 {
		t.Fatalf("deltaApplied = %d, want 1", transitions.deltaApplied)
	}
	if len(transitions.blobKinds) != 2 ||
		transitions.blobKinds[0] != RefreshTransitionSnapshot ||
		transitions.blobKinds[1] != RefreshTransitionDelta {
		t.Fatalf("blobKinds = %v, want [snapshot delta]", transitions.blobKinds)
	}
}

func TestConsumerRefreshToNotifiesTransitionListenersForSnapshotFallback(t *testing.T) {
	previous, current := deltaFixtureEngines(t)
	var snapshot1 bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot1); err != nil {
		t.Fatalf("WriteSnapshot(previous) error = %v", err)
	}
	var snapshot2 bytes.Buffer
	if err := current.WriteSnapshot(&snapshot2); err != nil {
		t.Fatalf("WriteSnapshot(current) error = %v", err)
	}
	transitions := &recordingTransitionListener{}
	c, err := New(
		memoryRetriever{
			snapshots: map[int64][]byte{
				1: snapshot1.Bytes(),
				2: snapshot2.Bytes(),
			},
			deltas: map[[2]int64][]byte{
				{1, 2}: []byte("invalid-delta"),
			},
		},
		WithRefreshTransitionListener(transitions),
	)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 1); err != nil {
		t.Fatalf("RefreshTo(1) error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 2); err != nil {
		t.Fatalf("RefreshTo(2) error = %v", err)
	}
	if transitions.snapshotApplied != 2 {
		t.Fatalf("snapshotApplied = %d, want 2", transitions.snapshotApplied)
	}
	if transitions.deltaApplied != 0 {
		t.Fatalf("deltaApplied = %d, want 0", transitions.deltaApplied)
	}
	if len(transitions.blobKinds) != 3 ||
		transitions.blobKinds[0] != RefreshTransitionSnapshot ||
		transitions.blobKinds[1] != RefreshTransitionDelta ||
		transitions.blobKinds[2] != RefreshTransitionSnapshot {
		t.Fatalf("blobKinds = %v, want [snapshot delta snapshot]", transitions.blobKinds)
	}
}

func TestConsumerRefreshToDetailedListenerReceivesRequestedVersion(t *testing.T) {
	previous, _ := deltaFixtureEngines(t)
	var snapshot bytes.Buffer
	if err := previous.WriteSnapshot(&snapshot); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	listener := &recordingDetailedListener{}
	c, err := New(
		memoryRetriever{snapshots: map[int64][]byte{1: snapshot.Bytes()}},
		WithRefreshListener(listener),
	)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 1); err != nil {
		t.Fatalf("RefreshTo() error = %v", err)
	}
	if len(listener.detailed) != 1 {
		t.Fatalf("len(detailed) = %d, want 1", len(listener.detailed))
	}
	if listener.detailed[0] != [3]int64{-1, 1, 1} {
		t.Fatalf("detailed = %v, want [[-1 1 1]]", listener.detailed)
	}
}

type recordingMetrics struct {
	started   [2]int64
	succeeded [2]int64
	failures  int
}

func (m *recordingMetrics) RefreshStarted(currentVersion, requestedVersion int64) {
	m.started = [2]int64{currentVersion, requestedVersion}
}

func (m *recordingMetrics) RefreshSucceeded(beforeVersion, afterVersion int64) {
	m.succeeded = [2]int64{beforeVersion, afterVersion}
}

func (m *recordingMetrics) RefreshFailed(_, _ int64) {
	m.failures++
}

type recordingListener struct {
	begin   [2]int64
	success [2]int64
	failed  error
}

func (l *recordingListener) BeginRefresh(currentVersion, requestedVersion int64) {
	l.begin = [2]int64{currentVersion, requestedVersion}
}

func (l *recordingListener) RefreshSuccessful(beforeVersion, afterVersion int64) {
	l.success = [2]int64{beforeVersion, afterVersion}
}

func (l *recordingListener) RefreshFailed(_, _ int64, err error) {
	l.failed = err
}

type recordingDetailedListener struct {
	detailed [][3]int64
}

func (l *recordingDetailedListener) BeginRefresh(int64, int64) {}

func (l *recordingDetailedListener) RefreshSuccessful(int64, int64) {}

func (l *recordingDetailedListener) RefreshFailed(int64, int64, error) {}

func (l *recordingDetailedListener) RefreshSuccessfulDetailed(beforeVersion, afterVersion, requestedVersion int64) {
	l.detailed = append(l.detailed, [3]int64{beforeVersion, afterVersion, requestedVersion})
}

type recordingTransitionListener struct {
	blobKinds       []RefreshTransitionKind
	snapshotApplied int
	deltaApplied    int
}

func (l *recordingTransitionListener) BlobLoaded(kind RefreshTransitionKind, _, _ int64) {
	l.blobKinds = append(l.blobKinds, kind)
}

func (l *recordingTransitionListener) SnapshotApplied(int64, read.Engine) {
	l.snapshotApplied++
}

func (l *recordingTransitionListener) DeltaApplied(int64, int64, read.Engine) {
	l.deltaApplied++
}

type memoryRetriever struct {
	snapshots map[int64][]byte
	deltas    map[[2]int64][]byte
}

func (r memoryRetriever) RetrieveSnapshot(_ context.Context, version int64) (io.ReadCloser, error) {
	return io.NopCloser(bytes.NewReader(r.snapshots[version])), nil
}

func (r memoryRetriever) RetrieveDelta(_ context.Context, fromVersion, toVersion int64) (io.ReadCloser, error) {
	return io.NopCloser(bytes.NewReader(r.deltas[[2]int64{fromVersion, toVersion}])), nil
}

type trackingRetriever struct {
	memoryRetriever
	snapshotCalls int
	deltaCalls    int
}

func (r *trackingRetriever) RetrieveSnapshot(ctx context.Context, version int64) (io.ReadCloser, error) {
	r.snapshotCalls++
	return r.memoryRetriever.RetrieveSnapshot(ctx, version)
}

func (r *trackingRetriever) RetrieveDelta(ctx context.Context, fromVersion, toVersion int64) (io.ReadCloser, error) {
	r.deltaCalls++
	return r.memoryRetriever.RetrieveDelta(ctx, fromVersion, toVersion)
}

type blockingRetriever struct {
	data          []byte
	mu            sync.Mutex
	snapshotCall  int
	entered       chan struct{}
	secondEntered chan struct{}
	release       chan struct{}
}

func newBlockingRetriever(data []byte) *blockingRetriever {
	return &blockingRetriever{
		data:          append([]byte(nil), data...),
		entered:       make(chan struct{}, 1),
		secondEntered: make(chan struct{}, 1),
		release:       make(chan struct{}),
	}
}

func (r *blockingRetriever) RetrieveSnapshot(_ context.Context, _ int64) (io.ReadCloser, error) {
	r.mu.Lock()
	r.snapshotCall++
	call := r.snapshotCall
	r.mu.Unlock()
	if call == 1 {
		r.entered <- struct{}{}
		<-r.release
	} else if call == 2 {
		r.secondEntered <- struct{}{}
	}
	return io.NopCloser(bytes.NewReader(r.data)), nil
}

func (r *blockingRetriever) RetrieveDelta(context.Context, int64, int64) (io.ReadCloser, error) {
	return nil, io.EOF
}

func (r *blockingRetriever) calls() int {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.snapshotCall
}

func deltaFixtureEngines(t *testing.T) (*write.Engine, *write.Engine) {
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

func deltaChainFixtureEngines(t *testing.T) (*write.Engine, *write.Engine, *write.Engine) {
	t.Helper()
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
		{Name: "rating", Type: schema.Int},
	}, "id"))
	v1 := write.New()
	if err := v1.AddType(movieSchema); err != nil {
		t.Fatalf("v1 AddType() error = %v", err)
	}
	v1Title, err := v1.AddString("Go title")
	if err != nil {
		t.Fatalf("v1 AddString() error = %v", err)
	}
	if _, err := v1.Add("Movie", write.Record{"id": int64(7), "title": write.Ref(v1Title), "rating": int32(42)}); err != nil {
		t.Fatalf("v1 Add() error = %v", err)
	}

	v2 := write.New()
	if err := v2.AddType(movieSchema); err != nil {
		t.Fatalf("v2 AddType() error = %v", err)
	}
	v2Title0, err := v2.AddString("Go title")
	if err != nil {
		t.Fatalf("v2 AddString() first error = %v", err)
	}
	v2Title1, err := v2.AddString("Delta title")
	if err != nil {
		t.Fatalf("v2 AddString() second error = %v", err)
	}
	if _, err := v2.Add("Movie", write.Record{"id": int64(7), "title": write.Ref(v2Title0), "rating": int32(42)}); err != nil {
		t.Fatalf("v2 Add() first error = %v", err)
	}
	if _, err := v2.Add("Movie", write.Record{"id": int64(8), "title": write.Ref(v2Title1), "rating": int32(84)}); err != nil {
		t.Fatalf("v2 Add() second error = %v", err)
	}

	v3 := write.New()
	if err := v3.AddType(movieSchema); err != nil {
		t.Fatalf("v3 AddType() error = %v", err)
	}
	v3Title0, err := v3.AddString("Go title")
	if err != nil {
		t.Fatalf("v3 AddString() first error = %v", err)
	}
	v3Title1, err := v3.AddString("Delta title")
	if err != nil {
		t.Fatalf("v3 AddString() second error = %v", err)
	}
	v3Title2, err := v3.AddString("Third title")
	if err != nil {
		t.Fatalf("v3 AddString() third error = %v", err)
	}
	if _, err := v3.Add("Movie", write.Record{"id": int64(7), "title": write.Ref(v3Title0), "rating": int32(42)}); err != nil {
		t.Fatalf("v3 Add() first error = %v", err)
	}
	if _, err := v3.Add("Movie", write.Record{"id": int64(8), "title": write.Ref(v3Title1), "rating": int32(84)}); err != nil {
		t.Fatalf("v3 Add() second error = %v", err)
	}
	if _, err := v3.Add("Movie", write.Record{"id": int64(9), "title": write.Ref(v3Title2), "rating": int32(126)}); err != nil {
		t.Fatalf("v3 Add() third error = %v", err)
	}
	return v1, v2, v3
}

func must(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}
