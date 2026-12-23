// SPDX-License-Identifier: Apache-2.0

package consumer

import (
	"context"
	"errors"
	"io"
	"slices"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
)

var bg = context.Background()

// The parity suite's refresh sequence: first, next, last, back to first,
// middle, last again, with HollowConsumer's transitions.
func TestRefreshToTakesHollowConsumersTransitions(t *testing.T) {
	ch := linearChain(t, 5)
	dir := t.TempDir()
	ch.writeTo(t, dir)
	rec := &recorder{}
	c := mustNew(t, FilesystemRetriever{Root: dir}, WithRefreshListener(rec))
	steps := []struct {
		version     int64
		transitions string
	}{
		{1, "snapshot:1"},
		{2, "delta:2"},
		{5, "delta:3,delta:4,delta:5"},
		{1, "delta:4,delta:3,delta:2,delta:1"},
		{3, "delta:2,delta:3"},
		{5, "delta:4,delta:5"},
	}
	for _, s := range steps {
		if err := c.RefreshTo(bg, s.version); err != nil {
			t.Fatalf("RefreshTo(%d) error = %v", s.version, err)
		}
		requireVersion(t, c, ch, s.version)
		if got := transitions(rec.take()); got != s.transitions {
			t.Fatalf("RefreshTo(%d) transitions = %s, want %s", s.version, got, s.transitions)
		}
	}
}

func TestRefreshWithoutWatcherMovesToLatest(t *testing.T) {
	ch := linearChain(t, 4)
	c := mustNew(t, newMemStore(ch))
	if err := c.Refresh(bg); err != nil {
		t.Fatalf("Refresh() error = %v", err)
	}
	requireVersion(t, c, ch, 4)
}

func TestRefreshFollowsTheAnnouncementWatcher(t *testing.T) {
	ch := linearChain(t, 4)
	c := mustNew(t, newMemStore(ch), WithAnnouncementWatcher(StaticAnnouncementWatcher{Version: 3}))
	if err := c.Refresh(bg); err != nil {
		t.Fatalf("Refresh() error = %v", err)
	}
	requireVersion(t, c, ch, 3)
}

// Before anything is announced, a refresh initialises the empty state, as
// Java does.
func TestRefreshWithNothingAnnouncedInitialisesTheEmptyState(t *testing.T) {
	ch := linearChain(t, 2)
	rec := &recorder{}
	c := mustNew(t, newMemStore(ch), WithRefreshListener(rec),
		WithAnnouncementWatcher(StaticAnnouncementWatcher{Version: NoAnnouncementAvailable}))
	if err := c.Refresh(bg); err != nil {
		t.Fatalf("Refresh() error = %v", err)
	}
	if c.Version() != VersionNone || len(c.Engine().Types) != 0 {
		t.Fatalf("after an empty announcement: version %s, %d types", ver(c.Version()), len(c.Engine().Types))
	}
	if ev := rec.take(); len(ev) != 0 {
		t.Fatalf("events for the empty state: %v", ev)
	}
	// The next refresh loads a snapshot.
	if err := c.RefreshTo(bg, 2); err != nil {
		t.Fatalf("RefreshTo(2) error = %v", err)
	}
	requireVersion(t, c, ch, 2)
	// A missing announcement is not a request to follow reverse deltas.
	rec.take()
	if err := c.Refresh(bg); err != nil {
		t.Fatal(err)
	}
	requireVersion(t, c, ch, 2)
	if ev := rec.take(); len(ev) != 0 {
		t.Fatalf("events for missing announcement after initial load: %v", ev)
	}
}

func TestRefreshToAMissingVersionStopsAtTheNearestBelow(t *testing.T) {
	ch := linearChain(t, 3)
	rec := &recorder{}
	c := mustNew(t, newMemStore(ch), WithRefreshListener(rec))
	if err := c.RefreshTo(bg, 7); err != nil {
		t.Fatalf("RefreshTo(7) error = %v", err)
	}
	requireVersion(t, c, ch, 3)
	ev := rec.take()
	if last := ev[len(ev)-1]; last != "refreshSuccessful none 3 7" {
		t.Fatalf("last event %q, want refreshSuccessful none 3 7", last)
	}
}

func TestRefreshToAnUnreachableVersionFails(t *testing.T) {
	ch := linearChain(t, 3).without("snapshot-1")
	c := mustNew(t, newMemStore(ch))
	err := c.RefreshTo(bg, 1)
	if !errors.Is(err, ErrNoUpdatePlan) {
		t.Fatalf("RefreshTo(1) error = %v, want ErrNoUpdatePlan", err)
	}
	if c.Version() != VersionNone {
		t.Fatalf("Version() = %d after a failed initial load", c.Version())
	}
	if err := c.RefreshTo(bg, 3); err != nil {
		t.Fatalf("RefreshTo(3) error = %v", err)
	}
	// Moving down goes as far as reverse deltas lead, as in Java.
	if err := c.RefreshTo(bg, 0); err != nil {
		t.Fatalf("RefreshTo(0) error = %v", err)
	}
	requireVersion(t, c, ch, 1)
	if err := c.RefreshTo(bg, 0); !errors.Is(err, ErrNoUpdatePlan) {
		t.Fatalf("RefreshTo(0) from 1 error = %v, want ErrNoUpdatePlan", err)
	}
	requireVersion(t, c, ch, 1)
}

func TestRefreshToTheCurrentVersionDoesNothing(t *testing.T) {
	ch := linearChain(t, 2)
	store := newMemStore(ch)
	rec := &recorder{}
	c := mustNew(t, store, WithRefreshListener(rec))
	if err := c.RefreshTo(bg, 2); err != nil {
		t.Fatal(err)
	}
	rec.take()
	opened := len(store.openedBlobs())
	if err := c.RefreshTo(bg, 2); err != nil {
		t.Fatal(err)
	}
	if ev := rec.take(); len(ev) != 0 || len(store.openedBlobs()) != opened {
		t.Fatalf("refresh to the current version: events %v, blobs opened %v", ev, store.openedBlobs()[opened:])
	}
}

// Listener events come in Java's order.
func TestRefreshListenerEvents(t *testing.T) {
	ch := linearChain(t, 3)
	rec := &recorder{}
	c := mustNew(t, newMemStore(ch.without("snapshot-2", "snapshot-3")), WithRefreshListener(rec))
	if err := c.RefreshTo(bg, 2); err != nil {
		t.Fatal(err)
	}
	want := []string{
		"versionDetected 2",
		"refreshStarted none 2",
		"transitionsPlanned none 2 true [snapshot delta]",
		"blobLoaded snapshot-1",
		"snapshotApplied 1",
		"blobLoaded delta-1-2",
		"deltaApplied 1-2",
		"snapshotUpdateOccurred 2",
		"refreshSuccessful none 2 2",
	}
	if got := rec.take(); !slices.Equal(got, want) {
		t.Fatalf("snapshot plan events:\n got %q\nwant %q", got, want)
	}
	if err := c.RefreshTo(bg, 1); err != nil {
		t.Fatal(err)
	}
	want = []string{
		"versionDetected 1",
		"refreshStarted 2 1",
		"transitionsPlanned 2 1 false [reversedelta]",
		"blobLoaded reversedelta-2-1",
		"deltaUpdateOccurred 1",
		"deltaApplied 2-1",
		"refreshSuccessful 2 1 1",
	}
	if got := rec.take(); !slices.Equal(got, want) {
		t.Fatalf("delta plan events:\n got %q\nwant %q", got, want)
	}
}

type registering struct {
	recorder
	added, removed int
}

func (r *registering) OnBeforeAddition(*Consumer) { r.added++ }
func (r *registering) OnAfterRemoval(*Consumer)   { r.removed++ }

func TestAddAndRemoveRefreshListener(t *testing.T) {
	ch := linearChain(t, 2)
	c := mustNew(t, newMemStore(ch))
	l := &registering{}
	c.AddRefreshListener(l)
	c.AddRefreshListener(l) // once only
	if err := c.RefreshTo(bg, 1); err != nil {
		t.Fatal(err)
	}
	if n := strings.Count(strings.Join(l.take(), "\n"), "refreshSuccessful"); n != 1 || l.added != 1 {
		t.Fatalf("listener added twice: %d notifications, %d additions", n, l.added)
	}
	c.RemoveRefreshListener(l)
	if err := c.RefreshTo(bg, 2); err != nil {
		t.Fatal(err)
	}
	if ev := l.take(); len(ev) != 0 || l.removed != 1 {
		t.Fatalf("removed listener: events %v, removals %d", ev, l.removed)
	}
}

type transitionLog struct{ events []string }

func (l *transitionLog) BlobLoaded(b Blob) {
	l.events = append(l.events, string(b.Kind)+" "+ver(b.FromVersion)+" "+ver(b.ToVersion))
}
func (l *transitionLog) SnapshotApplied(int64, read.Engine)     {}
func (l *transitionLog) DeltaApplied(int64, int64, read.Engine) {}

// The hook package index uses sees every transition, reverse deltas
// included, and can be removed.
func TestRefreshTransitionListener(t *testing.T) {
	ch := linearChain(t, 2)
	c := mustNew(t, newMemStore(ch))
	l := &transitionLog{}
	c.AddRefreshTransitionListener(l)
	for _, v := range []int64{1, 2, 1} {
		if err := c.RefreshTo(bg, v); err != nil {
			t.Fatal(err)
		}
	}
	want := []string{"snapshot none 1", "delta 1 2", "reversedelta 2 1"}
	if !slices.Equal(l.events, want) {
		t.Fatalf("transition events %q, want %q", l.events, want)
	}
	c.RemoveRefreshTransitionListener(l)
	if err := c.RefreshTo(bg, 2); err != nil {
		t.Fatal(err)
	}
	if len(l.events) != 3 {
		t.Fatalf("removed transition listener still notified: %q", l.events)
	}
}

type collected struct{ all []Metrics }

func (m *collected) Collect(x Metrics) { m.all = append(m.all, x) }

func TestMetricsCollector(t *testing.T) {
	ch := linearChain(t, 2)
	m := &collected{}
	c := mustNew(t, newMemStore(ch.corrupt("delta-1-2").without("snapshot-2")), WithMetricsCollector(m))
	_ = c.RefreshTo(bg, 1)
	_ = c.RefreshTo(bg, 2)
	if len(m.all) != 2 {
		t.Fatalf("collected %d times", len(m.all))
	}
	first, last := m.all[0], m.all[1]
	if first.RefreshesSucceeded != 1 || first.RefreshesFailed != 0 || first.CurrentVersion != 1 || first.LastRefreshSuccess.IsZero() {
		t.Fatalf("after the first refresh: %+v", first)
	}
	// Version 1 holds a movie, an actor and a title string per id.
	if first.TotalPopulatedOrdinals != int64(3*len(ch.ids[1])) {
		t.Fatalf("records %d", first.TotalPopulatedOrdinals)
	}
	if last.RefreshesSucceeded != 1 || last.RefreshesFailed != 1 || last.CurrentVersion != 1 {
		t.Fatalf("after the failed refresh: %+v", last)
	}
	if got := c.Metrics(); got != last {
		t.Fatalf("Metrics() = %+v, want %+v", got, last)
	}
}

// A failed delta in a delta plan leaves the consumer on the last version it
// reached; the next refresh is a double snapshot.
func TestFailedDeltaLeavesTheLastVersionReachedAndForcesADoubleSnapshot(t *testing.T) {
	ch := linearChain(t, 3)
	store := newMemStore(ch.corrupt("delta-2-3"))
	rec := &recorder{}
	c := mustNew(t, store, WithRefreshListener(rec))
	if err := c.RefreshTo(bg, 1); err != nil {
		t.Fatal(err)
	}
	rec.take()
	err := c.RefreshTo(bg, 3)
	if err == nil {
		t.Fatalf("RefreshTo(3) over a corrupt delta succeeded")
	}
	requireVersion(t, c, ch, 2)
	ev := rec.take()
	if last := ev[len(ev)-1]; last != "refreshFailed 1 2 3" {
		t.Fatalf("last event %q, want refreshFailed 1 2 3", last)
	}
	if c.NumFailedDeltaTransitions() != 1 {
		t.Fatalf("NumFailedDeltaTransitions() = %d, want 1", c.NumFailedDeltaTransitions())
	}
	if err := c.RefreshTo(bg, 3); err != nil {
		t.Fatalf("RefreshTo(3) after the failure error = %v", err)
	}
	requireVersion(t, c, ch, 3)
	if got := transitions(rec.take()); got != "snapshot:3" {
		t.Fatalf("transitions after the failure = %s, want snapshot:3", got)
	}
}

// A snapshot plan that fails part way restores the state the consumer had,
// and a plan with a known failed transition is refused until cleared.
func TestFailedSnapshotPlanRestoresThePreviousState(t *testing.T) {
	ch := linearChain(t, 4)
	good := newMemStore(ch.without("snapshot-4"))
	bad := newMemStore(ch.without("snapshot-4").corrupt("delta-3-4"))
	store := &switchable{BlobRetriever: bad}
	c := mustNew(t, store)
	if err := c.RefreshTo(bg, 1); err != nil {
		t.Fatal(err)
	}
	before := c.Engine()
	c.ForceDoubleSnapshotNextUpdate()
	if err := c.RefreshTo(bg, 4); err == nil {
		t.Fatalf("RefreshTo(4) over a corrupt delta succeeded")
	}
	requireVersion(t, c, ch, 1)
	if got := c.Engine(); len(got.Types) != len(before.Types) || got.Types[0].Object != before.Types[0].Object {
		t.Fatalf("the previous engine was not restored")
	}
	store.BlobRetriever = good
	err := c.RefreshTo(bg, 4)
	if !errors.Is(err, ErrKnownFailedTransition) {
		t.Fatalf("RefreshTo(4) with a known failed transition: error = %v", err)
	}
	c.ClearFailedTransitions()
	if err := c.RefreshTo(bg, 4); err != nil {
		t.Fatalf("RefreshTo(4) after clearing: %v", err)
	}
	requireVersion(t, c, ch, 4)
}

// switchable lets a test swap the store under a consumer.
type switchable struct {
	BlobRetriever
}

func TestCorruptInitialSnapshotFails(t *testing.T) {
	ch := linearChain(t, 1)
	c := mustNew(t, newMemStore(ch.corrupt("snapshot-1")))
	if err := c.RefreshTo(bg, 1); err == nil {
		t.Fatalf("RefreshTo(1) over a corrupt snapshot succeeded")
	}
	if c.Version() != VersionNone || c.NumFailedSnapshotTransitions() != 1 {
		t.Fatalf("after a failed load: version %s, failed snapshots %d", ver(c.Version()), c.NumFailedSnapshotTransitions())
	}
}

// Without double snapshots, a missing delta is a dead end: the consumer
// goes as far as deltas take it.
func TestDoubleSnapshotNotAllowed(t *testing.T) {
	ch := linearChain(t, 4)
	rec := &recorder{}
	c := mustNew(t, newMemStore(ch.without("delta-2-3")), WithRefreshListener(rec),
		WithDoubleSnapshotConfig(DoubleSnapshotConfig{MaxDeltasBeforeDoubleSnapshot: 32}))
	if err := c.RefreshTo(bg, 1); err != nil {
		t.Fatal(err)
	}
	if err := c.RefreshTo(bg, 4); err != nil {
		t.Fatal(err)
	}
	requireVersion(t, c, ch, 2)
	if got := transitions(rec.take()); got != "snapshot:1,delta:2" {
		t.Fatalf("transitions %s", got)
	}
}

func TestMaxDeltasBeforeDoubleSnapshot(t *testing.T) {
	ch := linearChain(t, 4)
	rec := &recorder{}
	c := mustNew(t, newMemStore(ch), WithRefreshListener(rec),
		WithDoubleSnapshotConfig(DoubleSnapshotConfig{AllowDoubleSnapshot: true, MaxDeltasBeforeDoubleSnapshot: 2}))
	for _, v := range []int64{1, 3, 4, 1} {
		if err := c.RefreshTo(bg, v); err != nil {
			t.Fatal(err)
		}
	}
	if got, want := transitions(rec.take()), "snapshot:1,delta:2,delta:3,delta:4,snapshot:1"; got != want {
		t.Fatalf("transitions %s, want %s", got, want)
	}
	if _, err := New(newMemStore(ch), WithDoubleSnapshotConfig(DoubleSnapshotConfig{MaxDeltasBeforeDoubleSnapshot: -1})); err == nil {
		t.Fatalf("New accepted a negative MaxDeltasBeforeDoubleSnapshot")
	}
}

func TestDoubleSnapshotOnSchemaChange(t *testing.T) {
	ch := linearChain(t, 3)
	for _, filtered := range []bool{false, true} {
		rec := &recorder{}
		opts := []Option{WithRefreshListener(rec), WithDoubleSnapshotConfig(DoubleSnapshotConfig{
			AllowDoubleSnapshot: true, MaxDeltasBeforeDoubleSnapshot: 32, DoubleSnapshotOnSchemaChange: true})}
		if filtered {
			opts = append(opts, WithTypeFilter(read.NewTypeFilter().Exclude("Actor").Build()))
		}
		c := mustNew(t, newMemStore(ch), opts...)
		if err := c.RefreshTo(bg, 1); err != nil {
			t.Fatal(err)
		}
		// The producer's hash: what the blobs' header tag records, or for
		// an unfiltered consumer what its schemas hash to.
		hash := "producer-hash"
		if !filtered {
			hash = schemaHash(c.Engine())
		}
		if err := c.RefreshToVersion(bg, VersionInfo{Version: 2, Metadata: map[string]string{HeaderTagSchemaHash: hash}}); err != nil {
			t.Fatal(err)
		}
		if err := c.RefreshToVersion(bg, VersionInfo{Version: 3, Metadata: map[string]string{HeaderTagSchemaHash: "changed"}}); err != nil {
			t.Fatal(err)
		}
		if got, want := transitions(rec.take()), "snapshot:1,delta:2,snapshot:3"; got != want {
			t.Fatalf("filtered=%v: transitions %s, want %s", filtered, got, want)
		}
	}
}

// A filtered consumer follows deltas, as Java's does, and stays filtered.
func TestFilteredConsumerFollowsDeltas(t *testing.T) {
	ch := linearChain(t, 3)
	rec := &recorder{}
	c := mustNew(t, newMemStore(ch), WithRefreshListener(rec),
		WithTypeFilter(read.NewTypeFilter().Exclude("Actor").Build()))
	for _, v := range []int64{1, 3, 2} {
		if err := c.RefreshTo(bg, v); err != nil {
			t.Fatal(err)
		}
		requireVersion(t, c, ch, v)
		if _, ok := c.Engine().Type("Actor"); ok {
			t.Fatalf("filtered type Actor present at version %d", v)
		}
	}
	if got, want := transitions(rec.take()), "snapshot:1,delta:2,delta:3,delta:2"; got != want {
		t.Fatalf("transitions %s, want %s", got, want)
	}
}

type panicOnSuccess struct{ recorder }

func (*panicOnSuccess) RefreshSuccessful(_, _, _ int64) { panic("success callback") }

func TestSuccessPanicCannotStrandInitialLoad(t *testing.T) {
	ch := linearChain(t, 1)
	c := mustNew(t, newMemStore(ch), WithRefreshListener(&panicOnSuccess{}))
	func() {
		defer func() {
			if got := recover(); got != "success callback" {
				t.Fatalf("unexpected panic: %v", got)
			}
		}()
		_ = c.Refresh(bg)
	}()
	requireVersion(t, c, ch, 1)
	select {
	case <-c.InitialLoad():
	default:
		t.Fatal("initial load not signalled for published version")
	}
}

func TestInitialLoad(t *testing.T) {
	ch := linearChain(t, 1)
	c := mustNew(t, newMemStore(ch))
	select {
	case <-c.InitialLoad():
		t.Fatalf("InitialLoad closed before any refresh")
	default:
	}
	if err := <-c.TriggerAsyncRefresh(bg); err != nil {
		t.Fatal(err)
	}
	<-c.InitialLoad()
	requireVersion(t, c, ch, 1)
}

func TestNewRequiresARetriever(t *testing.T) {
	if _, err := New(nil); err == nil {
		t.Fatalf("New(nil) succeeded")
	}
}

// cancelOnRead cancels its context once a blob is opened, so that the read
// that follows sees the cancellation.
type cancelOnRead struct {
	*memStore
	cancel context.CancelFunc
}

func (s cancelOnRead) OpenBlob(ctx context.Context, b Blob) (io.ReadCloser, error) {
	rc, err := s.memStore.OpenBlob(ctx, b)
	s.cancel()
	return rc, err
}

func TestCancelledLoadIsNotAFailedTransition(t *testing.T) {
	ch := linearChain(t, 1)
	ctx, cancel := context.WithCancel(bg)
	c := mustNew(t, cancelOnRead{newMemStore(ch), cancel})
	err := c.RefreshTo(ctx, 1)
	if !errors.Is(err, context.Canceled) {
		t.Fatalf("RefreshTo cancelled mid-load: error = %v, want context.Canceled", err)
	}
	if c.Version() != VersionNone || c.NumFailedSnapshotTransitions() != 0 {
		t.Fatalf("after a cancelled load: version %s, failed snapshots %d", ver(c.Version()), c.NumFailedSnapshotTransitions())
	}
	if err := c.RefreshTo(bg, 1); err != nil {
		t.Fatal(err)
	}
	requireVersion(t, c, ch, 1)
}

type selfRegistering struct {
	BaseRefreshListener
	other *recorder
}

func (l *selfRegistering) OnBeforeAddition(c *Consumer) { c.AddRefreshListener(l.other) }
func (l *selfRegistering) OnAfterRemoval(c *Consumer)   { c.RemoveRefreshListener(l.other) }

// Registration callbacks may register listeners themselves.
func TestRegistrationCallbacksMayRegisterListeners(t *testing.T) {
	ch := linearChain(t, 1)
	c := mustNew(t, newMemStore(ch))
	l := &selfRegistering{other: &recorder{}}
	c.AddRefreshListener(l)
	if err := c.RefreshTo(bg, 1); err != nil {
		t.Fatal(err)
	}
	if len(l.other.take()) == 0 {
		t.Fatalf("listener registered by a callback was not notified")
	}
	c.RemoveRefreshListener(l)
	if c.hasListener(l.other) {
		t.Fatalf("listener not removed by the removal callback")
	}
}

// An empty-state consumer loads its first snapshot even when double
// snapshots are disallowed.
func TestEmptyStateLoadsWithoutDoubleSnapshots(t *testing.T) {
	ch := linearChain(t, 2)
	c := mustNew(t, newMemStore(ch), WithDoubleSnapshotConfig(DoubleSnapshotConfig{}))
	if err := c.RefreshTo(bg, VersionNone); err != nil {
		t.Fatal(err)
	}
	if err := c.RefreshTo(bg, 2); err != nil {
		t.Fatal(err)
	}
	requireVersion(t, c, ch, 2)
}
