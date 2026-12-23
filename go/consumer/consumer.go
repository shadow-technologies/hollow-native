// SPDX-License-Identifier: Apache-2.0

package consumer

import (
	"context"
	"errors"
	"fmt"
	"io"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/shadow-technologies/hollow-native/go/blob"
	hollowenc "github.com/shadow-technologies/hollow-native/go/internal/encoding"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// HeaderTagSchemaHash is the header tag in which a producer records the
// hash of its schemas, which DoubleSnapshotOnSchemaChange compares.
const HeaderTagSchemaHash = "hollow.schema.hash"

var (
	// ErrNoUpdatePlan is returned when neither the requested version nor
	// any earlier version can be reached from the blob store.
	ErrNoUpdatePlan = errors.New("no update plan")
	// ErrKnownFailedTransition is returned, while double snapshots are
	// allowed, for a plan that includes a transition that failed before.
	// Consumer.ClearFailedTransitions lets it be tried again.
	ErrKnownFailedTransition = errors.New("update plan contains a transition that failed before")
)

// VersionInfo is a version to refresh to, with what its announcement
// said about it: Java's HollowConsumer.VersionInfo.
type VersionInfo struct {
	// Version is the version to refresh to.
	Version int64
	// Metadata is the announcement's metadata, nil if it had none.
	Metadata map[string]string
	// Announced reports that the version came from an announcement.
	Announced bool
}

// DoubleSnapshotConfig governs when a consumer replaces its state with a
// snapshot instead of following deltas: Java's DoubleSnapshotConfig.
type DoubleSnapshotConfig struct {
	// AllowDoubleSnapshot lets a consumer that already holds a state load a
	// snapshot, when no deltas lead to the requested version, when they
	// would take more than MaxDeltasBeforeDoubleSnapshot transitions, and
	// after a failed refresh.
	AllowDoubleSnapshot bool
	// MaxDeltasBeforeDoubleSnapshot caps the deltas of one update plan from
	// an existing state.
	MaxDeltasBeforeDoubleSnapshot int
	// DoubleSnapshotOnSchemaChange loads a snapshot when the announced
	// version's schema hash (VersionInfo.Metadata[HeaderTagSchemaHash])
	// differs from the current state's.
	DoubleSnapshotOnSchemaChange bool
}

// DefaultDoubleSnapshotConfig is Java's default: double snapshots allowed,
// at most 32 deltas per refresh.
var DefaultDoubleSnapshotConfig = DoubleSnapshotConfig{AllowDoubleSnapshot: true, MaxDeltasBeforeDoubleSnapshot: 32}

// Consumer keeps a read state in step with a Hollow blob store: Java's
// HollowConsumer.
//
// Reads never wait: Engine returns the current state without locking, and
// an engine once returned stays valid and unchanged however the consumer
// moves on (a delta builds new states for the types it changes and shares
// the rest). Refreshes are serialised; each applies its update plan one
// transition at a time and publishes every state it reaches.
type Consumer struct {
	retriever      BlobRetriever
	watcher        AnnouncementWatcher
	doubleSnapshot DoubleSnapshotConfig
	filter         *read.Filter
	heldConfig     HeldVersionsConfig

	state atomic.Pointer[holder]

	// refreshSem serialises refreshes; lineages changes only while it is
	// held.
	refreshSem          chan struct{}
	lineages            uint64
	forceDoubleSnapshot atomic.Bool

	failed failedTransitions
	holds  heldVersions

	mu                  sync.Mutex // guards the listener registrations
	listeners           []RefreshListener
	transitionListeners []RefreshTransitionListener

	compressor blob.Compressor

	metricsMu sync.Mutex
	collector MetricsCollector
	metrics   Metrics

	initialLoad     chan struct{}
	initialLoadOnce sync.Once
}

// holder is one published state: a version and its engine.
type holder struct {
	version int64
	engine  read.Engine
	// lineage identifies the snapshot the state descends from: ordinals
	// are comparable only between states of one lineage.
	lineage uint64
	// position counts the deltas applied since that snapshot.
	position int64
}

// Option configures a Consumer.
type Option func(*Consumer)

// New returns a consumer that reads blobs through retriever, configured by
// opts. The consumer holds no state until its first refresh: [Consumer.Refresh]
// or [Consumer.RefreshTo], or an announcement when the announcement watcher
// pushes them ([AnnouncementSubscriber]). New returns an error for a nil
// retriever or a negative MaxDeltasBeforeDoubleSnapshot.
func New(retriever BlobRetriever, opts ...Option) (*Consumer, error) {
	if retriever == nil {
		return nil, errors.New("consumer: a blob retriever is required")
	}
	c := &Consumer{
		retriever:      retriever,
		doubleSnapshot: DefaultDoubleSnapshotConfig,
		heldConfig:     DefaultHeldVersionsConfig,
		refreshSem:     make(chan struct{}, 1),
		initialLoad:    make(chan struct{}),
	}
	for _, opt := range opts {
		opt(c)
	}
	if c.doubleSnapshot.MaxDeltasBeforeDoubleSnapshot < 0 {
		return nil, fmt.Errorf("consumer: MaxDeltasBeforeDoubleSnapshot %d is negative", c.doubleSnapshot.MaxDeltasBeforeDoubleSnapshot)
	}
	c.holds.init(c)
	if s, ok := c.watcher.(AnnouncementSubscriber); ok {
		s.SubscribeToUpdates(c)
	}
	return c, nil
}

// WithAnnouncementWatcher makes Refresh move to the watcher's latest
// version. A watcher that implements AnnouncementSubscriber is subscribed,
// so that it can refresh the consumer when a version is announced.
func WithAnnouncementWatcher(watcher AnnouncementWatcher) Option {
	return func(c *Consumer) { c.watcher = watcher }
}

// WithRefreshListener registers a refresh listener.
func WithRefreshListener(listener RefreshListener) Option {
	return func(c *Consumer) { c.AddRefreshListener(listener) }
}

// WithRefreshTransitionListener registers a transition listener.
func WithRefreshTransitionListener(listener RefreshTransitionListener) Option {
	return func(c *Consumer) { c.AddRefreshTransitionListener(listener) }
}

// WithBlobCompressor decompresses every blob with compressor, the one the
// producer compressed them with (producer.WithBlobCompressor). Retrievers
// return blobs as stored; a local blob store (FilesystemRetriever with a
// Fallback) keeps them compressed.
func WithBlobCompressor(compressor blob.Compressor) Option {
	return func(c *Consumer) { c.compressor = compressor }
}

// openBlob opens a blob's data, decompressed.
func (c *Consumer) openBlob(ctx context.Context, b Blob) (io.ReadCloser, error) {
	rc, err := openBlob(ctx, c.retriever, b)
	if err != nil || c.compressor == nil {
		return rc, err
	}
	d, err := c.compressor.Decompress(rc)
	if err != nil {
		_ = rc.Close()
		return nil, fmt.Errorf("retrieve %s: decompress: %w", b, err)
	}
	return decompressed{d, rc}, nil
}

// decompressed closes the decompressor and the blob it reads.
type decompressed struct {
	io.ReadCloser
	blob io.Closer
}

func (d decompressed) Close() error {
	err := d.ReadCloser.Close()
	if cerr := d.blob.Close(); err == nil {
		err = cerr
	}
	return err
}

// WithMetricsCollector passes the consumer's Metrics to collector after
// every refresh that succeeds or fails.
func WithMetricsCollector(collector MetricsCollector) Option {
	return func(c *Consumer) { c.collector = collector }
}

// Metrics returns the consumer's running metrics.
func (c *Consumer) Metrics() Metrics {
	c.metricsMu.Lock()
	defer c.metricsMu.Unlock()
	m := c.metrics
	m.CurrentVersion = c.Version()
	return m
}

// updateMetrics records a refresh's outcome and passes the metrics on.
func (c *Consumer) updateMetrics(succeeded bool) {
	c.metricsMu.Lock()
	if succeeded {
		c.metrics.RefreshesSucceeded++
		c.metrics.LastRefreshSuccess = time.Now()
	} else {
		c.metrics.RefreshesFailed++
	}
	c.metrics.CurrentVersion = c.Version()
	var total int64
	for _, t := range c.Engine().Types {
		total += int64(t.PopulatedOrdinals().Len())
	}
	c.metrics.TotalPopulatedOrdinals = total
	m := c.metrics
	c.metricsMu.Unlock()
	if c.collector != nil {
		c.collector.Collect(m)
	}
}

// WithDoubleSnapshotConfig sets when the consumer loads a snapshot instead
// of following deltas, in place of [DefaultDoubleSnapshotConfig]. New fails
// for a negative MaxDeltasBeforeDoubleSnapshot.
func WithDoubleSnapshotConfig(config DoubleSnapshotConfig) Option {
	return func(c *Consumer) { c.doubleSnapshot = config }
}

// WithTypeFilter loads only the types and fields filter includes, from
// snapshots and deltas alike.
func WithTypeFilter(filter read.Filter) Option {
	return func(c *Consumer) { c.filter = &filter }
}

// WithHeldVersionsConfig configures version holds (see HoldVersion).
func WithHeldVersionsConfig(config HeldVersionsConfig) Option {
	return func(c *Consumer) { c.heldConfig = config }
}

// Version returns the current version, or VersionNone before the first
// load.
func (c *Consumer) Version() int64 {
	if h := c.state.Load(); h != nil {
		return h.version
	}
	return VersionNone
}

// Engine returns the current state, or an empty engine (with no types)
// before the first refresh. It does not lock, and the returned engine stays
// valid and unchanged after later refreshes. Call it once per unit of work,
// such as a request, to read one consistent version throughout.
func (c *Consumer) Engine() read.Engine {
	if h := c.state.Load(); h != nil {
		return h.engine
	}
	return read.Engine{}
}

// InitialLoad closes on the first successful refresh, before the success
// listeners and metrics collector run.
func (c *Consumer) InitialLoad() <-chan struct{} { return c.initialLoad }

// Refresh moves to the announcement watcher's latest version or, without a
// watcher, to the latest version the blob store reaches. If the watcher
// reports NoAnnouncementAvailable, a loaded consumer keeps its current
// state. It is Java's triggerRefresh.
func (c *Consumer) Refresh(ctx context.Context) error {
	// Read the announcement under the refresh lock, like Java's
	// triggerRefresh. Otherwise a slow lookup can apply an old announcement
	// after another refresh has already applied the new one.
	if err := c.lock(ctx); err != nil {
		return err
	}
	defer c.unlock()
	info := VersionInfo{Version: VersionLatest}
	if c.watcher != nil {
		var err error
		if info, err = latestVersionInfo(ctx, c.watcher); err != nil {
			return fmt.Errorf("consumer: read latest announced version: %w", err)
		}
		if info.Version == NoAnnouncementAvailable && c.Version() != VersionNone {
			// A missing announcement gives us no target to roll back to.
			return nil
		}
	}
	return c.updateTo(ctx, info, false)
}

// RefreshTo moves to version: exactly, or to the nearest version below it
// that the blob store reaches. It is Java's triggerRefreshTo.
//
// A refresh never moves to, or through, a version above the requested one.
// When the blob store does not lead to the requested version itself, the
// refresh succeeds (returns nil) at the nearest version below it that it
// does reach; this is the one case in which a nil error does not mean the
// requested version was reached, and the caller detects it by comparing
// Version with the requested version. With double snapshots disallowed,
// "reaches" means through deltas from the current version, so the
// consumer can also stay where it is. When several deltas start at the
// same version (a cycle that failed validation leaves one, see
// ChooseDelta), the retriever chooses the one that leads to the requested
// version. If the newest eligible snapshot has no path to a specific
// requested version, the planner tries up to 32 earlier snapshots and
// keeps the plan that gets closest. A refresh to VersionLatest uses the
// newest snapshot without searching earlier ones.
//
// RefreshTo returns an error wrapping [ErrNoUpdatePlan] when neither the
// version nor any version below it can be reached, one wrapping
// [ErrKnownFailedTransition] for a plan through a transition that failed
// before, ctx's error, or the error of a blob that failed to load or apply.
// A refresh that fails leaves the consumer at the last version it reached,
// which may be one along the way. Refreshes run one at a time: a call
// waits for a refresh in progress, or until ctx is done.
func (c *Consumer) RefreshTo(ctx context.Context, version int64) error {
	return c.RefreshToVersion(ctx, VersionInfo{Version: version})
}

// RefreshToVersion is RefreshTo with the announcement's information.
func (c *Consumer) RefreshToVersion(ctx context.Context, info VersionInfo) error {
	if err := c.lock(ctx); err != nil {
		return err
	}
	defer c.unlock()
	return c.updateTo(ctx, info, false)
}

// TriggerAsyncRefresh refreshes on another goroutine; the channel yields
// the outcome.
func (c *Consumer) TriggerAsyncRefresh(ctx context.Context) <-chan error {
	return c.TriggerAsyncRefreshWithDelay(ctx, 0)
}

// TriggerAsyncRefreshWithDelay refreshes on another goroutine after delay,
// unless ctx is done first.
func (c *Consumer) TriggerAsyncRefreshWithDelay(ctx context.Context, delay time.Duration) <-chan error {
	ch := make(chan error, 1)
	go func() {
		defer close(ch)
		if delay > 0 {
			t := time.NewTimer(delay)
			select {
			case <-ctx.Done():
				t.Stop()
				ch <- ctx.Err()
				return
			case <-t.C:
			}
		}
		ch <- c.Refresh(ctx)
	}()
	return ch
}

// ForceDoubleSnapshotNextUpdate makes the next refresh load a snapshot,
// if double snapshots are allowed.
func (c *Consumer) ForceDoubleSnapshotNextUpdate() {
	c.forceDoubleSnapshot.Store(true)
}

// NumFailedSnapshotTransitions returns how many snapshots failed to load.
func (c *Consumer) NumFailedSnapshotTransitions() int { return c.failed.counts().snapshots }

// NumFailedDeltaTransitions returns how many deltas failed to apply.
func (c *Consumer) NumFailedDeltaTransitions() int { return c.failed.counts().deltas }

// ClearFailedTransitions forgets failed transitions, so that plans
// including them are tried again.
func (c *Consumer) ClearFailedTransitions() { c.failed.clear() }

// AddRefreshListener registers a refresh listener; adding one twice has no
// effect. It takes effect at the next refresh.
func (c *Consumer) AddRefreshListener(listener RefreshListener) {
	if listener == nil || c.hasListener(listener) {
		return
	}
	// Called without the lock, so that it may register listeners itself.
	if r, ok := listener.(RefreshRegistrationListener); ok {
		r.OnBeforeAddition(c)
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if !slices.ContainsFunc(c.listeners, func(l RefreshListener) bool { return sameListener(l, listener) }) {
		c.listeners = append(slices.Clip(c.listeners), listener)
	}
}

func (c *Consumer) hasListener(listener RefreshListener) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	return slices.ContainsFunc(c.listeners, func(l RefreshListener) bool { return sameListener(l, listener) })
}

// RemoveRefreshListener unregisters a refresh listener.
func (c *Consumer) RemoveRefreshListener(listener RefreshListener) {
	if listener == nil {
		return
	}
	c.mu.Lock()
	i := slices.IndexFunc(c.listeners, func(l RefreshListener) bool { return sameListener(l, listener) })
	if i >= 0 {
		c.listeners = slices.Delete(slices.Clone(c.listeners), i, i+1)
	}
	c.mu.Unlock()
	if r, ok := listener.(RefreshRegistrationListener); ok && i >= 0 {
		r.OnAfterRemoval(c)
	}
}

// AddRefreshTransitionListener registers a transition listener. It takes
// effect at the next refresh.
func (c *Consumer) AddRefreshTransitionListener(listener RefreshTransitionListener) {
	if listener == nil {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.transitionListeners = append(slices.Clip(c.transitionListeners), listener)
}

// RemoveRefreshTransitionListener unregisters a transition listener.
func (c *Consumer) RemoveRefreshTransitionListener(listener RefreshTransitionListener) {
	if listener == nil {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.transitionListeners = slices.DeleteFunc(slices.Clone(c.transitionListeners), func(l RefreshTransitionListener) bool {
		return sameListener(l, listener)
	})
}

// sameListener compares two listeners, treating incomparable dynamic
// types as different.
func sameListener(a, b any) (equal bool) {
	defer func() {
		if recover() != nil {
			equal = false
		}
	}()
	return a == b
}

func (c *Consumer) snapshotListeners() listeners {
	c.mu.Lock()
	defer c.mu.Unlock()
	return listeners{refresh: c.listeners, transition: c.transitionListeners}
}

func (c *Consumer) lock(ctx context.Context) error {
	select {
	case <-ctx.Done():
		return ctx.Err()
	case c.refreshSem <- struct{}{}:
		return nil
	}
}

func (c *Consumer) unlock() { <-c.refreshSem }

// updateTo is Java's HollowClientUpdater.updateTo; the caller holds the
// refresh lock. A hold request is a refresh made by HoldVersion.
//
// While a version hold is open, any other refresh is a background refresh:
// it never loads a snapshot (it leaves one to the next hold, as a forced
// double snapshot) and, at the lead limit, does nothing.
func (c *Consumer) updateTo(ctx context.Context, info VersionInfo, holdRequest bool) error {
	cur := c.state.Load()
	requested := info.Version
	if requested == c.Version() {
		if requested == VersionNone && cur == nil {
			// Nothing announced yet: start from the empty state.
			c.lineages++
			c.publish(&holder{version: VersionNone, lineage: c.lineages})
			c.forceDoubleSnapshot.Store(true)
		}
		return nil
	}
	background := !holdRequest && c.holds.hasOpenHolds()
	if background && c.holds.atLeadLimit() {
		return nil
	}

	ls := c.snapshotListeners()
	ls.versionDetected(info)
	before := c.Version()
	allowSnapshot := !background && c.doubleSnapshot.AllowDoubleSnapshot
	ls.refreshStarted(before, requested)

	applying := false
	fail := func(err error) error {
		if (!background || applying) && !isContextError(err) {
			c.forceDoubleSnapshot.Store(true)
		}
		ls.refreshFailed(before, c.Version(), requested, err)
		c.updateMetrics(false)
		return err
	}

	p := planner{r: c.retriever, maxDeltas: c.doubleSnapshot.MaxDeltasBeforeDoubleSnapshot}
	var (
		plan UpdatePlan
		err  error
	)
	if c.shouldCreateSnapshotPlan(cur, info) {
		plan, err = p.planInitializing(ctx, requested)
	} else {
		plan, err = p.plan(ctx, cur.version, requested, allowSnapshot)
	}
	if err != nil {
		return fail(fmt.Errorf("consumer: plan update to version %d: %w", requested, err))
	}
	ls.transitionsPlanned(before, requested, plan)

	if plan.Destination() == VersionNone && requested != VersionLatest {
		if holdRequest && before != VersionNone {
			// Nothing gets closer, as when the state already stopped below
			// the version: HoldVersion reports it unreachable.
			return nil
		}
		remains := ""
		if before != VersionNone {
			remains = fmt.Sprintf("; the consumer remains at version %d", before)
		}
		return fail(fmt.Errorf("consumer: %w for version %d: that version or any qualifying previous versions could not be retrieved%s", ErrNoUpdatePlan, requested, remains))
	}
	if len(plan) == 0 && requested == VersionLatest {
		return fail(fmt.Errorf("consumer: %w: no versions could be retrieved", ErrNoUpdatePlan))
	}
	if plan.destinationFrom(requested) == c.Version() {
		return nil
	}

	if plan.IsSnapshotPlan() {
		switch {
		// Java keeps an empty-state consumer empty here when double
		// snapshots are disallowed; its first snapshot is no double one.
		case cur == nil || cur.version == VersionNone || allowSnapshot:
			if err := c.applySnapshotPlan(ctx, plan, &ls); err != nil {
				return fail(err)
			}
			c.forceDoubleSnapshot.Store(false)
		case background:
			c.forceDoubleSnapshot.Store(true)
			return fail(fmt.Errorf("consumer: refresh to version %d needs a double snapshot, which, while a version hold is open, the next version hold takes", requested))
		}
	} else {
		applying = true
		if err := c.applyDeltaPlan(ctx, plan, &ls); err != nil {
			return fail(err)
		}
	}

	// A callback can panic after publication. A retry at this version
	// would be a no-op, so signal readiness before invoking callbacks.
	c.initialLoadOnce.Do(func() { close(c.initialLoad) })
	ls.refreshSuccessful(before, c.Version(), requested)
	c.updateMetrics(true)
	return nil
}

// shouldCreateSnapshotPlan is Java's: from no state, after a failure (when
// double snapshots are allowed), and on an announced schema change.
func (c *Consumer) shouldCreateSnapshotPlan(cur *holder, info VersionInfo) bool {
	if cur == nil || cur.version == VersionNone || (c.forceDoubleSnapshot.Load() && c.doubleSnapshot.AllowDoubleSnapshot) {
		return true
	}
	if !c.doubleSnapshot.DoubleSnapshotOnSchemaChange || !c.doubleSnapshot.AllowDoubleSnapshot {
		return false
	}
	incoming, ok := info.Metadata[HeaderTagSchemaHash]
	if !ok {
		return false
	}
	// A filtered consumer holds only some of the producer's schemas, which
	// never hash to the announced value: compare with the producer's hash
	// recorded in the header of the last blob applied instead.
	var current string
	if c.filter != nil {
		current = cur.engine.Header.HeaderTags[HeaderTagSchemaHash]
	}
	if current == "" {
		current = schemaHash(cur.engine)
	}
	return current != incoming
}

// schemaHash is Java's HollowSchemaHash of the engine's schemas.
func schemaHash(engine read.Engine) string {
	schemas := make([]schema.Schema, len(engine.Types))
	for i, t := range engine.Types {
		schemas[i] = t.Schema
	}
	slices.SortFunc(schemas, func(a, b schema.Schema) int { return strings.Compare(a.Name, b.Name) })
	var sb strings.Builder
	for _, s := range schemas {
		sb.WriteString(s.String())
	}
	return strconv.Itoa(int(hollowenc.HashString(sb.String())))
}

func (c *Consumer) publish(h *holder) { c.state.Store(h) }

// applySnapshotPlan loads the plan's snapshot into a new state, publishes
// it, and applies the deltas after it. On failure the state the consumer
// had before is restored.
func (c *Consumer) applySnapshotPlan(ctx context.Context, plan UpdatePlan, ls *listeners) error {
	if c.doubleSnapshot.AllowDoubleSnapshot && c.failed.anyFailed(plan) {
		return fmt.Errorf("consumer: %w: %s", ErrKnownFailedTransition, plan)
	}
	old := c.state.Load()
	snap := plan[0]
	engine, err := c.loadSnapshot(ctx, snap)
	if err != nil {
		c.failed.mark(snap, err)
		return err
	}
	c.lineages++
	h := &holder{version: snap.ToVersion, engine: engine, lineage: c.lineages}
	ls.blobLoaded(snap)
	c.publish(h)
	oldLineage := c.holds.swapLineage(nil)
	ls.snapshotApplied(h.version, h.engine)
	for _, d := range plan[1:] {
		if h, err = c.applyDelta(ctx, h, d, ls, true); err != nil {
			c.publish(old)
			c.holds.swapLineage(oldLineage)
			return err
		}
	}
	ls.snapshotUpdateOccurred(h.version, h.engine)
	return nil
}

func (c *Consumer) applyDeltaPlan(ctx context.Context, plan UpdatePlan, ls *listeners) error {
	if c.doubleSnapshot.AllowDoubleSnapshot && c.failed.anyFailed(plan) {
		return fmt.Errorf("consumer: %w: %s", ErrKnownFailedTransition, plan)
	}
	h := c.state.Load()
	for _, d := range plan {
		var err error
		if h, err = c.applyDelta(ctx, h, d, ls, false); err != nil {
			return err
		}
	}
	return nil
}

func (c *Consumer) loadSnapshot(ctx context.Context, snap Blob) (read.Engine, error) {
	rc, err := c.openBlob(ctx, snap)
	if err != nil {
		return read.Engine{}, fmt.Errorf("consumer: %w", err)
	}
	defer rc.Close()
	var engine read.Engine
	if c.filter != nil {
		engine, err = read.ReadSnapshotWithFilter(rc, *c.filter)
	} else {
		engine, err = read.ReadSnapshot(rc)
	}
	if err != nil {
		return read.Engine{}, fmt.Errorf("consumer: load %s: %w", snap, err)
	}
	return engine, nil
}

// applyDelta applies d to a copy of h and publishes the result. h itself,
// and every engine taken from it, is left unchanged.
func (c *Consumer) applyDelta(ctx context.Context, h *holder, d Blob, ls *listeners, inSnapshotPlan bool) (*holder, error) {
	rc, err := c.openBlob(ctx, d)
	if err != nil {
		c.failed.mark(d, err)
		return h, fmt.Errorf("consumer: %w", err)
	}
	next := *h
	err = next.engine.ApplyDelta(rc)
	_ = rc.Close()
	if err != nil {
		c.failed.mark(d, err)
		return h, fmt.Errorf("consumer: apply %s: %w", d, err)
	}
	next.version = d.ToVersion
	next.position++
	c.publish(&next)
	c.holds.deltaApplied(h, &next)
	ls.blobLoaded(d)
	ls.deltaApplied(d, next.engine, inSnapshotPlan)
	return &next, nil
}

func isContextError(err error) bool {
	return errors.Is(err, context.Canceled) || errors.Is(err, context.DeadlineExceeded)
}

// failedTransitions is Java's FailedTransitionTracker.
type failedTransitions struct {
	mu        sync.Mutex
	snapshots map[int64]struct{}
	deltas    map[[2]int64]struct{}
}

type failedCounts struct{ snapshots, deltas int }

func (f *failedTransitions) mark(b Blob, err error) {
	if isContextError(err) {
		return // the caller gave up; the blob did not fail
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	if b.IsSnapshot() {
		if f.snapshots == nil {
			f.snapshots = make(map[int64]struct{})
		}
		f.snapshots[b.ToVersion] = struct{}{}
		return
	}
	if f.deltas == nil {
		f.deltas = make(map[[2]int64]struct{})
	}
	f.deltas[[2]int64{b.FromVersion, b.ToVersion}] = struct{}{}
}

func (f *failedTransitions) anyFailed(plan UpdatePlan) bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	for _, b := range plan {
		var failed bool
		if b.IsSnapshot() {
			_, failed = f.snapshots[b.ToVersion]
		} else {
			_, failed = f.deltas[[2]int64{b.FromVersion, b.ToVersion}]
		}
		if failed {
			return true
		}
	}
	return false
}

func (f *failedTransitions) counts() failedCounts {
	f.mu.Lock()
	defer f.mu.Unlock()
	return failedCounts{len(f.snapshots), len(f.deltas)}
}

func (f *failedTransitions) clear() {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.snapshots, f.deltas = nil, nil
}
