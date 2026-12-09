package consumer

import (
	"bytes"
	"context"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"sync"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/write"
)

type BlobRetriever interface {
	RetrieveSnapshot(ctx context.Context, version int64) (io.ReadCloser, error)
	RetrieveDelta(ctx context.Context, fromVersion, toVersion int64) (io.ReadCloser, error)
}

type AnnouncementWatcher interface {
	Latest(ctx context.Context) (int64, error)
}

type Consumer struct {
	retriever               BlobRetriever
	watcher                 AnnouncementWatcher
	listeners               []RefreshListener
	transitionListeners     []RefreshTransitionListener
	metrics                 MetricsCollector
	doubleSnapshot          bool
	maxDeltasBeforeSnapshot int
	objectLongevity         bool
	typeFilter              read.Filter
	hasTypeFilter           bool
	refreshSem              chan struct{}
	mu                      sync.RWMutex
	version                 int64
	engine                  read.Engine
	consecutiveDeltas       int
}

type Option func(*Consumer)

type RefreshListener interface {
	BeginRefresh(currentVersion, requestedVersion int64)
	RefreshSuccessful(beforeVersion, afterVersion int64)
	RefreshFailed(currentVersion, requestedVersion int64, err error)
}

type DetailedRefreshListener interface {
	RefreshSuccessfulDetailed(beforeVersion, afterVersion, requestedVersion int64)
}

type RefreshTransitionKind = string

const (
	RefreshTransitionSnapshot RefreshTransitionKind = "snapshot"
	RefreshTransitionDelta    RefreshTransitionKind = "delta"
)

type RefreshTransitionListener interface {
	BlobLoaded(kind RefreshTransitionKind, fromVersion, toVersion int64)
	SnapshotApplied(version int64, engine read.Engine)
	DeltaApplied(fromVersion, toVersion int64, engine read.Engine)
}

type MetricsCollector interface {
	RefreshStarted(currentVersion, requestedVersion int64)
	RefreshSucceeded(beforeVersion, afterVersion int64)
	RefreshFailed(currentVersion, requestedVersion int64)
}

func New(retriever BlobRetriever, opts ...Option) (*Consumer, error) {
	if retriever == nil {
		return nil, fmt.Errorf("blob retriever is required")
	}
	c := &Consumer{
		retriever:               retriever,
		version:                 -1,
		refreshSem:              make(chan struct{}, 1),
		maxDeltasBeforeSnapshot: -1,
	}
	c.refreshSem <- struct{}{}
	for _, opt := range opts {
		opt(c)
	}
	return c, nil
}

func WithAnnouncementWatcher(watcher AnnouncementWatcher) Option {
	return func(c *Consumer) {
		c.watcher = watcher
	}
}

func WithRefreshListener(listener RefreshListener) Option {
	return func(c *Consumer) {
		c.AddRefreshListener(listener)
	}
}

func WithRefreshTransitionListener(listener RefreshTransitionListener) Option {
	return func(c *Consumer) {
		c.AddRefreshTransitionListener(listener)
	}
}

func WithMetricsCollector(metrics MetricsCollector) Option {
	return func(c *Consumer) {
		c.metrics = metrics
	}
}

func WithDoubleSnapshot(enabled bool) Option {
	return func(c *Consumer) {
		c.doubleSnapshot = enabled
	}
}

func WithMaxDeltasBeforeSnapshot(maxDeltas int) Option {
	return func(c *Consumer) {
		c.maxDeltasBeforeSnapshot = maxDeltas
	}
}

func WithObjectLongevity(enabled bool) Option {
	return func(c *Consumer) {
		c.objectLongevity = enabled
	}
}

func WithTypeFilter(filter read.Filter) Option {
	return func(c *Consumer) {
		c.typeFilter = filter
		c.hasTypeFilter = true
	}
}

// AddRefreshListener registers a refresh listener.
func (c *Consumer) AddRefreshListener(listener RefreshListener) {
	if listener == nil {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.listeners = append(c.listeners, listener)
}

// RemoveRefreshListener unregisters a refresh listener.
func (c *Consumer) RemoveRefreshListener(listener RefreshListener) {
	if listener == nil {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	next := c.listeners[:0]
	for _, existing := range c.listeners {
		if interfaceValuesEqual(existing, listener) {
			continue
		}
		next = append(next, existing)
	}
	c.listeners = next
}

// AddRefreshTransitionListener registers a transition listener.
func (c *Consumer) AddRefreshTransitionListener(listener interface {
	BlobLoaded(kind string, fromVersion, toVersion int64)
	SnapshotApplied(version int64, engine read.Engine)
	DeltaApplied(fromVersion, toVersion int64, engine read.Engine)
}) {
	if listener == nil {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.transitionListeners = append(c.transitionListeners, listener)
}

// RemoveRefreshTransitionListener unregisters a transition listener.
func (c *Consumer) RemoveRefreshTransitionListener(listener interface {
	BlobLoaded(kind string, fromVersion, toVersion int64)
	SnapshotApplied(version int64, engine read.Engine)
	DeltaApplied(fromVersion, toVersion int64, engine read.Engine)
}) {
	if listener == nil {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	next := c.transitionListeners[:0]
	for _, existing := range c.transitionListeners {
		if interfaceValuesEqual(existing, listener) {
			continue
		}
		next = append(next, existing)
	}
	c.transitionListeners = next
}

func interfaceValuesEqual(a, b any) (equal bool) {
	defer func() {
		if recover() != nil {
			equal = false
		}
	}()
	return a == b
}

func (c *Consumer) Refresh(ctx context.Context) error {
	if c.watcher == nil {
		return fmt.Errorf("announcement watcher is required for Refresh")
	}
	version, err := c.watcher.Latest(ctx)
	if err != nil {
		return err
	}
	return c.RefreshTo(ctx, version)
}

func (c *Consumer) RefreshTo(ctx context.Context, version int64) error {
	if err := c.acquireRefreshLock(ctx); err != nil {
		return err
	}
	defer c.releaseRefreshLock()

	c.mu.RLock()
	currentVersion := c.version
	currentEngine := c.engine
	currentDeltas := c.consecutiveDeltas
	c.mu.RUnlock()
	c.notifyBegin(currentVersion, version)
	if currentVersion == version {
		c.notifySuccess(currentVersion, version, version)
		return nil
	}
	var deltaErr error

	allowDelta := !c.doubleSnapshot && !c.hasTypeFilter && currentVersion >= 0 && currentVersion != version
	if allowDelta && c.maxDeltasBeforeSnapshot >= 0 && currentDeltas >= c.maxDeltasBeforeSnapshot {
		allowDelta = false
	}
	if allowDelta {
		blob, err := c.retriever.RetrieveDelta(ctx, currentVersion, version)
		if err == nil {
			defer blob.Close()
			c.notifyBlobLoaded(RefreshTransitionDelta, currentVersion, version)
			nextEngine := currentEngine
			if c.objectLongevity {
				nextEngine, err = cloneReadEngine(currentEngine)
				if err != nil {
					deltaErr = err
				}
			}
			if deltaErr == nil {
				if err := nextEngine.ApplyDelta(blob); err != nil {
					deltaErr = err
				}
				if deltaErr == nil {
					c.mu.Lock()
					c.version = version
					c.engine = nextEngine
					c.consecutiveDeltas = currentDeltas + 1
					c.mu.Unlock()
					c.notifyDeltaApplied(currentVersion, version, nextEngine)
					c.notifySuccess(currentVersion, version, version)
					return nil
				}
			}
		} else {
			deltaErr = err
		}
	}

	blob, err := c.retriever.RetrieveSnapshot(ctx, version)
	if err != nil {
		if deltaErr != nil {
			err = fmt.Errorf("delta transition failed (%v), snapshot fallback failed: %w", deltaErr, err)
		}
		c.notifyFailed(currentVersion, version, err)
		return err
	}
	defer blob.Close()
	c.notifyBlobLoaded(RefreshTransitionSnapshot, currentVersion, version)

	var engine read.Engine
	if c.hasTypeFilter {
		engine, err = read.ReadSnapshotWithFilter(blob, c.typeFilter)
	} else {
		engine, err = read.ReadSnapshot(blob)
	}
	if err != nil {
		if deltaErr != nil {
			err = fmt.Errorf("delta transition failed (%v), snapshot fallback read failed: %w", deltaErr, err)
		}
		c.notifyFailed(currentVersion, version, err)
		return err
	}

	c.mu.Lock()
	c.version = version
	c.engine = engine
	c.consecutiveDeltas = 0
	c.mu.Unlock()
	c.notifySnapshotApplied(version, engine)
	c.notifySuccess(currentVersion, version, version)
	return nil
}

func (c *Consumer) acquireRefreshLock(ctx context.Context) error {
	select {
	case <-ctx.Done():
		return ctx.Err()
	case <-c.refreshSem:
		return nil
	}
}

func (c *Consumer) releaseRefreshLock() {
	c.refreshSem <- struct{}{}
}

func (c *Consumer) TriggerAsyncRefresh(ctx context.Context) <-chan error {
	ch := make(chan error, 1)
	go func() {
		ch <- c.Refresh(ctx)
		close(ch)
	}()
	return ch
}

func (c *Consumer) Version() int64 {
	c.mu.RLock()
	defer c.mu.RUnlock()
	return c.version
}

func (c *Consumer) Engine() read.Engine {
	c.mu.RLock()
	defer c.mu.RUnlock()
	return c.engine
}

type StaticAnnouncementWatcher struct {
	Version int64
}

func (w StaticAnnouncementWatcher) Latest(context.Context) (int64, error) {
	return w.Version, nil
}

type FilesystemRetriever struct {
	Root string
}

func (r FilesystemRetriever) RetrieveSnapshot(ctx context.Context, version int64) (io.ReadCloser, error) {
	return openContext(ctx, filepath.Join(r.Root, fmt.Sprintf("snapshot-%d.bin", version)))
}

func (r FilesystemRetriever) RetrieveDelta(ctx context.Context, fromVersion, toVersion int64) (io.ReadCloser, error) {
	return openContext(ctx, filepath.Join(r.Root, fmt.Sprintf("delta-%d-%d.bin", fromVersion, toVersion)))
}

func openContext(ctx context.Context, path string) (io.ReadCloser, error) {
	select {
	case <-ctx.Done():
		return nil, ctx.Err()
	default:
	}
	return os.Open(path)
}

func cloneReadEngine(engine read.Engine) (read.Engine, error) {
	restored, err := write.RestoreFromRead(engine)
	if err != nil {
		return read.Engine{}, fmt.Errorf("restore read engine: %w", err)
	}
	var snapshot bytes.Buffer
	if err := restored.WriteSnapshot(&snapshot); err != nil {
		return read.Engine{}, fmt.Errorf("write restored snapshot: %w", err)
	}
	cloned, err := read.ReadSnapshot(bytes.NewReader(snapshot.Bytes()))
	if err != nil {
		return read.Engine{}, fmt.Errorf("read restored snapshot: %w", err)
	}
	return cloned, nil
}

func (c *Consumer) notifyBegin(currentVersion, requestedVersion int64) {
	c.mu.RLock()
	metrics := c.metrics
	listeners := append([]RefreshListener(nil), c.listeners...)
	c.mu.RUnlock()
	if metrics != nil {
		metrics.RefreshStarted(currentVersion, requestedVersion)
	}
	for _, listener := range listeners {
		listener.BeginRefresh(currentVersion, requestedVersion)
	}
}

func (c *Consumer) notifySuccess(beforeVersion, afterVersion, requestedVersion int64) {
	c.mu.RLock()
	metrics := c.metrics
	listeners := append([]RefreshListener(nil), c.listeners...)
	c.mu.RUnlock()
	if metrics != nil {
		metrics.RefreshSucceeded(beforeVersion, afterVersion)
	}
	for _, listener := range listeners {
		listener.RefreshSuccessful(beforeVersion, afterVersion)
		detailed, ok := listener.(DetailedRefreshListener)
		if ok {
			detailed.RefreshSuccessfulDetailed(beforeVersion, afterVersion, requestedVersion)
		}
	}
}

func (c *Consumer) notifyBlobLoaded(kind RefreshTransitionKind, fromVersion, toVersion int64) {
	c.mu.RLock()
	listeners := append([]RefreshTransitionListener(nil), c.transitionListeners...)
	c.mu.RUnlock()
	for _, listener := range listeners {
		listener.BlobLoaded(kind, fromVersion, toVersion)
	}
}

func (c *Consumer) notifySnapshotApplied(version int64, engine read.Engine) {
	c.mu.RLock()
	listeners := append([]RefreshTransitionListener(nil), c.transitionListeners...)
	c.mu.RUnlock()
	for _, listener := range listeners {
		listener.SnapshotApplied(version, engine)
	}
}

func (c *Consumer) notifyDeltaApplied(fromVersion, toVersion int64, engine read.Engine) {
	c.mu.RLock()
	listeners := append([]RefreshTransitionListener(nil), c.transitionListeners...)
	c.mu.RUnlock()
	for _, listener := range listeners {
		listener.DeltaApplied(fromVersion, toVersion, engine)
	}
}

func (c *Consumer) notifyFailed(currentVersion, requestedVersion int64, err error) {
	c.mu.RLock()
	metrics := c.metrics
	listeners := append([]RefreshListener(nil), c.listeners...)
	c.mu.RUnlock()
	if metrics != nil {
		metrics.RefreshFailed(currentVersion, requestedVersion)
	}
	for _, listener := range listeners {
		listener.RefreshFailed(currentVersion, requestedVersion, err)
	}
}
