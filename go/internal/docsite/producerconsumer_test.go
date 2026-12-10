// SPDX-License-Identifier: Apache-2.0

package docsite

// Examples of docs/go/produce.md and docs/go/consume.md.

import (
	"bytes"
	"context"
	"fmt"
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"sync"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/api"
	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/internal/docsite/movieapi"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// cycleLogger is a producer.CycleListener that logs every cycle.
type cycleLogger struct {
	log *slog.Logger
}

func (l cycleLogger) OnNewDeltaChain(version int64) {
	l.log.Info("hollow: starting a new delta chain", "version", version)
}

func (l cycleLogger) OnCycleStart(version int64) {}

func (l cycleLogger) OnCycleComplete(status producer.Status) {
	if status.Err != nil {
		l.log.Error("hollow: cycle failed", "version", status.Version, "err", status.Err)
		return
	}
	l.log.Info("hollow: cycle complete", "version", status.Version, "elapsed", status.Elapsed)
}

// producerMetrics keeps the producer's latest metrics for a metrics
// endpoint to read.
type producerMetrics struct {
	mu     sync.Mutex
	latest producer.Metrics
}

func (m *producerMetrics) Collect(latest producer.Metrics) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.latest = latest
}

func newConfiguredProducer(publishDir, stagingDir string, log *slog.Logger, metrics *producerMetrics) (*producer.Producer, error) {
	publisher, err := producer.NewFilesystemPublisher(publishDir)
	if err != nil {
		return nil, err
	}
	announcer, err := producer.NewFilesystemAnnouncer(publishDir)
	if err != nil {
		return nil, err
	}
	return producer.New(publisher,
		producer.WithAnnouncer(announcer),
		producer.WithListener(cycleLogger{log}),
		producer.WithMetricsCollector(metrics),
		producer.WithBlobStagingDir(stagingDir),
		producer.WithNumStatesBetweenSnapshots(4),
		producer.WithTargetMaxTypeShardSize(16<<20),
	)
}

func compact(ctx context.Context, p *producer.Producer) (bool, error) {
	version, err := p.RunCompactionCycle(ctx, write.CompactionConfig{
		MinCandidateHoleCostInBytes: 0,
		MinCandidateHolePercentage:  10,
	})
	if err != nil {
		return false, err
	}
	return version != producer.VersionNone, nil // VersionNone: nothing to compact
}

// refreshLogger is a consumer.RefreshListener that logs failed refreshes.
type refreshLogger struct {
	consumer.BaseRefreshListener
	log *slog.Logger
}

func (l refreshLogger) RefreshFailed(before, after, requested int64, err error) {
	l.log.Error("hollow: refresh failed",
		"from", before, "at", after, "requested", requested, "err", err)
}

func newConfiguredConsumer(publishDir string, watcher consumer.AnnouncementWatcher, log *slog.Logger) (*consumer.Consumer, error) {
	return consumer.New(consumer.FilesystemRetriever{Root: publishDir},
		consumer.WithAnnouncementWatcher(watcher),
		consumer.WithRefreshListener(refreshLogger{log: log}),
		consumer.WithDoubleSnapshotConfig(consumer.DoubleSnapshotConfig{
			AllowDoubleSnapshot:           true,
			MaxDeltasBeforeDoubleSnapshot: 32,
		}),
	)
}

func handleRequest(w io.Writer, movies *api.Binding[*movieapi.MovieAPI]) {
	current := movies.Current() // one version for the whole request
	fmt.Fprintln(w, current.MovieTypeAPI().Count(), "movies:")
	for movie := range current.AllMovie() {
		title, _ := movie.Title()
		fmt.Fprintln(w, "-", title)
	}
}

func diffHeldVersions(ctx context.Context, w io.Writer, c *consumer.Consumer, older, newer int64) error {
	before, err := c.HoldVersion(ctx, older)
	if err != nil {
		return err
	}
	defer before.Close()
	after, err := c.HoldVersion(ctx, newer)
	if err != nil {
		return err
	}
	defer after.Close()

	diff, err := after.DiffFrom(before)
	if err != nil {
		return err
	}
	for _, typeName := range diff.ChangedTypes() {
		fmt.Fprintf(w, "%s: %d removed, %d added\n",
			typeName, diff.Removed[typeName].Len(), diff.Added[typeName].Len())
	}
	return nil
}

func TestProducerConsumerAPIs(t *testing.T) {
	ctx := context.Background()
	dir := t.TempDir()
	var logs bytes.Buffer
	log := slog.New(slog.NewTextHandler(&logs, nil))
	metrics := &producerMetrics{}
	p, err := newConfiguredProducer(dir, t.TempDir(), log, metrics)
	if err != nil {
		t.Fatal(err)
	}
	v1, err := publishMovies(ctx, p, movies)
	if err != nil {
		t.Fatal(err)
	}
	v2, err := publishMovies(ctx, p, updatedMovies)
	if err != nil {
		t.Fatal(err)
	}
	// Only the first cycle of the chain published a snapshot.
	if _, err := os.Stat(filepath.Join(dir, fmt.Sprintf("snapshot-%d", v2))); !os.IsNotExist(err) {
		t.Errorf("snapshot of the second cycle: %v, want none", err)
	}
	if metrics.latest.CyclesSucceeded != 2 || metrics.latest.LastAnnouncedVersion != v2 {
		t.Errorf("metrics %+v", metrics.latest)
	}
	if !bytes.Contains(logs.Bytes(), []byte("hollow: cycle complete")) {
		t.Errorf("no cycle logged:\n%s", logs.String())
	}

	// A consumer reaches v2 from the snapshot of v1 and a delta.
	watcher, err := consumer.NewFilesystemAnnouncementWatcher(dir, 0)
	if err != nil {
		t.Fatal(err)
	}
	defer watcher.Close()
	c, err := newConfiguredConsumer(dir, watcher, log)
	if err != nil {
		t.Fatal(err)
	}
	if err := c.Refresh(ctx); err != nil {
		t.Fatal(err)
	}
	if c.Version() != v2 {
		t.Fatalf("consumer at %d, want %d", c.Version(), v2)
	}
	b := movieapi.BindMovieAPI(c)
	defer b.Close()
	var out bytes.Buffer
	handleRequest(&out, b)
	if err := diffHeldVersions(ctx, &out, c, v1, v2); err != nil {
		t.Fatal(err)
	}
	checkOutput(t, "producer-consumer", out.String())

	// Compaction: remove most records, then fill the holes.
	var many []Movie
	for i := range 200 {
		many = append(many, Movie{ID: int64(i), Title: fmt.Sprint("Movie ", i), ReleaseYear: 2000})
	}
	if _, err := publishMovies(ctx, p, many); err != nil {
		t.Fatal(err)
	}
	if _, err := publishMovies(ctx, p, many[150:]); err != nil {
		t.Fatal(err)
	}
	compacted, err := compact(ctx, p)
	if err != nil {
		t.Fatal(err)
	}
	if !compacted {
		t.Fatal("nothing compacted")
	}
	if compacted, err = compact(ctx, p); err != nil || compacted {
		t.Fatalf("second compaction: %v, %v; want nothing to compact", compacted, err)
	}
	if err := c.Refresh(ctx); err != nil {
		t.Fatal(err)
	}
	highest := int32(-1)
	for movie := range movieapi.NewMovieAPI(c.Engine()).AllMovie() {
		highest = max(highest, movie.Ordinal())
	}
	if highest >= 60 {
		t.Errorf("highest ordinal after compaction %d, want < 60", highest)
	}
}

func TestDoubleSnapshotDefault(t *testing.T) {
	if consumer.DefaultDoubleSnapshotConfig != (consumer.DoubleSnapshotConfig{AllowDoubleSnapshot: true, MaxDeltasBeforeDoubleSnapshot: 32}) {
		t.Errorf("default changed: %+v; update docs/go/consume.md", consumer.DefaultDoubleSnapshotConfig)
	}
}
