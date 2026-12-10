// SPDX-License-Identifier: Apache-2.0

package consumer

import (
	"context"
	"sync"
	"time"

	"github.com/shadow-technologies/hollow-native/go/blob"
)

// NoAnnouncementAvailable is what an AnnouncementWatcher reports before
// anything is announced. Refreshing to it initialises a consumer to the
// empty state.
const NoAnnouncementAvailable = VersionNone

// AnnouncementWatcher reports the latest announced version: Java's
// HollowConsumer.AnnouncementWatcher.
type AnnouncementWatcher interface {
	// Latest returns the latest announced version, or
	// NoAnnouncementAvailable.
	Latest(ctx context.Context) (int64, error)
}

// VersionInfoWatcher is an AnnouncementWatcher that also reports the
// announcement's metadata, which DoubleSnapshotOnSchemaChange reads.
type VersionInfoWatcher interface {
	// LatestVersionInfo returns the latest announced version with its
	// announcement's metadata.
	LatestVersionInfo(ctx context.Context) (VersionInfo, error)
}

// AnnouncementSubscriber is an AnnouncementWatcher that pushes
// announcements: New subscribes the consumer, which the watcher then
// refreshes when a new version is announced.
type AnnouncementSubscriber interface {
	// SubscribeToUpdates registers c to be refreshed on announcements.
	SubscribeToUpdates(c *Consumer)
}

func latestVersionInfo(ctx context.Context, w AnnouncementWatcher) (VersionInfo, error) {
	if vw, ok := w.(VersionInfoWatcher); ok {
		return vw.LatestVersionInfo(ctx)
	}
	v, err := w.Latest(ctx)
	if err != nil {
		return VersionInfo{}, err
	}
	return VersionInfo{Version: v, Announced: true}, nil
}

// StaticAnnouncementWatcher always reports Version.
type StaticAnnouncementWatcher struct {
	Version int64 // the version to report
}

// Latest returns w.Version.
func (w StaticAnnouncementWatcher) Latest(context.Context) (int64, error) {
	return w.Version, nil
}

// FilesystemAnnouncementWatcher watches the announcement file Java's
// HollowFilesystemAnnouncer and the producer's FilesystemAnnouncer write
// (read with blob.ReadAnnouncement), and
// refreshes subscribed consumers when the announced version changes: Java's
// HollowFilesystemAnnouncementWatcher. Close stops it.
type FilesystemAnnouncementWatcher struct {
	dir      string
	interval time.Duration
	ctx      context.Context
	cancel   context.CancelFunc
	done     chan struct{}

	mu     sync.Mutex
	latest int64
	subs   []*subscription
}

// subscription coalesces announcements for one consumer: while a refresh
// runs, later announcements collapse into one more refresh.
type subscription struct {
	c    *Consumer
	kick chan struct{}
}

var (
	_ AnnouncementWatcher    = (*FilesystemAnnouncementWatcher)(nil)
	_ AnnouncementSubscriber = (*FilesystemAnnouncementWatcher)(nil)
)

// NewFilesystemAnnouncementWatcher watches dir's announcement file, checking
// it every interval (one second, as in Java, if interval is not positive).
func NewFilesystemAnnouncementWatcher(dir string, interval time.Duration) (*FilesystemAnnouncementWatcher, error) {
	if interval <= 0 {
		interval = time.Second
	}
	ctx, cancel := context.WithCancel(context.Background())
	w := &FilesystemAnnouncementWatcher{dir: dir, interval: interval, ctx: ctx, cancel: cancel, done: make(chan struct{})}
	v, ok, err := blob.ReadAnnouncement(dir)
	if err != nil {
		cancel()
		return nil, err
	}
	w.latest = NoAnnouncementAvailable
	if ok {
		w.latest = v
	}
	go w.watch()
	return w, nil
}

// Latest reads the announced version, or NoAnnouncementAvailable.
func (w *FilesystemAnnouncementWatcher) Latest(context.Context) (int64, error) {
	v, ok, err := blob.ReadAnnouncement(w.dir)
	if err != nil {
		return VersionNone, err
	}
	if !ok {
		return NoAnnouncementAvailable, nil
	}
	return v, nil
}

// SubscribeToUpdates refreshes c whenever a new version is announced, until
// the watcher is closed.
func (w *FilesystemAnnouncementWatcher) SubscribeToUpdates(c *Consumer) {
	s := &subscription{c: c, kick: make(chan struct{}, 1)}
	w.mu.Lock()
	w.subs = append(w.subs, s)
	w.mu.Unlock()
	go func() {
		for {
			select {
			case <-w.ctx.Done():
				return
			case <-s.kick:
				// A failure reaches the consumer's listeners; the next
				// announcement tries again.
				_ = c.Refresh(w.ctx)
			}
		}
	}()
}

// Close stops watching. Refreshes already started finish or see their
// context cancelled.
func (w *FilesystemAnnouncementWatcher) Close() error {
	w.cancel()
	<-w.done
	return nil
}

func (w *FilesystemAnnouncementWatcher) watch() {
	defer close(w.done)
	t := time.NewTicker(w.interval)
	defer t.Stop()
	for {
		w.poll()
		select {
		case <-w.ctx.Done():
			return
		case <-t.C:
		}
	}
}

// poll reads the announcement and, if it announces a different version,
// notifies the subscribers. The file is tiny, so it is read at every tick
// rather than trusting its modification time, whose granularity can hide
// a quick re-announcement.
func (w *FilesystemAnnouncementWatcher) poll() {
	v, ok, err := blob.ReadAnnouncement(w.dir)
	if err != nil || !ok {
		return // nothing announced, or unreadable for now: try at the next tick
	}
	w.mu.Lock()
	defer w.mu.Unlock()
	if v == w.latest {
		return
	}
	w.latest = v
	for _, s := range w.subs {
		select {
		case s.kick <- struct{}{}:
		default: // a refresh is already pending
		}
	}
}
