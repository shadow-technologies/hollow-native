// SPDX-License-Identifier: Apache-2.0

package consumer

import (
	"context"
	"errors"
	"fmt"
	"io"
	"slices"
	"strconv"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/shadow-technologies/hollow-native/go/read"
)

// checkConsistent reports whether an engine holds exactly the data of the
// version its header names.
func checkConsistent(ch *chain, e read.Engine) error {
	v, err := strconv.ParseInt(e.Header.HeaderTags["version"], 10, 64)
	if err != nil {
		return fmt.Errorf("engine without a version tag: %v", err)
	}
	movies, ok := e.Type("Movie")
	if !ok {
		return errors.New("Movie type missing")
	}
	var ids []int64
	for o := range movies.Object.Ordinals() {
		id, _ := movies.Object.ReadLong(o, "id")
		title, _ := movies.Object.ReadOrdinal(o, "title")
		strs, _ := e.Type("String")
		if s, ok := strs.Object.ReadString(title, "value"); !ok || s != fmt.Sprintf("movie %d", id) {
			return fmt.Errorf("version %d: movie %d has title %q", v, id, s)
		}
		ids = append(ids, id)
	}
	slices.Sort(ids)
	if !slices.Equal(ids, ch.ids[v]) {
		return fmt.Errorf("version %d holds movies %v, want %v", v, ids, ch.ids[v])
	}
	return nil
}

// Readers never lock and always see one whole version, while refreshes
// move the consumer forward, backward and through double snapshots. Run
// with -race.
func TestReadersSeeConsistentStatesDuringRefreshes(t *testing.T) {
	ch := linearChain(t, 6)
	c := mustNew(t, newMemStore(ch))
	if err := c.RefreshTo(bg, 1); err != nil {
		t.Fatal(err)
	}
	var (
		wg    sync.WaitGroup
		stop  atomic.Bool
		reads atomic.Int64
		fail  atomic.Value
	)
	for range 4 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for !stop.Load() {
				if err := checkConsistent(ch, c.Engine()); err != nil {
					fail.Store(err)
					return
				}
				reads.Add(1)
			}
		}()
	}
	for i := range 30 {
		target := int64(1 + (i*5)%6)
		if i%7 == 0 {
			c.ForceDoubleSnapshotNextUpdate()
		}
		if err := c.RefreshTo(bg, target); err != nil {
			t.Fatalf("RefreshTo(%d) error = %v", target, err)
		}
	}
	for reads.Load() < 100 && fail.Load() == nil {
		time.Sleep(time.Millisecond)
	}
	stop.Store(true)
	wg.Wait()
	if err, _ := fail.Load().(error); err != nil {
		t.Fatal(err)
	}
}

// An engine taken from the consumer keeps reading its version, unchanged,
// after the consumer has moved on: object longevity without copies.
func TestEnginesOutliveRefreshes(t *testing.T) {
	ch := linearChain(t, 4)
	c := mustNew(t, newMemStore(ch))
	var engines []read.Engine
	for _, v := range []int64{1, 2, 3, 4, 2} {
		if err := c.RefreshTo(bg, v); err != nil {
			t.Fatal(err)
		}
		engines = append(engines, c.Engine())
	}
	for i, e := range engines {
		if err := checkConsistent(ch, e); err != nil {
			t.Fatalf("engine %d: %v", i, err)
		}
	}
	// A delta shares the states of the types it does not change.
	same := buildChain(t, []int64{1, 2}, []int64{1, 2})
	c2 := mustNew(t, newMemStore(same))
	if err := c2.RefreshTo(bg, 1); err != nil {
		t.Fatal(err)
	}
	before, _ := c2.Engine().Type("Movie")
	if err := c2.RefreshTo(bg, 2); err != nil {
		t.Fatal(err)
	}
	after, _ := c2.Engine().Type("Movie")
	if before.Object != after.Object {
		t.Fatalf("a delta that does not change Movie copied its state")
	}
}

// gate is a retriever that holds every snapshot open until released, and
// records how many run at once.
type gate struct {
	*memStore
	inFlight, maxInFlight atomic.Int32
	release               chan struct{}
	entered               chan struct{}
}

func newGate(ch *chain) *gate {
	return &gate{memStore: newMemStore(ch), release: make(chan struct{}), entered: make(chan struct{}, 100)}
}

func (g *gate) OpenBlob(ctx context.Context, b Blob) (io.ReadCloser, error) {
	if !b.IsSnapshot() {
		return g.memStore.OpenBlob(ctx, b)
	}
	n := g.inFlight.Add(1)
	defer g.inFlight.Add(-1)
	for {
		m := g.maxInFlight.Load()
		if n <= m || g.maxInFlight.CompareAndSwap(m, n) {
			break
		}
	}
	g.entered <- struct{}{}
	<-g.release
	return g.memStore.OpenBlob(ctx, b)
}

func TestConcurrentRefreshesAreSerialised(t *testing.T) {
	ch := linearChain(t, 3)
	g := newGate(ch)
	c := mustNew(t, g, WithDoubleSnapshotConfig(DoubleSnapshotConfig{AllowDoubleSnapshot: true}))
	var wg sync.WaitGroup
	errs := make(chan error, 3)
	for _, v := range []int64{1, 2, 3} {
		wg.Add(1)
		go func() {
			defer wg.Done()
			errs <- c.RefreshTo(bg, v)
		}()
	}
	// One refresh enters the retriever; the others wait for the lock.
	<-g.entered
	time.Sleep(20 * time.Millisecond)
	if n := g.inFlight.Load(); n != 1 {
		t.Fatalf("%d refreshes in the retriever at once", n)
	}
	close(g.release)
	wg.Wait()
	close(errs)
	for err := range errs {
		if err != nil {
			t.Fatal(err)
		}
	}
	if g.maxInFlight.Load() != 1 {
		t.Fatalf("refreshes overlapped: %d at once", g.maxInFlight.Load())
	}
}

type blockingWatcher struct {
	calls   atomic.Int32
	entered chan struct{}
	release chan struct{}
}

func (w *blockingWatcher) Latest(context.Context) (int64, error) {
	if w.calls.Add(1) == 1 {
		close(w.entered)
		<-w.release
		return 1, nil
	}
	return 2, nil
}

func TestRefreshSerialisesAnnouncementLookups(t *testing.T) {
	ch := linearChain(t, 2)
	w := &blockingWatcher{entered: make(chan struct{}), release: make(chan struct{})}
	c := mustNew(t, newMemStore(ch), WithAnnouncementWatcher(w))
	first := c.TriggerAsyncRefresh(bg)
	<-w.entered
	// If the second lookup runs now it can advance to 2 before the
	// first refresh gets its answer and rolls the consumer back to 1.
	ctx, cancel := context.WithCancel(bg)
	cancel()
	err := c.Refresh(ctx)
	close(w.release)
	if err := <-first; err != nil {
		t.Fatal(err)
	}
	if !errors.Is(err, context.Canceled) || w.calls.Load() != 1 {
		t.Fatalf("waiting refresh returned %v, watcher called %d times", err, w.calls.Load())
	}
	requireVersion(t, c, ch, 1)
	if err := c.Refresh(bg); err != nil {
		t.Fatal(err)
	}
	requireVersion(t, c, ch, 2)
}

func TestRefreshWaitingForTheLockHonoursItsContext(t *testing.T) {
	ch := linearChain(t, 2)
	g := newGate(ch)
	c := mustNew(t, g)
	done := make(chan error, 1)
	go func() { done <- c.RefreshTo(bg, 1) }()
	<-g.entered
	ctx, cancel := context.WithTimeout(bg, 10*time.Millisecond)
	defer cancel()
	if err := c.RefreshTo(ctx, 2); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("RefreshTo waiting for the lock: error = %v, want DeadlineExceeded", err)
	}
	if _, err := c.HoldVersion(ctx, 2); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("HoldVersion waiting for the lock: error = %v, want DeadlineExceeded", err)
	}
	close(g.release)
	if err := <-done; err != nil {
		t.Fatal(err)
	}
	// Neither a cancelled wait nor a cancelled refresh counts as a failed
	// transition.
	cancelled, cancelNow := context.WithCancel(bg)
	cancelNow()
	if err := c.RefreshTo(cancelled, 2); err == nil {
		t.Fatalf("RefreshTo with a cancelled context succeeded")
	}
	if c.NumFailedDeltaTransitions() != 0 || c.NumFailedSnapshotTransitions() != 0 {
		t.Fatalf("a cancelled refresh marked transitions failed")
	}
}

// Listeners may be added and removed while refreshes run.
func TestListenerRegistrationDuringRefreshes(t *testing.T) {
	ch := linearChain(t, 4)
	c := mustNew(t, newMemStore(ch))
	var wg sync.WaitGroup
	wg.Add(1)
	go func() {
		defer wg.Done()
		for i := range 200 {
			l := &recorder{}
			c.AddRefreshListener(l)
			c.AddRefreshTransitionListener(&transitionLog{})
			if i%2 == 0 {
				c.RemoveRefreshListener(l)
			}
		}
	}()
	for i := range 20 {
		if err := c.RefreshTo(bg, int64(1+i%4)); err != nil {
			t.Fatal(err)
		}
		_ = c.Version()
		_ = c.LongevityStats()
	}
	wg.Wait()
}

func TestTriggerAsyncRefreshWithDelay(t *testing.T) {
	ch := linearChain(t, 2)
	c := mustNew(t, newMemStore(ch))
	ctx, cancel := context.WithCancel(bg)
	ch1 := c.TriggerAsyncRefreshWithDelay(ctx, time.Hour)
	cancel()
	if err := <-ch1; !errors.Is(err, context.Canceled) {
		t.Fatalf("cancelled delayed refresh: %v", err)
	}
	if err := <-c.TriggerAsyncRefreshWithDelay(bg, time.Millisecond); err != nil {
		t.Fatal(err)
	}
	requireVersion(t, c, ch, 2)
}
