// SPDX-License-Identifier: Apache-2.0

//! Producer listeners and the outcomes they are told of.

use std::sync::Arc;
use std::time::Duration;

use super::validation::ValidationStatus;
use super::{Error, ProducedState};
use crate::blob::Blob;

/// The outcome of one stage of a cycle (Java's `Status`, with the version
/// and elapsed time its listener methods receive).
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Status<'a> {
    /// The version the stage worked on.
    pub version: i64,
    /// How long the stage took.
    pub elapsed: Duration,
    /// Why the stage failed; `None` when it succeeded.
    pub error: Option<&'a Error>,
}

impl Status<'_> {
    /// Whether the stage succeeded.
    pub fn succeeded(&self) -> bool {
        self.error.is_none()
    }
}

/// The outcome of staging or publishing one blob.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct BlobStatus<'a> {
    /// The blob.
    pub blob: Blob,
    /// Its size in bytes, as staged (compressed); `None` when staging
    /// failed.
    pub size: Option<u64>,
    /// How long staging or publishing took.
    pub elapsed: Duration,
    /// Why it failed; `None` when it succeeded.
    pub error: Option<&'a Error>,
}

/// The outcome of a restore.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct RestoreStatus<'a> {
    /// The version asked for.
    pub requested: i64,
    /// The version restored; `None` when the restore failed.
    pub reached: Option<i64>,
    /// How long the restore took.
    pub elapsed: Duration,
    /// Why it failed; `None` when it succeeded.
    pub error: Option<&'a Error>,
}

/// Told of a producer's stages: Java's `HollowProducerListener` and its
/// stage interfaces (`DataModelInitializationListener`, `RestoreListener`,
/// `CycleListener`, `PopulateListener`, `IncrementalPopulateListener`,
/// `PublishListener`, `IntegrityCheckListener`, `ValidationStatusListener`,
/// `AnnouncementListener`) in one trait, with an empty default for every
/// event (Java's `AbstractHollowProducerListener`), so that a listener
/// implements only what it needs.
///
/// Listeners run on the cycle's thread, in registration order, and a slow
/// one slows the cycle. They cannot veto a cycle (Java's
/// `VetoableListener` is not ported): validators decide.
///
/// # Panics
///
/// A listener that panics does not fail the cycle as an error would: the
/// panic propagates out of the producer's method (where Java logs a
/// listener's exception and goes on), and the producer is left consistent
/// with what it published and announced, and usable:
///
/// - Before anything is published (`new_delta_chain` to
///   `populate_completed`, `no_delta`, `publish_started`, `blob_staged`
///   before the first blob is published), nothing is published and the
///   producer stays on its last version; its next cycle starts by
///   discarding what the interrupted one added.
/// - From the first blob published until the announcement (`blob_staged`,
///   `blob_published`, `publish_completed`, the integrity check and
///   validation events, `announcement_started`), the same, and what the
///   cycle published is withdrawn, as when a stage fails. A panic in the
///   [`Announcer`](super::Announcer) itself is a failed announcement: the
///   blobs stay, since consumers may have been told of them.
/// - From `announcement_completed` on (and in `cycle_completed`), the
///   producer is already on the announced version, its cycle closed and its
///   metrics updated (a [`MetricsCollector`](super::MetricsCollector) is not
///   called for that cycle when `cycle_completed` panics).
/// - In `restore_completed`, the restore is done, and in
///   `data_model_initialized`, the data model is.
///
/// Validators' panics do not propagate: a panicking
/// [`Validator`](super::validation::Validator) is an `ERROR` result, as Java turns a
/// validator's exception into one.
///
/// In a cycle, the events come in this order:
///
/// 1. [`new_delta_chain`](Listener::new_delta_chain) when the cycle has no
///    previous state, then [`cycle_started`](Listener::cycle_started);
/// 2. [`populate_started`](Listener::populate_started) and
///    [`populate_completed`](Listener::populate_completed); in an
///    incremental cycle, [`incremental_populate_started`](Listener::incremental_populate_started)
///    and [`incremental_populate_completed`](Listener::incremental_populate_completed)
///    come between them, as Java's incremental populate is a sub-stage of
///    its populate stage;
/// 3. when nothing changed, [`no_delta`](Listener::no_delta), and the cycle
///    ends; otherwise [`publish_started`](Listener::publish_started),
///    [`blob_staged`](Listener::blob_staged) and
///    [`blob_published`](Listener::blob_published) per blob, and
///    [`publish_completed`](Listener::publish_completed);
/// 4. [`integrity_check_started`](Listener::integrity_check_started) and
///    [`integrity_check_completed`](Listener::integrity_check_completed),
///    unless the check is disabled;
/// 5. [`validation_started`](Listener::validation_started) and
///    [`validation_completed`](Listener::validation_completed), unless
///    validation is skipped for the cycle;
/// 6. [`announcement_started`](Listener::announcement_started) and
///    [`announcement_completed`](Listener::announcement_completed), when
///    the producer has an announcer;
/// 7. [`cycle_completed`](Listener::cycle_completed), always, with the
///    producer's state after the cycle.
///
/// A failed stage is the last before `cycle_completed`.
///
/// ```no_run
/// use hollow_native::producer::{Listener, ProducedState, Status};
///
/// /// Logs every cycle, and new delta chains, which mean consumers that hold
/// /// a state will need a double snapshot.
/// struct CycleLog;
///
/// impl Listener for CycleLog {
///     fn new_delta_chain(&self, version: i64) {
///         eprintln!("hollow: version {version} starts a new delta chain");
///     }
///
///     fn cycle_completed(&self, status: &Status<'_>, _: Option<&ProducedState<'_>>) {
///         match status.error {
///             None => eprintln!("hollow: cycle {} done in {:?}", status.version, status.elapsed),
///             Some(err) => eprintln!("hollow: cycle {} failed: {err}", status.version),
///         }
///     }
/// }
/// ```
#[allow(
    unused_variables,
    reason = "the empty defaults name their parameters for the documentation"
)]
pub trait Listener: Send + Sync {
    /// The data model was initialized, in `elapsed` (Java's
    /// `onProducerInit`).
    fn data_model_initialized(&self, elapsed: Duration) {}

    /// A restore of `version` starts (Java's `onProducerRestoreStart`).
    fn restore_started(&self, version: i64) {}

    /// A restore ended (Java's `onProducerRestoreComplete`).
    fn restore_completed(&self, status: &RestoreStatus<'_>) {}

    /// The cycle about to start has no previous state, so its state starts
    /// a new delta chain (Java's `onNewDeltaChain`): consumers that hold a
    /// state will load it as a double snapshot. Called before
    /// [`cycle_started`](Listener::cycle_started).
    fn new_delta_chain(&self, version: i64) {}

    /// A cycle producing `version` starts (Java's `onCycleStart`).
    fn cycle_started(&self, version: i64) {}

    /// The populate closure is about to run (Java's `onPopulateStart`).
    fn populate_started(&self, version: i64) {}

    /// The populate closure returned (Java's `onPopulateComplete`).
    fn populate_completed(&self, status: &Status<'_>) {}

    /// The populate closure of an incremental cycle is about to run (Java's
    /// `onIncrementalPopulateStart`).
    fn incremental_populate_started(&self, version: i64) {}

    /// The populate closure of an incremental cycle returned and its changes
    /// were applied: `removed` keys deleted, `added_or_modified` added or
    /// replaced (Java's `onIncrementalPopulateComplete`).
    fn incremental_populate_completed(
        &self,
        status: &Status<'_>,
        removed: usize,
        added_or_modified: usize,
    ) {
    }

    /// The cycle's state equals the previous one: nothing is published, and
    /// the cycle ends (Java's `onNoDeltaAvailable`).
    fn no_delta(&self, version: i64) {}

    /// The cycle's blobs are about to be written (Java's `onPublishStart`).
    fn publish_started(&self, version: i64) {}

    /// A blob was written to the stager (Java's `onBlobStage`).
    fn blob_staged(&self, status: &BlobStatus<'_>) {}

    /// A blob was handed to the publisher (Java's `onBlobPublish`).
    fn blob_published(&self, status: &BlobStatus<'_>) {}

    /// Every blob of the cycle was published, or publishing failed (Java's
    /// `onPublishComplete`).
    fn publish_completed(&self, status: &Status<'_>) {}

    /// The integrity check starts (Java's `onIntegrityCheckStart`).
    fn integrity_check_started(&self, version: i64) {}

    /// The integrity check ended, with the state read back when it
    /// succeeded (Java's `onIntegrityCheckComplete`).
    fn integrity_check_completed(&self, status: &Status<'_>, state: Option<&ProducedState<'_>>) {}

    /// The validators are about to run (Java's `onValidationStatusStart`).
    fn validation_started(&self, version: i64) {}

    /// Every validator ran (Java's `onValidationStatusComplete`), in
    /// `elapsed`; `status` holds their results.
    fn validation_completed(&self, status: &ValidationStatus, version: i64, elapsed: Duration) {}

    /// The version is about to be announced (Java's `onAnnouncementStart`).
    fn announcement_started(&self, version: i64) {}

    /// The announcement ended (Java's `onAnnouncementComplete`), with the
    /// announced state when it succeeded.
    fn announcement_completed(&self, status: &Status<'_>, state: Option<&ProducedState<'_>>) {}

    /// The cycle ended, published or not (Java's `onCycleComplete`). `state`
    /// is the producer's state after the cycle: the new one when the cycle
    /// published, the last announced one otherwise, `None` when there is
    /// none.
    fn cycle_completed(&self, status: &Status<'_>, state: Option<&ProducedState<'_>>) {}
}

/// A shared listener is a listener, so that the code that registers one can
/// keep reading what it records.
impl<L: Listener + ?Sized> Listener for Arc<L> {
    fn data_model_initialized(&self, elapsed: Duration) {
        (**self).data_model_initialized(elapsed);
    }

    fn restore_started(&self, version: i64) {
        (**self).restore_started(version);
    }

    fn restore_completed(&self, status: &RestoreStatus<'_>) {
        (**self).restore_completed(status);
    }

    fn new_delta_chain(&self, version: i64) {
        (**self).new_delta_chain(version);
    }

    fn cycle_started(&self, version: i64) {
        (**self).cycle_started(version);
    }

    fn populate_started(&self, version: i64) {
        (**self).populate_started(version);
    }

    fn populate_completed(&self, status: &Status<'_>) {
        (**self).populate_completed(status);
    }

    fn incremental_populate_started(&self, version: i64) {
        (**self).incremental_populate_started(version);
    }

    fn incremental_populate_completed(
        &self,
        status: &Status<'_>,
        removed: usize,
        added_or_modified: usize,
    ) {
        (**self).incremental_populate_completed(status, removed, added_or_modified);
    }

    fn no_delta(&self, version: i64) {
        (**self).no_delta(version);
    }

    fn publish_started(&self, version: i64) {
        (**self).publish_started(version);
    }

    fn blob_staged(&self, status: &BlobStatus<'_>) {
        (**self).blob_staged(status);
    }

    fn blob_published(&self, status: &BlobStatus<'_>) {
        (**self).blob_published(status);
    }

    fn publish_completed(&self, status: &Status<'_>) {
        (**self).publish_completed(status);
    }

    fn integrity_check_started(&self, version: i64) {
        (**self).integrity_check_started(version);
    }

    fn integrity_check_completed(&self, status: &Status<'_>, state: Option<&ProducedState<'_>>) {
        (**self).integrity_check_completed(status, state);
    }

    fn validation_started(&self, version: i64) {
        (**self).validation_started(version);
    }

    fn validation_completed(&self, status: &ValidationStatus, version: i64, elapsed: Duration) {
        (**self).validation_completed(status, version, elapsed);
    }

    fn announcement_started(&self, version: i64) {
        (**self).announcement_started(version);
    }

    fn announcement_completed(&self, status: &Status<'_>, state: Option<&ProducedState<'_>>) {
        (**self).announcement_completed(status, state);
    }

    fn cycle_completed(&self, status: &Status<'_>, state: Option<&ProducedState<'_>>) {
        (**self).cycle_completed(status, state);
    }
}
