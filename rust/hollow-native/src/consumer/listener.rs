// SPDX-License-Identifier: Apache-2.0

//! Refresh listeners.

use std::sync::Arc;

use super::{Blob, Error, VersionInfo};
use crate::read::ReadState;

/// Told of a consumer's refreshes: Java's `RefreshListener` and
/// `TransitionAwareRefreshListener` in one trait, with an empty default for
/// every event (Java's `AbstractRefreshListener`), so that a listener
/// implements only what it needs.
///
/// Listeners run on the refreshing thread, in registration order, and must
/// not call the consumer's refresh or attach methods (they would wait for
/// the refresh that called them). A slow listener delays the refresh, never
/// readers.
///
/// A listener that panics does not fail the refresh as an error would: the
/// panic propagates out of the refresh call. Nothing of the interrupted
/// refresh is published (but for a panic in
/// [`refresh_successful`](RefreshListener::refresh_successful), which comes
/// after the new bundle is published), the refresh lock is released as the
/// panic unwinds (it is held by a guard), and the consumer remains usable,
/// on the bundle it had: its next refresh plans from that bundle's version.
///
/// Versions are `None` for a consumer with no state. `requested` is
/// [`LATEST_VERSION`](super::LATEST_VERSION) for a refresh to the newest
/// version the blob store reaches.
///
/// In a refresh, the events come in this order:
///
/// 1. [`version_detected`](RefreshListener::version_detected) and
///    [`refresh_started`](RefreshListener::refresh_started);
/// 2. [`transitions_planned`](RefreshListener::transitions_planned) with
///    the plan;
/// 3. for each transition, [`blob_loaded`](RefreshListener::blob_loaded),
///    then [`snapshot_applied`](RefreshListener::snapshot_applied) or
///    [`delta_applied`](RefreshListener::delta_applied) with the state
///    reached;
/// 4. once the plan is applied,
///    [`snapshot_update_occurred`](RefreshListener::snapshot_update_occurred)
///    (a plan that starts with a snapshot) or
///    [`delta_update_occurred`](RefreshListener::delta_update_occurred)
///    (once per delta of a delta plan, as in Java);
/// 5. [`refresh_successful`](RefreshListener::refresh_successful), after the
///    bundle is published, or
///    [`refresh_failed`](RefreshListener::refresh_failed) at the point of
///    failure.
///
/// Outside that order, [`watch_failed`](RefreshListener::watch_failed)
/// tells of an announcement watcher that could not say which version to be
/// on.
///
/// The states given to listeners are the states reached; the consumer
/// publishes only the last ([`Consumer::refresh_with`](super::Consumer::refresh_with)).
///
/// ```no_run
/// use hollow_native::consumer::{Error, RefreshListener};
///
/// /// Logs failed refreshes.
/// struct RefreshLogger;
///
/// impl RefreshListener for RefreshLogger {
///     fn refresh_failed(&self, before: Option<i64>, after: Option<i64>, requested: i64, error: &Error) {
///         eprintln!("hollow: refresh from {before:?} to {requested} failed at {after:?}: {error}");
///     }
/// }
/// ```
#[allow(
    unused_variables,
    reason = "the default methods name their parameters for the documentation"
)]
pub trait RefreshListener: Send + Sync {
    /// The version a refresh was asked for, with its announcement's
    /// metadata, before it starts (Java's `versionDetected`).
    fn version_detected(&self, info: &VersionInfo) {}

    /// A refresh that has work to plan starts (Java's `refreshStarted`).
    fn refresh_started(&self, current: Option<i64>, requested: i64) {}

    /// The plan, before it is applied: a snapshot followed by deltas, or
    /// deltas alone (Java's `transitionsPlanned`, with the blobs rather than
    /// their kinds; `plan[0]` is a snapshot for a snapshot plan).
    fn transitions_planned(&self, current: Option<i64>, requested: i64, plan: &[Blob]) {}

    /// A transition's blob has been read and applied (Java's `blobLoaded`).
    fn blob_loaded(&self, blob: &Blob) {}

    /// A snapshot has been loaded into `state` (Java's `snapshotApplied`).
    fn snapshot_applied(&self, version: i64, state: &ReadState) {}

    /// A delta or reverse delta has been applied, reaching `state` (Java's
    /// `deltaApplied`), including the deltas after a snapshot.
    fn delta_applied(&self, from: i64, to: i64, state: &ReadState) {}

    /// A plan that started with a snapshot has been fully applied (Java's
    /// `snapshotUpdateOccurred`): the consumer starts a new delta chain.
    fn snapshot_update_occurred(&self, version: i64, state: &ReadState) {}

    /// A delta of a plan that started from the existing state has been
    /// applied (Java's `deltaUpdateOccurred`).
    fn delta_update_occurred(&self, version: i64, state: &ReadState) {}

    /// The refresh completed and its bundle is current (Java's
    /// `refreshSuccessful`). `after` may be below `requested` when the blob
    /// store has nothing nearer.
    fn refresh_successful(&self, before: Option<i64>, after: Option<i64>, requested: i64) {}

    /// The refresh failed; `after` is the version the consumer is left at
    /// (Java's `refreshFailed`).
    fn refresh_failed(
        &self,
        before: Option<i64>,
        after: Option<i64>,
        requested: i64,
        error: &Error,
    ) {
    }

    /// The consumer's [`AnnouncementWatcher`](super::AnnouncementWatcher)
    /// failed (`error` is an [`Error::Watcher`]): a refresh to the
    /// announced version ([`Consumer::refresh`](super::Consumer::refresh))
    /// fails with it, and a [`Follower`](super::Follower) skips the check
    /// and tries again at the next one. The consumer stays on its version;
    /// [`Metrics::failed_watches`](super::Metrics::failed_watches) counts
    /// these failures. No other event of a refresh comes with it.
    fn watch_failed(&self, error: &Error) {}
}

/// A shared listener is a listener, so that the code that registers one can
/// keep reading what it records.
impl<L: RefreshListener + ?Sized> RefreshListener for Arc<L> {
    fn version_detected(&self, info: &VersionInfo) {
        (**self).version_detected(info);
    }

    fn watch_failed(&self, error: &Error) {
        (**self).watch_failed(error);
    }

    fn refresh_started(&self, current: Option<i64>, requested: i64) {
        (**self).refresh_started(current, requested);
    }

    fn transitions_planned(&self, current: Option<i64>, requested: i64, plan: &[Blob]) {
        (**self).transitions_planned(current, requested, plan);
    }

    fn blob_loaded(&self, blob: &Blob) {
        (**self).blob_loaded(blob);
    }

    fn snapshot_applied(&self, version: i64, state: &ReadState) {
        (**self).snapshot_applied(version, state);
    }

    fn delta_applied(&self, from: i64, to: i64, state: &ReadState) {
        (**self).delta_applied(from, to, state);
    }

    fn snapshot_update_occurred(&self, version: i64, state: &ReadState) {
        (**self).snapshot_update_occurred(version, state);
    }

    fn delta_update_occurred(&self, version: i64, state: &ReadState) {
        (**self).delta_update_occurred(version, state);
    }

    fn refresh_successful(&self, before: Option<i64>, after: Option<i64>, requested: i64) {
        (**self).refresh_successful(before, after, requested);
    }

    fn refresh_failed(
        &self,
        before: Option<i64>,
        after: Option<i64>,
        requested: i64,
        error: &Error,
    ) {
        (**self).refresh_failed(before, after, requested, error);
    }
}
