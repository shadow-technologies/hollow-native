// SPDX-License-Identifier: Apache-2.0

//! The consumer, its builder and configuration, and its metrics.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use super::{
    AnnouncementWatcher, Attach, Attachment, BlobRetriever, Bundle, Error, RefreshListener,
};
use crate::blob::Compressor;
use crate::index::{self, Updatable};
use crate::read::{ReadOptions, ReadState};

/// Keeps a Hollow data set in memory, in step with a blob store: Java's
/// `HollowConsumer`.
///
/// Create one with [`Consumer::builder`]. It holds no state until its first
/// refresh. [`refresh`](Consumer::refresh) moves it to the announced version
/// (or, without an announcement watcher, the newest version the blob store
/// reaches) and [`refresh_to`](Consumer::refresh_to) to a given one; each
/// refresh publishes one [`Bundle`], which [`current`](Consumer::current)
/// returns.
///
/// Every method takes `&self`: a consumer is shared between threads, in an
/// [`Arc`] when a [`Follower`](super::Follower) refreshes it. Reads
/// ([`current`](Consumer::current), [`metrics`](Consumer::metrics)) never
/// wait for a refresh; refreshes, and the registrations that change what a
/// refresh publishes ([`attach`](Consumer::attach)), run one at a time.
///
/// Calling a method that waits for refreshes ([`refresh`](Consumer::refresh)
/// and its variants, [`attach`](Consumer::attach),
/// [`attach_index`](Consumer::attach_index)) from code that runs on the
/// refreshing thread (a [`RefreshListener`], a [`MetricsCollector`], an
/// [`Attach`] implementation) is a bug: it panics rather than deadlock.
pub struct Consumer {
    inner: ConsumerInner,
}

/// The retriever, configuration, listeners, attachments, the current
/// bundle and the refresh lock. Designed by the implementation.
struct ConsumerInner {}

impl Consumer {
    /// Starts configuring a consumer that reads blobs through `retriever`
    /// (Java's `HollowConsumer.withBlobRetriever`).
    pub fn builder(retriever: impl BlobRetriever + 'static) -> ConsumerBuilder {
        todo!()
    }

    /// The current bundle: the version the consumer last published, its
    /// state and its attachments (Java's `getStateEngine`,
    /// `getCurrentVersionId` and `getAPI` together).
    ///
    /// Before the first refresh, and after a refresh to a version that was
    /// never announced ([`AnnouncementWatcher::latest`] returned `None`),
    /// the bundle has no version and an empty state.
    ///
    /// It does not wait for a refresh in progress. Take it once per unit of
    /// work, such as a request, and read one consistent version through it.
    pub fn current(&self) -> Arc<Bundle> {
        todo!()
    }

    /// Moves to the announced version: the announcement watcher's latest
    /// version, or, without a watcher, the newest version the blob store
    /// reaches ([`LATEST_VERSION`](super::LATEST_VERSION)). Java's
    /// `triggerRefresh`. Returns the bundle current when the refresh ends.
    ///
    /// With a watcher that reports nothing announced, a consumer with no
    /// state publishes the empty state (as Java's does) and one with a
    /// state stays where it is.
    ///
    /// # Errors
    ///
    /// As [`refresh_with`](Consumer::refresh_with), and
    /// [`Error::Watcher`] when the watcher fails.
    pub fn refresh(&self) -> Result<Arc<Bundle>, Error> {
        self.refresh_with(RefreshTarget::Announced, &CancelToken::new())
    }

    /// Moves to `version` exactly, or to the nearest version below it that
    /// the blob store reaches: Java's `triggerRefreshTo`. Returns the bundle
    /// current when the refresh ends.
    ///
    /// # Errors
    ///
    /// As [`refresh_with`](Consumer::refresh_with).
    pub fn refresh_to(&self, version: i64) -> Result<Arc<Bundle>, Error> {
        self.refresh_with(
            RefreshTarget::Version(VersionInfo::new(version)),
            &CancelToken::new(),
        )
    }

    /// Refreshes to `target`, stopping early if `cancel` is cancelled. The
    /// general form of [`refresh`](Consumer::refresh) and
    /// [`refresh_to`](Consumer::refresh_to), and of Java's
    /// `triggerRefreshTo(VersionInfo)` (a target with an announcement's
    /// metadata, which [`DoubleSnapshotConfig::double_snapshot_on_schema_change`]
    /// reads).
    ///
    /// # What a refresh does
    ///
    /// It waits for a refresh in progress, plans the transitions to the
    /// target as Java's `HollowUpdatePlanner` does, applies them one at a
    /// time, telling listeners of each, and then builds the attachments for
    /// the state it reached and publishes the bundle. A refresh never moves
    /// to, or through, a version above the one requested: when the blob
    /// store does not lead to that version, the refresh succeeds at the
    /// nearest version below it that it reaches (compare
    /// [`Bundle::version`] with the target to tell). With double snapshots
    /// disallowed, "reaches" means through deltas from the current version,
    /// so the consumer may stay where it is.
    ///
    /// One bundle is published per refresh, for the version it ends on,
    /// even when the plan crosses several versions: attachments are built
    /// once, not once per delta.
    ///
    /// # Cancellation
    ///
    /// `cancel` is checked before each transition and on every read of a
    /// blob, so a refresh stops within one read buffer of a cancellation. A
    /// cancelled refresh returns [`Error::Cancelled`] and publishes nothing:
    /// the consumer stays at the bundle it had.
    ///
    /// # Errors
    ///
    /// The refresh fails with [`Error::NoUpdatePlan`] when neither the
    /// target nor any version below it can be reached,
    /// [`Error::KnownFailedTransition`] for a plan through a transition that
    /// failed before (while double snapshots are allowed),
    /// [`Error::Retriever`] or [`Error::Open`] when the blob store fails,
    /// [`Error::Read`] when a blob does not load or apply, and
    /// [`Error::Cancelled`].
    ///
    /// A failed refresh leaves the consumer on a complete version: when it
    /// failed part way through a delta plan, the consumer publishes the last
    /// version it reached (with its attachments), as Java's stays there; a
    /// failed snapshot plan, like a cancelled refresh, publishes nothing.
    /// After a failure, the next refresh loads a snapshot if double
    /// snapshots are allowed. Listeners are told of the failure
    /// ([`RefreshListener::refresh_failed`]).
    ///
    /// # Panics
    ///
    /// When called from the refreshing thread (see [`Consumer`]).
    pub fn refresh_with(
        &self,
        target: RefreshTarget,
        cancel: &CancelToken,
    ) -> Result<Arc<Bundle>, Error> {
        todo!()
    }

    /// Registers a value derived from the state, which every bundle
    /// published from now on carries, built for that bundle's state before
    /// it is published, and returns the typed handle that reads it
    /// ([`Bundle::get`]). Java's `withGeneratedAPIClass` and indexes that
    /// listen for delta updates, generalised.
    ///
    /// When the consumer already has a version, the value is built for it
    /// at once, on the calling thread (after any refresh in progress), and
    /// the consumer publishes a new bundle of the same version that carries
    /// it; bundles published before do not ([`Error::NotAttached`]).
    ///
    /// Attachments are built in the order they were attached, on the
    /// refreshing thread. Dropping every clone of the handle detaches the
    /// value: later bundles no longer build it.
    ///
    /// Any `Fn(&ReadState) -> Result<T, E>` closure is an [`Attach`] that
    /// builds from scratch for every version:
    ///
    /// ```no_run
    /// # use hollow_native::consumer::Consumer;
    /// # use hollow_native::read::ReadState;
    /// # fn f(consumer: &Consumer) {
    /// let movie_count = consumer.attach(|state: &ReadState| {
    ///     let movies = state.type_state("Movie").ok_or("no Movie type")?;
    ///     Ok::<_, &'static str>(movies.populated_ordinals().len())
    /// });
    /// # }
    /// ```
    ///
    /// # Panics
    ///
    /// When called from the refreshing thread (see [`Consumer`]).
    #[must_use = "dropping the handle detaches the value at once"]
    pub fn attach<A: Attach>(&self, attachment: A) -> Attachment<A::Value> {
        todo!()
    }

    /// Attaches an index: `build` builds it from a state when there is no
    /// previous value (the first version, or after a failure), and
    /// [`Updatable::updated`] updates the previous version's index for each
    /// version after, incrementally when it can.
    ///
    /// ```no_run
    /// # use hollow_native::consumer::Consumer;
    /// # use hollow_native::index::{HashIndex, UniqueKeyIndex};
    /// # fn f(consumer: &Consumer) {
    /// let by_id = consumer.attach_index(|state| UniqueKeyIndex::primary_key(state, "Movie"));
    /// let by_actor = consumer
    ///     .attach_index(|state| HashIndex::new(state, "Movie", "", ["actors.element.actorId"]));
    /// # }
    /// ```
    ///
    /// # Panics
    ///
    /// When called from the refreshing thread (see [`Consumer`]).
    #[must_use = "dropping the handle detaches the index at once"]
    pub fn attach_index<I, F>(&self, build: F) -> Attachment<I>
    where
        I: Updatable,
        F: Fn(&ReadState) -> Result<I, index::Error> + Send + Sync + 'static,
    {
        todo!()
    }

    /// Registers a listener, told of every refresh from the next one on,
    /// after the listeners registered before it; returns the id that
    /// removes it ([`remove_listener`](Consumer::remove_listener)). Java's
    /// `addRefreshListener`; adding the same listener twice registers it
    /// twice.
    pub fn add_listener(&self, listener: impl RefreshListener + 'static) -> ListenerId {
        todo!()
    }

    /// Unregisters the listener `id` names, from the next refresh on (Java's
    /// `removeRefreshListener`). Returns whether it was registered.
    pub fn remove_listener(&self, id: ListenerId) -> bool {
        todo!()
    }

    /// Makes the next refresh load a snapshot rather than follow deltas, if
    /// double snapshots are allowed (Java's `forceDoubleSnapshotNextUpdate`).
    pub fn force_double_snapshot_next_update(&self) {
        todo!()
    }

    /// Forgets the transitions that failed, so that plans including them are
    /// tried again (Java's `clearFailedTransitions`).
    pub fn clear_failed_transitions(&self) {
        todo!()
    }

    /// The consumer's running metrics (Java's `getMetrics`), as the metrics
    /// collector last received them.
    pub fn metrics(&self) -> Metrics {
        todo!()
    }

    /// Waits until the consumer has published its first version, for at
    /// most `timeout`, and returns whether it has (Java's `getInitialLoad`,
    /// as a blocking wait): a readiness check for a service whose
    /// [`Follower`](super::Follower) does the loading.
    pub fn wait_for_initial_load(&self, timeout: Duration) -> bool {
        todo!()
    }
}

impl fmt::Debug for Consumer {
    /// The current version and the configuration, not the data.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// Configures a [`Consumer`]: Java's `HollowConsumer.Builder`.
///
/// | Java builder method | Rust |
/// | --- | --- |
/// | `withBlobRetriever` | [`Consumer::builder`] |
/// | `withLocalBlobStore` | a [`FilesystemRetriever`](super::FilesystemRetriever) with a [`fallback`](super::FilesystemRetriever::fallback) |
/// | `withAnnouncementWatcher` | [`announcement_watcher`](ConsumerBuilder::announcement_watcher) |
/// | `withRefreshListener(s)` | [`listener`](ConsumerBuilder::listener), [`Consumer::add_listener`] |
/// | `withFilterConfig`, `withTypeFilter` | [`read_options`](ConsumerBuilder::read_options) with a [`TypeFilter`](crate::read::TypeFilter) |
/// | `withDoubleSnapshotConfig` | [`double_snapshot`](ConsumerBuilder::double_snapshot) |
/// | `withMetricsCollector` | [`metrics_collector`](ConsumerBuilder::metrics_collector) |
/// | (a retriever that decompresses) | [`compressor`](ConsumerBuilder::compressor) |
/// | `withGeneratedAPIClass` | [`Consumer::attach`] |
/// | `withRefreshExecutor` | none: refreshes run on the calling thread, or a [`Follower`](super::Follower)'s |
/// | `withObjectLongevityConfig`, `withObjectLongevityDetector`, `withMemoryMode`, `withMemoryRecyclingMode`, `withExperimentalFeatures` | none: JVM memory management, which immutable states make unnecessary |
/// | `withUpdatePlanVerifier` | none: not ported |
/// | `withSkipTypeShardUpdateWithNoAdditions`, `withHashCodeFinder` | none: an optimisation structural sharing covers, and a deprecated hook |
#[must_use = "a builder does nothing until build is called"]
pub struct ConsumerBuilder {
    retriever: Box<dyn BlobRetriever>,
    watcher: Option<Box<dyn AnnouncementWatcher>>,
    read_options: ReadOptions,
    double_snapshot: DoubleSnapshotConfig,
    listeners: Vec<Arc<dyn RefreshListener>>,
    metrics_collector: Option<Box<dyn MetricsCollector>>,
    compressor: Option<Box<dyn Compressor>>,
}

impl ConsumerBuilder {
    /// Makes [`Consumer::refresh`] move to the version `watcher` announces.
    /// Without one, it moves to the newest version the blob store reaches.
    pub fn announcement_watcher(
        mut self,
        watcher: impl AnnouncementWatcher + 'static,
    ) -> ConsumerBuilder {
        self.watcher = Some(Box::new(watcher));
        self
    }

    /// Reads every snapshot with `options`: its type filter applies to
    /// snapshots and deltas alike, and its thread bound to loading and
    /// applying them. The default keeps every type.
    pub fn read_options(mut self, options: ReadOptions) -> ConsumerBuilder {
        self.read_options = options;
        self
    }

    /// Sets when the consumer loads a snapshot instead of following deltas,
    /// in place of Java's default ([`DoubleSnapshotConfig::default`]).
    pub fn double_snapshot(mut self, config: DoubleSnapshotConfig) -> ConsumerBuilder {
        self.double_snapshot = config;
        self
    }

    /// Registers a listener for the consumer's whole life, after the ones
    /// registered before it. [`Consumer::add_listener`] registers one that
    /// can be removed.
    pub fn listener(mut self, listener: impl RefreshListener + 'static) -> ConsumerBuilder {
        self.listeners.push(Arc::new(listener));
        self
    }

    /// Passes the consumer's [`Metrics`] to `collector` after every refresh
    /// that succeeds or fails.
    pub fn metrics_collector(
        mut self,
        collector: impl MetricsCollector + 'static,
    ) -> ConsumerBuilder {
        self.metrics_collector = Some(Box::new(collector));
        self
    }

    /// Decompresses every blob with `compressor`, the one the producer
    /// compressed them with. Retrievers return blobs as stored.
    pub fn compressor(mut self, compressor: impl Compressor + 'static) -> ConsumerBuilder {
        self.compressor = Some(Box::new(compressor));
        self
    }

    /// The consumer, with no state yet: call [`Consumer::refresh`], or start
    /// a [`Follower`](super::Follower).
    pub fn build(self) -> Consumer {
        todo!()
    }
}

impl fmt::Debug for ConsumerBuilder {
    /// The configuration, without the trait objects' contents.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// What a refresh moves to ([`Consumer::refresh_with`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefreshTarget {
    /// The announced version: the announcement watcher's latest, or,
    /// without a watcher, the newest version the blob store reaches.
    Announced,
    /// A given version, with what its announcement said about it.
    Version(VersionInfo),
}

/// A version to refresh to, with what its announcement said about it:
/// Java's `HollowConsumer.VersionInfo`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct VersionInfo {
    /// The version.
    pub version: i64,
    /// The announcement's metadata, empty if it had none. A consumer reads
    /// the producer's schema hash from it (`hollow.schema.hash`) when
    /// [`DoubleSnapshotConfig::double_snapshot_on_schema_change`] is set.
    pub metadata: BTreeMap<String, String>,
    /// Whether the version came from an announcement, rather than from a
    /// request for a version ([`Consumer::refresh_to`]).
    pub announced: bool,
}

impl VersionInfo {
    /// A version with no metadata, not announced.
    pub fn new(version: i64) -> VersionInfo {
        VersionInfo {
            version,
            metadata: BTreeMap::new(),
            announced: false,
        }
    }

    /// An announced version, with its announcement's metadata: what an
    /// [`AnnouncementWatcher`] returns.
    pub fn announced(version: i64, metadata: BTreeMap<String, String>) -> VersionInfo {
        VersionInfo {
            version,
            metadata,
            announced: true,
        }
    }
}

/// Stops a refresh early ([`Consumer::refresh_with`]): a flag that any
/// thread may set, shared by its clones.
///
/// A token is cancelled once and stays cancelled; use a new token for the
/// next refresh.
#[derive(Clone, Debug, Default)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
}

impl CancelToken {
    /// A token that is not cancelled.
    pub fn new() -> CancelToken {
        CancelToken::default()
    }

    /// Cancels the refreshes this token was given to, and those it will be
    /// given to.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    /// Whether [`cancel`](CancelToken::cancel) was called.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

/// When a consumer that holds a state loads a snapshot instead of following
/// deltas: Java's `DoubleSnapshotConfig`. The default is Java's: double
/// snapshots allowed, at most 32 deltas per refresh, schema changes
/// ignored.
///
/// A double snapshot holds two copies of the data set for as long as it
/// loads, which is why a consumer may refuse it.
///
/// ```
/// use hollow_native::consumer::DoubleSnapshotConfig;
///
/// let mut config = DoubleSnapshotConfig::default();
/// config.allow_double_snapshot = false;
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DoubleSnapshotConfig {
    /// Lets a consumer that holds a state load a snapshot: when no deltas
    /// lead to the requested version, when they would take more than
    /// [`max_deltas_before_double_snapshot`](DoubleSnapshotConfig::max_deltas_before_double_snapshot),
    /// after a failed refresh, and on a schema change when
    /// [`double_snapshot_on_schema_change`](DoubleSnapshotConfig::double_snapshot_on_schema_change)
    /// is set. Without it, a consumer that holds a state follows deltas
    /// only, and a refresh it cannot complete with deltas leaves it at the
    /// furthest version they reach. A consumer with no state loads its first
    /// snapshot either way (Java's stays empty).
    pub allow_double_snapshot: bool,
    /// The most deltas one refresh applies from an existing state before it
    /// takes a snapshot instead.
    pub max_deltas_before_double_snapshot: usize,
    /// Loads a snapshot when the announced version's schema hash (the
    /// `hollow.schema.hash` entry of [`VersionInfo::metadata`]) differs from
    /// the current state's. Needs a watcher that reports metadata.
    pub double_snapshot_on_schema_change: bool,
}

impl Default for DoubleSnapshotConfig {
    fn default() -> DoubleSnapshotConfig {
        DoubleSnapshotConfig {
            allow_double_snapshot: true,
            max_deltas_before_double_snapshot: 32,
            double_snapshot_on_schema_change: false,
        }
    }
}

/// Identifies a listener registered with [`Consumer::add_listener`], to
/// remove it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ListenerId(u64);

/// A consumer's running metrics: Java's `HollowConsumerMetrics`, and its
/// failed transition counts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Metrics {
    /// Refreshes that completed.
    pub refreshes_succeeded: u64,
    /// Refreshes that failed (cancelled ones included).
    pub refreshes_failed: u64,
    /// The version of the current bundle, `None` before the first load.
    pub current_version: Option<i64>,
    /// The records of the current state, all types together.
    pub total_populated_ordinals: u64,
    /// When a refresh last succeeded.
    pub last_refresh_success: Option<SystemTime>,
    /// Snapshots that failed to load and are remembered as failed (Java's
    /// `getNumFailedSnapshotTransitions`).
    pub failed_snapshot_transitions: usize,
    /// Deltas that failed to apply and are remembered as failed (Java's
    /// `getNumFailedDeltaTransitions`).
    pub failed_delta_transitions: usize,
}

/// Receives a consumer's [`Metrics`] after every refresh that succeeds or
/// fails: Java's `HollowMetricsCollector<HollowConsumerMetrics>`. It runs on
/// the refreshing thread.
pub trait MetricsCollector: Send + Sync {
    /// Receives the metrics after a refresh.
    fn collect(&self, metrics: &Metrics);
}
