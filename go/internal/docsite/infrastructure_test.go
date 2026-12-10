// SPDX-License-Identifier: Apache-2.0

package docsite

// Examples of docs/go/production.md: the four infrastructure interfaces
// implemented over an object store.

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/read"
)

// ObjectStore is what the adapters below need from an object store such as
// S3, GCS or Azure Blob Storage. Put replaces an object that exists; Get
// returns an error wrapping ErrObjectNotFound for one that does not; Delete
// of an object that does not exist succeeds.
type ObjectStore interface {
	Put(ctx context.Context, key string, data io.Reader) error
	Get(ctx context.Context, key string) (io.ReadCloser, error)
	List(ctx context.Context, prefix string) ([]string, error)
	Delete(ctx context.Context, key string) error
}

var ErrObjectNotFound = errors.New("object not found")

// BlobPublisher is a producer.Publisher that stores each blob under
// <namespace>/<name>, with the names of Hollow's filesystem layout.
type BlobPublisher struct {
	Store     ObjectStore
	Namespace string
}

func (p BlobPublisher) Publish(ctx context.Context, blob producer.Blob) error {
	r, err := blob.Open()
	if err != nil {
		return err
	}
	defer r.Close()
	return p.Store.Put(ctx, p.Namespace+"/"+producer.BlobName(blob), r)
}

// Withdraw makes BlobPublisher a producer.Withdrawer: the producer calls it
// for each blob of a cycle that failed after publishing.
func (p BlobPublisher) Withdraw(ctx context.Context, blob producer.Blob) error {
	return p.Store.Delete(ctx, p.Namespace+"/"+producer.BlobName(blob))
}

// Announcer is a producer.Announcer that writes the version to
// <namespace>/announced.version.
type Announcer struct {
	Store     ObjectStore
	Namespace string
}

func (a Announcer) Announce(ctx context.Context, version int64) error {
	text := strconv.FormatInt(version, 10)
	return a.Store.Put(ctx, a.Namespace+"/announced.version", strings.NewReader(text))
}

// BlobRetriever is a consumer.BlobRetriever that reads what BlobPublisher
// stores.
type BlobRetriever struct {
	Store     ObjectStore
	Namespace string
}

func (r BlobRetriever) SnapshotBlob(ctx context.Context, desiredVersion int64) (consumer.Blob, bool, error) {
	prefix := r.Namespace + "/snapshot-"
	keys, err := r.Store.List(ctx, prefix)
	if err != nil {
		return consumer.Blob{}, false, err
	}
	// The snapshot of desiredVersion or, if there is none, the newest one
	// before it.
	best, found := int64(0), false
	for _, key := range keys {
		v, err := strconv.ParseInt(strings.TrimPrefix(key, prefix), 10, 64)
		if err == nil && v <= desiredVersion && (!found || v > best) {
			best, found = v, true
		}
	}
	if !found {
		return consumer.Blob{}, false, nil
	}
	return consumer.SnapshotOf(best), true, nil
}

func (r BlobRetriever) DeltaBlob(ctx context.Context, currentVersion, desiredVersion int64) (consumer.Blob, bool, error) {
	return r.transitionFrom(ctx, "delta", currentVersion, desiredVersion)
}

func (r BlobRetriever) ReverseDeltaBlob(ctx context.Context, currentVersion, desiredVersion int64) (consumer.Blob, bool, error) {
	return r.transitionFrom(ctx, "reversedelta", currentVersion, desiredVersion)
}

// transitionFrom finds the blob <kind>-<from>-<to> for the given from. When
// there are several (a cycle that failed validation, or a restored
// producer, leaves more than one), consumer.ChooseDelta picks the one that
// leads to the desired version.
func (r BlobRetriever) transitionFrom(ctx context.Context, kind string, from, desired int64) (consumer.Blob, bool, error) {
	prefix := fmt.Sprintf("%s/%s-%d-", r.Namespace, kind, from)
	keys, err := r.Store.List(ctx, prefix)
	if err != nil {
		return consumer.Blob{}, false, err
	}
	var candidates []consumer.Blob
	for _, key := range keys {
		if to, err := strconv.ParseInt(strings.TrimPrefix(key, prefix), 10, 64); err == nil {
			candidates = append(candidates, consumer.DeltaOf(from, to))
		}
	}
	b, ok := consumer.ChooseDelta(candidates, desired)
	return b, ok, nil
}

func (r BlobRetriever) OpenBlob(ctx context.Context, b consumer.Blob) (io.ReadCloser, error) {
	return r.Store.Get(ctx, r.Namespace+"/"+b.String())
}

// AnnouncementWatcher is a consumer.AnnouncementWatcher that polls
// <namespace>/announced.version, and refreshes the consumers subscribed to
// it when the version changes. A version in <namespace>/pinned.version
// overrides the announced one.
type AnnouncementWatcher struct {
	store     ObjectStore
	namespace string
	stop      context.CancelFunc
	mu        sync.Mutex
	consumers []*consumer.Consumer
}

func NewAnnouncementWatcher(store ObjectStore, namespace string, interval time.Duration) *AnnouncementWatcher {
	ctx, stop := context.WithCancel(context.Background())
	w := &AnnouncementWatcher{store: store, namespace: namespace, stop: stop}
	go w.poll(ctx, interval)
	return w
}

func (w *AnnouncementWatcher) Latest(ctx context.Context) (int64, error) {
	if v, ok, err := w.read(ctx, "pinned.version"); ok || err != nil {
		return v, err
	}
	v, ok, err := w.read(ctx, "announced.version")
	if !ok && err == nil {
		return consumer.NoAnnouncementAvailable, nil
	}
	return v, err
}

func (w *AnnouncementWatcher) read(ctx context.Context, name string) (int64, bool, error) {
	r, err := w.store.Get(ctx, w.namespace+"/"+name)
	if errors.Is(err, ErrObjectNotFound) {
		return 0, false, nil
	}
	if err != nil {
		return 0, false, err
	}
	defer r.Close()
	text, err := io.ReadAll(r)
	if err != nil {
		return 0, false, err
	}
	v, err := strconv.ParseInt(strings.TrimSpace(string(text)), 10, 64)
	return v, err == nil, err
}

// SubscribeToUpdates is called by consumer.New for a consumer created with
// this watcher.
func (w *AnnouncementWatcher) SubscribeToUpdates(c *consumer.Consumer) {
	w.mu.Lock()
	defer w.mu.Unlock()
	w.consumers = append(w.consumers, c)
}

func (w *AnnouncementWatcher) poll(ctx context.Context, interval time.Duration) {
	ticker := time.NewTicker(interval)
	defer ticker.Stop()
	last := consumer.NoAnnouncementAvailable
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
		}
		v, err := w.Latest(ctx)
		if err != nil || v == last {
			continue // a failed poll is retried at the next tick
		}
		last = v
		w.mu.Lock()
		for _, c := range w.consumers {
			c.TriggerAsyncRefresh(ctx)
		}
		w.mu.Unlock()
	}
}

func (w *AnnouncementWatcher) Close() { w.stop() }

// newObjectStoreProducer and newObjectStoreConsumer are how a service
// creates its producer and consumers over the store.
func newObjectStoreProducer(store ObjectStore, namespace string) (*producer.Producer, error) {
	return producer.New(BlobPublisher{store, namespace},
		producer.WithAnnouncer(Announcer{store, namespace}))
}

func newObjectStoreConsumer(store ObjectStore, namespace, cacheDir string, watcher *AnnouncementWatcher) (*consumer.Consumer, error) {
	retriever := consumer.FilesystemRetriever{
		Root:     cacheDir,                        // blobs already downloaded
		Fallback: BlobRetriever{store, namespace}, // everything else
	}
	return consumer.New(retriever, consumer.WithAnnouncementWatcher(watcher))
}

// memStore is an in-memory ObjectStore for the test.
type memStore struct {
	mu      sync.Mutex
	objects map[string][]byte
}

func (s *memStore) Put(_ context.Context, key string, data io.Reader) error {
	b, err := io.ReadAll(data)
	if err != nil {
		return err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	s.objects[key] = b
	return nil
}

func (s *memStore) Get(_ context.Context, key string) (io.ReadCloser, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	b, ok := s.objects[key]
	if !ok {
		return nil, fmt.Errorf("%s: %w", key, ErrObjectNotFound)
	}
	return io.NopCloser(bytes.NewReader(b)), nil
}

func (s *memStore) List(_ context.Context, prefix string) ([]string, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	var keys []string
	for k := range s.objects {
		if strings.HasPrefix(k, prefix) {
			keys = append(keys, k)
		}
	}
	slices.Sort(keys)
	return keys, nil
}

func (s *memStore) Delete(_ context.Context, key string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	delete(s.objects, key)
	return nil
}

func (s *memStore) delete(key string) { _ = s.Delete(context.Background(), key) }

// waitFor waits until c is at version.
func waitFor(t *testing.T, c *consumer.Consumer, version int64) {
	t.Helper()
	deadline := time.Now().Add(10 * time.Second)
	for c.Version() != version {
		if time.Now().After(deadline) {
			t.Fatalf("consumer at %d, want %d", c.Version(), version)
		}
		time.Sleep(5 * time.Millisecond)
	}
}

// snapshotCounter counts the snapshots a consumer loads.
type snapshotCounter struct {
	consumer.BaseRefreshListener
	mu sync.Mutex
	n  int
}

func (l *snapshotCounter) SnapshotUpdateOccurred(int64, read.Engine) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.n++
}

func (l *snapshotCounter) count() int {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.n
}

func TestObjectStoreInfrastructure(t *testing.T) {
	ctx := context.Background()
	store := &memStore{objects: map[string][]byte{}}
	const namespace = "movies/prod"

	// The producer of newObjectStoreProducer, with a validator that rejects
	// one cycle.
	var reject atomic.Bool
	p, err := producer.New(BlobPublisher{store, namespace},
		producer.WithAnnouncer(Announcer{store, namespace}),
		producer.WithValidator(producer.NamedValidator("test", func(context.Context, *producer.ReadState) error {
			if reject.Load() {
				return errors.New("rejected")
			}
			return nil
		})))
	if err != nil {
		t.Fatal(err)
	}
	v1, err := publishMovies(ctx, p, movies)
	if err != nil {
		t.Fatal(err)
	}
	cacheDir := t.TempDir()
	watcher := NewAnnouncementWatcher(store, namespace, 5*time.Millisecond)
	defer watcher.Close()
	c, err := newObjectStoreConsumer(store, namespace, cacheDir, watcher)
	if err != nil {
		t.Fatal(err)
	}
	snapshots := &snapshotCounter{}
	c.AddRefreshListener(snapshots)
	waitFor(t, c, v1)

	// A cycle that publishes and then fails validation leaves a delta from
	// v1 to a version that is never announced; the consumer must follow the
	// next cycle's delta from v1 instead.
	reject.Store(true)
	if _, err := publishMovies(ctx, p, catalog); err == nil {
		t.Fatal("rejected cycle succeeded")
	}
	reject.Store(false)
	v2, err := publishMovies(ctx, p, updatedMovies)
	if err != nil {
		t.Fatal(err)
	}
	waitFor(t, c, v2)
	// BlobPublisher is a Withdrawer, so the rejected cycle's delta is gone.
	if keys, _ := store.List(ctx, fmt.Sprintf("%s/delta-%d-", namespace, v1)); len(keys) != 1 {
		t.Errorf("deltas from %d: %v, want only the one to %d", v1, keys, v2)
	}
	v3, err := publishMovies(ctx, p, moviesWithActors)
	if err != nil {
		t.Fatal(err)
	}
	waitFor(t, c, v3)

	// Pinning moves consumers back, along reverse deltas.
	if err := store.Put(ctx, namespace+"/pinned.version", strings.NewReader(strconv.FormatInt(v1, 10))); err != nil {
		t.Fatal(err)
	}
	waitFor(t, c, v1)
	store.delete(namespace + "/pinned.version")
	waitFor(t, c, v3)
	if n := snapshots.count(); n != 1 {
		t.Errorf("consumer loaded %d snapshots, want 1 (then deltas only)", n)
	}

	// The local blob store kept what the consumer downloaded.
	for _, name := range []string{
		fmt.Sprintf("snapshot-%d", v1),
		fmt.Sprintf("delta-%d-%d", v1, v2),
		fmt.Sprintf("reversedelta-%d-%d", v3, v2),
	} {
		if _, err := os.Stat(filepath.Join(cacheDir, name)); err != nil {
			t.Error(err)
		}
	}

	// A producer restores from the store through the same adapters.
	restored, err := newObjectStoreProducer(store, namespace)
	if err != nil {
		t.Fatal(err)
	}
	if err := restored.InitializeDataModelFromStructs(Movie{}); err != nil {
		t.Fatal(err)
	}
	if err := restore(ctx, restored, BlobRetriever{store, namespace}, watcher); err != nil {
		t.Fatal(err)
	}
	if restored.LastVersion() != v3 {
		t.Fatalf("restored %d, want %d", restored.LastVersion(), v3)
	}
}
