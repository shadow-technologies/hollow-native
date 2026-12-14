// SPDX-License-Identifier: Apache-2.0

package producer

import (
	"errors"
	"reflect"
	"time"
)

// Status is the outcome of a producer stage (Java's Status plus the
// version and elapsed time its listener callbacks receive).
type Status struct {
	// Version is the version the stage worked on.
	Version int64
	// Err is nil when the stage succeeded.
	Err error
	// Elapsed is how long the stage took.
	Elapsed time.Duration
	// ReadState is the state the stage produced or checked, where there is
	// one (cycle, integrity check and announcement stages).
	ReadState *ReadState
}

// Succeeded reports whether the stage succeeded.
func (s Status) Succeeded() bool { return s.Err == nil }

// BlobStatus is the outcome of staging or publishing one blob.
type BlobStatus struct {
	Blob                   Blob          // the blob; nil when staging failed
	Type                   BlobType      // the kind of blob
	FromVersion, ToVersion int64         // as Blob's methods return them
	Err                    error         // nil when the stage succeeded
	Elapsed                time.Duration // how long staging or publishing took
}

// RestoreStatus is the outcome of a restore.
type RestoreStatus struct {
	DesiredVersion int64         // the version asked for
	ReachedVersion int64         // the version the blob store reached, or VersionNone
	Err            error         // nil when the restore succeeded
	Elapsed        time.Duration // how long the restore took
}

// IncrementalPopulateStatus is the outcome of collecting an incremental
// cycle's changes.
type IncrementalPopulateStatus struct {
	Status
	// Removed and AddedOrModified count the keys deleted and the keys added
	// or modified.
	Removed, AddedOrModified int
}

// DataModelInitializationListener learns of data model initialization.
type DataModelInitializationListener interface {
	// OnProducerInit is called after the data model is initialized, with
	// the time it took.
	OnProducerInit(elapsed time.Duration)
}

// RestoreListener learns of restores.
type RestoreListener interface {
	// OnProducerRestoreStart is called when a restore of version starts.
	OnProducerRestoreStart(version int64)
	// OnProducerRestoreComplete is called when the restore ends.
	OnProducerRestoreComplete(status RestoreStatus)
}

// CycleListener learns of cycles.
type CycleListener interface {
	// OnNewDeltaChain is called when a cycle starts without a previous
	// state, so its state starts a new delta chain.
	OnNewDeltaChain(version int64)
	// OnCycleStart is called when a cycle starts, with the version it
	// produces.
	OnCycleStart(version int64)
	// OnCycleComplete is called when a cycle ends, published or not. Its
	// ReadState is the producer's state after the cycle.
	OnCycleComplete(status Status)
}

// PopulateListener learns of the populate stage.
type PopulateListener interface {
	// OnPopulateStart is called before the populate callback runs.
	OnPopulateStart(version int64)
	// OnPopulateComplete is called after it returns.
	OnPopulateComplete(status Status)
}

// IncrementalPopulateListener learns of the incremental populate stage, in
// which an incremental cycle's changes are collected.
type IncrementalPopulateListener interface {
	// OnIncrementalPopulateStart is called before the populate callback
	// of an incremental cycle runs.
	OnIncrementalPopulateStart(version int64)
	// OnIncrementalPopulateComplete is called after it returns, with the
	// number of changes it made.
	OnIncrementalPopulateComplete(status IncrementalPopulateStatus)
}

// PublishListener learns of the publish stage.
type PublishListener interface {
	// OnNoDeltaAvailable is called when a cycle's state equals the previous
	// state, so nothing is published.
	OnNoDeltaAvailable(version int64)
	// OnPublishStart is called before the cycle's blobs are written.
	OnPublishStart(version int64)
	// OnBlobStage is called after each blob is written to the stager.
	OnBlobStage(status BlobStatus)
	// OnBlobPublish is called after each blob is handed to the publisher.
	OnBlobPublish(status BlobStatus)
	// OnPublishComplete is called when every blob is published, or
	// publishing failed.
	OnPublishComplete(status Status)
}

// IntegrityCheckListener learns of the integrity check.
type IntegrityCheckListener interface {
	// OnIntegrityCheckStart is called before the cycle's blobs are read
	// back and checked.
	OnIntegrityCheckStart(version int64)
	// OnIntegrityCheckComplete is called when the check ends.
	OnIntegrityCheckComplete(status Status)
}

// ValidationStatusListener learns of the validation stage. A cycle whose
// validation is skipped (WithSkipValidation) reports no validation stage.
type ValidationStatusListener interface {
	// OnValidationStatusStart is called before the validators run.
	OnValidationStatusStart(version int64)
	// OnValidationStatusComplete is called after every validator ran.
	OnValidationStatusComplete(status ValidationStatus)
}

// AnnouncementListener learns of the announcement stage.
type AnnouncementListener interface {
	// OnAnnouncementStart is called before the version is announced.
	OnAnnouncementStart(version int64)
	// OnAnnouncementComplete is called when the announcement ends.
	OnAnnouncementComplete(status Status)
}

func isListener(l any) bool {
	switch l.(type) {
	case DataModelInitializationListener, RestoreListener, CycleListener, PopulateListener,
		IncrementalPopulateListener, PublishListener, IntegrityCheckListener,
		Validator, ValidationStatusListener, AnnouncementListener:
		return true
	}
	return false
}

// listeners is a producer's listener list.
type listeners []any

func (ls listeners) fire(fn func(l any)) {
	for _, l := range ls {
		fn(l)
	}
}

// sameListener reports whether two listeners are the same listener: equal
// values of a comparable type, or, for a listener with an Equal(any) bool
// method, equal by that method (as Java's producer keeps its listeners in a
// set ordered by insertion and compared with equals).
func sameListener(a, b any) bool {
	if e, ok := a.(interface{ Equal(other any) bool }); ok {
		return e.Equal(b)
	}
	ta, tb := reflect.TypeOf(a), reflect.TypeOf(b)
	return ta == tb && ta != nil && ta.Comparable() && a == b
}

// ErrIntegrityCheck is wrapped by the error of a cycle whose integrity check
// failed. For example, a shared collection's schema changed, or a delta
// led to a different state than its snapshot (Java's ChecksumValidationException).
var ErrIntegrityCheck = errors.New("integrity check failed")

// IsIntegrityCheckFailure reports whether err is a failed integrity check.
func IsIntegrityCheckFailure(err error) bool { return errors.Is(err, ErrIntegrityCheck) }

// MetricsCollector receives the producer's metrics after every cycle
// (HollowMetricsCollector).
type MetricsCollector interface {
	// Collect receives the metrics after a cycle, on the cycle's
	// goroutine.
	Collect(m Metrics)
}

// Metrics are a producer's running metrics (HollowProducerMetrics).
type Metrics struct {
	// CyclesCompleted counts the cycles run, successful or not.
	CyclesCompleted int64
	// CyclesSucceeded counts the cycles that succeeded, whether or not
	// they published a new state.
	CyclesSucceeded int64
	// CyclesFailed counts the cycles that failed.
	CyclesFailed int64
	// TotalPopulatedOrdinals is the number of records of the last
	// successful cycle's state.
	TotalPopulatedOrdinals int64
	// LastCycleSuccess is when the last cycle succeeded.
	LastCycleSuccess time.Time
	// LastAnnouncedVersion is the version of the last announced state, or
	// VersionNone.
	LastAnnouncedVersion int64
}
