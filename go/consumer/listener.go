// SPDX-License-Identifier: Apache-2.0

package consumer

import (
	"time"

	"github.com/shadow-technologies/hollow-native/go/blob"
	"github.com/shadow-technologies/hollow-native/go/read"
)

// RefreshListener is notified of a consumer's refreshes: Java's
// HollowConsumer.RefreshListener. Listeners run on the refreshing
// goroutine, in registration order; the engine they are given is the state
// just reached, which readers of Consumer.Engine see too.
//
// Embed BaseRefreshListener to implement only some events. A listener may
// also implement VersionDetectedListener, TransitionAwareRefreshListener
// and RefreshRegistrationListener.
type RefreshListener interface {
	// RefreshStarted is called when a refresh that has work to plan starts.
	RefreshStarted(currentVersion, requestedVersion int64)
	// SnapshotUpdateOccurred is called once a snapshot plan (a snapshot and
	// the deltas after it) is fully applied.
	SnapshotUpdateOccurred(version int64, engine read.Engine)
	// DeltaUpdateOccurred is called after each delta of a plan that
	// started from the existing state.
	DeltaUpdateOccurred(version int64, engine read.Engine)
	// BlobLoaded is called after each transition is applied.
	BlobLoaded(transition Blob)
	// RefreshSuccessful is called when a refresh completes. afterVersion
	// may differ from requestedVersion when the store has nothing nearer.
	RefreshSuccessful(beforeVersion, afterVersion, requestedVersion int64)
	// RefreshFailed is called when a refresh fails; afterVersion is the
	// version the consumer is left at.
	RefreshFailed(beforeVersion, afterVersion, requestedVersion int64, err error)
}

// VersionDetectedListener is notified of the version a refresh was asked
// for, before it starts.
type VersionDetectedListener interface {
	// VersionDetected is called with the version a refresh was asked for.
	VersionDetected(info VersionInfo)
}

// TransitionAwareRefreshListener is a RefreshListener that is also told of
// the plan and of each transition: Java's TransitionAwareRefreshListener.
type TransitionAwareRefreshListener interface {
	RefreshListener
	// TransitionsPlanned is called with the plan before it is applied.
	TransitionsPlanned(beforeVersion, desiredVersion int64, isSnapshotPlan bool, transitions []blob.Kind)
	// SnapshotApplied is called after the snapshot of a plan is applied.
	SnapshotApplied(version int64, engine read.Engine)
	// DeltaApplied is called after every delta, including the deltas that
	// follow a snapshot.
	DeltaApplied(fromVersion, toVersion int64, engine read.Engine)
}

// RefreshRegistrationListener is a listener that is told when it is added
// to or removed from a consumer.
type RefreshRegistrationListener interface {
	// OnBeforeAddition is called before the listener is added to c.
	OnBeforeAddition(c *Consumer)
	// OnAfterRemoval is called after the listener is removed from c.
	OnAfterRemoval(c *Consumer)
}

// BaseRefreshListener implements every listener event as a no-op, for
// embedding: Java's AbstractRefreshListener.
type BaseRefreshListener struct{}

// RefreshStarted does nothing.
func (BaseRefreshListener) RefreshStarted(int64, int64) {}

// SnapshotUpdateOccurred does nothing.
func (BaseRefreshListener) SnapshotUpdateOccurred(int64, read.Engine) {}

// DeltaUpdateOccurred does nothing.
func (BaseRefreshListener) DeltaUpdateOccurred(int64, read.Engine) {}

// BlobLoaded does nothing.
func (BaseRefreshListener) BlobLoaded(Blob) {}

// RefreshSuccessful does nothing.
func (BaseRefreshListener) RefreshSuccessful(int64, int64, int64) {}

// RefreshFailed does nothing.
func (BaseRefreshListener) RefreshFailed(int64, int64, int64, error) {}

// TransitionsPlanned does nothing.
func (BaseRefreshListener) TransitionsPlanned(int64, int64, bool, []blob.Kind) {}

// SnapshotApplied does nothing.
func (BaseRefreshListener) SnapshotApplied(int64, read.Engine) {}

// DeltaApplied does nothing.
func (BaseRefreshListener) DeltaApplied(int64, int64, read.Engine) {}

// VersionDetected does nothing.
func (BaseRefreshListener) VersionDetected(VersionInfo) {}

var _ TransitionAwareRefreshListener = BaseRefreshListener{}

// RefreshTransitionListener is told of every transition a consumer
// applies. It is the hook that keeps indexes (package index) and generated
// APIs in step with a consumer; RefreshListener carries the full event set.
// Its methods have the signatures of the RefreshListener and
// TransitionAwareRefreshListener methods of the same names.
type RefreshTransitionListener interface {
	// BlobLoaded is called after each transition is applied.
	BlobLoaded(transition Blob)
	// SnapshotApplied is called after a snapshot is applied.
	SnapshotApplied(version int64, engine read.Engine)
	// DeltaApplied is called after a delta or reverse delta is applied.
	DeltaApplied(fromVersion, toVersion int64, engine read.Engine)
}

// RefreshTransitionRegistrar is what follows a consumer's transitions
// registers with: a *Consumer, or anything that relays a consumer's
// transitions (an api.Binding does, so that indexes stay on the binding's
// versions). The ListenForDeltaUpdates methods of package index take one.
type RefreshTransitionRegistrar interface {
	// AddRefreshTransitionListener registers listener for the transitions
	// that follow.
	AddRefreshTransitionListener(listener RefreshTransitionListener)
	// RemoveRefreshTransitionListener unregisters listener.
	RemoveRefreshTransitionListener(listener RefreshTransitionListener)
}

var _ RefreshTransitionRegistrar = (*Consumer)(nil)

// MetricsCollector receives the consumer's Metrics after every refresh
// that succeeds or fails (Java's HollowMetricsCollector of
// HollowConsumerMetrics), as a producer.MetricsCollector receives the
// producer's after every cycle. Collect runs on the refreshing goroutine.
type MetricsCollector interface {
	// Collect receives the metrics after a refresh.
	Collect(m Metrics)
}

// Metrics are a consumer's running metrics (Java's HollowConsumerMetrics).
type Metrics struct {
	// RefreshesSucceeded and RefreshesFailed count the refreshes that
	// completed and failed.
	RefreshesSucceeded int64
	RefreshesFailed    int64 // see RefreshesSucceeded
	// CurrentVersion is the version the consumer is at, VersionNone before
	// the first load.
	CurrentVersion int64
	// TotalPopulatedOrdinals is the number of records of the current
	// state, all types together.
	TotalPopulatedOrdinals int64
	// LastRefreshSuccess is when a refresh last succeeded.
	LastRefreshSuccess time.Time
}

// listeners is the set of listeners one refresh notifies, taken when it
// starts: listeners added or removed meanwhile take effect at the next.
type listeners struct {
	refresh    []RefreshListener
	transition []RefreshTransitionListener
}

func (l *listeners) versionDetected(info VersionInfo) {
	for _, x := range l.refresh {
		if d, ok := x.(VersionDetectedListener); ok {
			d.VersionDetected(info)
		}
	}
}

func (l *listeners) refreshStarted(current, requested int64) {
	for _, x := range l.refresh {
		x.RefreshStarted(current, requested)
	}
}

func (l *listeners) transitionsPlanned(before, desired int64, plan UpdatePlan) {
	var kinds []blob.Kind
	for _, x := range l.refresh {
		t, ok := x.(TransitionAwareRefreshListener)
		if !ok {
			continue
		}
		if kinds == nil {
			kinds = make([]blob.Kind, len(plan))
			for i, b := range plan {
				kinds[i] = b.Kind
			}
		}
		t.TransitionsPlanned(before, desired, plan.IsSnapshotPlan(), kinds)
	}
}

func (l *listeners) blobLoaded(b Blob) {
	for _, x := range l.refresh {
		x.BlobLoaded(b)
	}
	for _, x := range l.transition {
		x.BlobLoaded(b)
	}
}

func (l *listeners) snapshotApplied(version int64, engine read.Engine) {
	for _, x := range l.refresh {
		if t, ok := x.(TransitionAwareRefreshListener); ok {
			t.SnapshotApplied(version, engine)
		}
	}
	for _, x := range l.transition {
		x.SnapshotApplied(version, engine)
	}
}

func (l *listeners) deltaApplied(b Blob, engine read.Engine, inSnapshotPlan bool) {
	for _, x := range l.refresh {
		if !inSnapshotPlan {
			x.DeltaUpdateOccurred(b.ToVersion, engine)
		}
		if t, ok := x.(TransitionAwareRefreshListener); ok {
			t.DeltaApplied(b.FromVersion, b.ToVersion, engine)
		}
	}
	for _, x := range l.transition {
		x.DeltaApplied(b.FromVersion, b.ToVersion, engine)
	}
}

func (l *listeners) snapshotUpdateOccurred(version int64, engine read.Engine) {
	for _, x := range l.refresh {
		x.SnapshotUpdateOccurred(version, engine)
	}
}

func (l *listeners) refreshSuccessful(before, after, requested int64) {
	for _, x := range l.refresh {
		x.RefreshSuccessful(before, after, requested)
	}
}

func (l *listeners) refreshFailed(before, after, requested int64, err error) {
	for _, x := range l.refresh {
		x.RefreshFailed(before, after, requested, err)
	}
}
