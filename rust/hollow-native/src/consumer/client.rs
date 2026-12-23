// SPDX-License-Identifier: Apache-2.0

//! The consumer, its builder and configuration, and its metrics.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::io::{self, Read};
use std::marker::PhantomData;
use std::panic;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock, Weak};
use std::thread;
use std::time::{Duration, SystemTime};

use super::bundle::{Registration, Slot};
use super::plan::{self, Planner, VERSION_NONE};
use super::{
    AnnouncementWatcher, Attach, Attachment, Blob, BlobRetriever, Bundle, Error, LATEST_VERSION,
    RefreshListener,
};
use crate::blob::Compressor;
use crate::blob::header_tags::SCHEMA_HASH;
use crate::index::{self, Updatable};
use crate::read::{self, ReadOptions, ReadState, TypeFilter};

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
/// [`attach_index`](Consumer::attach_index)) from code that runs for a
/// refresh (a [`RefreshListener`], a [`MetricsCollector`], an [`Attach`]
/// implementation) is a bug: it panics rather than deadlock.
///
/// ```
/// use hollow_native::consumer::{Consumer, FilesystemRetriever};
/// # use hollow_native::blob::Blob;
/// # let dir = std::env::temp_dir().join(format!("hollow-consumer-doc-{}", std::process::id()));
/// # std::fs::create_dir_all(&dir)?;
/// # let data = |name: &str| std::fs::read(format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR")));
/// # std::fs::write(dir.join("snapshot-1"), data("delta-model-snapshot-1.blob")?)?;
/// # std::fs::write(dir.join("delta-1-2"), data("delta-model-delta-1-2.blob")?)?;
/// # std::fs::write(dir.join("reversedelta-2-1"), data("delta-model-reversedelta-2-1.blob")?)?;
///
/// // `dir` holds snapshot-1, delta-1-2 and reversedelta-2-1.
/// let consumer = Consumer::builder(FilesystemRetriever::new(&dir)).build();
/// assert_eq!(consumer.current().version(), None);
///
/// let bundle = consumer.refresh_to(2)?; // snapshot-1, then delta-1-2
/// assert_eq!(bundle.version(), Some(2));
/// let movies = bundle.state().object_type("Movie").ok_or("no movies")?;
/// assert_eq!(movies.populated_ordinals().len(), 11);
///
/// consumer.refresh_to(1)?; // reversedelta-2-1
/// assert_eq!(consumer.current().version(), Some(1));
/// // A reader that took version 2 still reads it.
/// assert_eq!(bundle.state().object_type("Movie").map(|m| m.populated_ordinals().len()), Some(11));
/// # std::fs::remove_dir_all(&dir)?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct Consumer {
    inner: ConsumerInner,
}

/// The retriever, configuration, listeners, attachments, the current
/// bundle and the refresh lock.
struct ConsumerInner {
    /// Identifies the consumer to [`RefreshingThread`].
    id: u64,
    retriever: Box<dyn BlobRetriever>,
    watcher: Option<Box<dyn AnnouncementWatcher>>,
    read_options: ReadOptions,
    double_snapshot: DoubleSnapshotConfig,
    metrics_collector: Option<Box<dyn MetricsCollector>>,
    compressor: Option<Box<dyn Compressor>>,
    /// The bundle readers get, shared with the [`BundleReader`]s.
    current: Arc<CurrentBundle>,
    /// Serialises refreshes and attachment registration.
    refresh_lock: RefreshLock,
    /// The attachments, by slot: a dead weak pointer is a free slot.
    registrations: Mutex<Vec<Weak<Registration>>>,
    /// The listeners, copied on write: a refresh takes the list it starts
    /// with.
    listeners: Mutex<Arc<[RegisteredListener]>>,
    next_listener: AtomicU64,
    /// Whether the consumer has published a state, empty or not (Java's
    /// data holder exists).
    initialized: AtomicBool,
    force_double_snapshot: AtomicBool,
    failed: Mutex<FailedTransitions>,
    metrics: Mutex<Metrics>,
    /// Set, and its condition variable notified, once a refresh succeeds.
    loaded: Mutex<bool>,
    loaded_changed: Condvar,
}

/// The current bundle and its generation, shared by a consumer and its
/// [`BundleReader`]s.
struct CurrentBundle {
    /// The bundle. The lock is held only to clone or swap the pointer.
    bundle: RwLock<Arc<Bundle>>,
    /// The number of bundles published before this one: changed only with
    /// `bundle`'s write lock held, so that read under its read lock it is
    /// the generation of the bundle read with it.
    generation: AtomicU64,
}

impl CurrentBundle {
    /// The bundle and its generation.
    fn get(&self) -> (Arc<Bundle>, u64) {
        let bundle = self.bundle.read().unwrap_or_else(PoisonError::into_inner);
        (Arc::clone(&bundle), self.generation.load(Ordering::Relaxed))
    }

    /// Makes `bundle` current; returns the bundle it replaces, for the
    /// caller to drop after the lock is released.
    fn replace(&self, bundle: Arc<Bundle>) -> Arc<Bundle> {
        let mut current = self.bundle.write().unwrap_or_else(PoisonError::into_inner);
        let replaced = std::mem::replace(&mut *current, bundle);
        // Release: a reader that sees the new generation finds the new
        // bundle under the lock.
        self.generation.fetch_add(1, Ordering::Release);
        replaced
    }
}

/// A per-thread reader of a [`Consumer`]'s current bundle, for hot paths
/// that take the current bundle for every small unit of work: what
/// [`Consumer::reader`] returns.
///
/// [`Consumer::current`] clones a shared pointer under a shared lock on
/// every call; from several threads at a high rate, they contend on the
/// lock's and the pointer's reference counts, and each call slows down as
/// threads are added. A reader instead keeps the bundle it last returned
/// and the generation it was published at, and
/// [`current`](BundleReader::current) reads the consumer's generation (one
/// atomic load of memory that changes only when a bundle is published) and
/// returns its own bundle when it has not moved; only after a refresh does
/// it take the lock, once, to catch up.
///
/// Measured on the performance comparison's dataset (4 CPUs, heavily
/// loaded): `Consumer::current` takes 11 ns from one thread, but four
/// threads together made fewer calls than one (about 100 against 335
/// million in 4 s), with a p99 of 2.4 microseconds; `BundleReader::current`
/// takes 0.7 ns (p99 1.4 ns) and scales, refreshes on another thread
/// included.
///
/// A reader is owned (it shares the consumer's current bundle, not the
/// consumer), `Send`, and meant for one thread: give each worker thread its
/// own, made once. It keeps the bundle it last returned alive until its next
/// call, so the memory of a replaced version is freed only once every
/// reader has moved on: drop a reader that goes idle for long. Use
/// [`Consumer::current`] for occasional reads, and a reader where the
/// current bundle is taken per request on many threads.
///
/// ```no_run
/// use std::sync::Arc;
///
/// use hollow_native::consumer::{Consumer, FilesystemRetriever};
///
/// let consumer = Arc::new(Consumer::builder(FilesystemRetriever::new("/data/movies")).build());
/// let workers: Vec<_> = (0..4)
///     .map(|_| {
///         let mut reader = consumer.reader();
///         std::thread::spawn(move || {
///             for _request in 0..1_000_000 {
///                 // One atomic load, unless a new version was published.
///                 let bundle = reader.current();
///                 let _ = bundle.state();
///             }
///         })
///     })
///     .collect();
/// for worker in workers {
///     worker.join().unwrap();
/// }
/// ```
#[derive(Clone)]
pub struct BundleReader {
    shared: Arc<CurrentBundle>,
    bundle: Arc<Bundle>,
    generation: u64,
}

impl BundleReader {
    /// The consumer's current bundle, as [`Consumer::current`] returns it,
    /// borrowed from the reader: it is the bundle the reader last returned
    /// unless the consumer has published another since.
    #[inline]
    pub fn current(&mut self) -> &Arc<Bundle> {
        if self.shared.generation.load(Ordering::Acquire) != self.generation {
            (self.bundle, self.generation) = self.shared.get();
        }
        &self.bundle
    }
}

impl fmt::Debug for BundleReader {
    /// The version and generation of the bundle the reader holds.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BundleReader")
            .field("version", &self.bundle.version())
            .field("generation", &self.generation)
            .finish()
    }
}

/// A listener and the id that removes it.
struct RegisteredListener {
    id: u64,
    listener: Arc<dyn RefreshListener>,
}

/// Locks `m`, ignoring poison: every value these mutexes guard is updated
/// in one step, so a panic elsewhere leaves it consistent.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Consumer {
    /// Starts configuring a consumer that reads blobs through `retriever`
    /// (Java's `HollowConsumer.withBlobRetriever`).
    pub fn builder(retriever: impl BlobRetriever + 'static) -> ConsumerBuilder {
        ConsumerBuilder {
            retriever: Box::new(retriever),
            watcher: None,
            read_options: ReadOptions::new(),
            double_snapshot: DoubleSnapshotConfig::default(),
            listeners: Vec::new(),
            metrics_collector: None,
            compressor: None,
        }
    }

    /// The current bundle: the version the consumer last published, its
    /// state and its attachments (Java's `getStateEngine`,
    /// `getCurrentVersionId` and `getAPI` together).
    ///
    /// Until the first version is loaded, the bundle has no version and
    /// an empty state. Once loaded, it stays current if
    /// [`AnnouncementWatcher::latest`] returns `None`.
    ///
    /// It does not wait for a refresh in progress: the lock it takes is
    /// held only to clone a pointer. Take it once per unit of work, such as
    /// a request, and read one consistent version through it.
    ///
    /// Each call clones a shared pointer under a shared lock: about ten
    /// nanoseconds from one thread, but threads that call it at a high rate
    /// at the same time contend on the lock's and the pointer's counters.
    /// A thread that takes the current bundle for every small unit of work
    /// keeps a [`reader`](Consumer::reader) instead.
    pub fn current(&self) -> Arc<Bundle> {
        self.inner.current.get().0
    }

    /// A reader of the current bundle for one thread's hot path: it keeps
    /// the bundle it last returned, and its
    /// [`current`](BundleReader::current) reads one shared counter, without
    /// a lock or a write to shared memory, unless a new bundle was
    /// published since. See [`BundleReader`].
    pub fn reader(&self) -> BundleReader {
        let (bundle, generation) = self.inner.current.get();
        BundleReader {
            shared: Arc::clone(&self.inner.current),
            bundle,
            generation,
        }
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
    ///
    /// # Panics
    ///
    /// When called from code that runs for a refresh (see [`Consumer`]).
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
    ///
    /// # Panics
    ///
    /// When called from code that runs for a refresh (see [`Consumer`]).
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
    /// [`Bundle::version`] with the target to tell). Moving down, it
    /// follows reverse deltas while above the target, as Java's does, so it
    /// may stop at the lowest version they reach. With double snapshots
    /// disallowed, "reaches" means through deltas from the current version,
    /// so the consumer may stay where it is. A refresh to the current
    /// version does nothing and tells no listener.
    ///
    /// If the newest eligible snapshot and its deltas fall short of a
    /// specific target, the planner checks up to 32 older snapshots for a
    /// chain that gets closer. A refresh to [`LATEST_VERSION`] uses the
    /// newest snapshot alone as the starting point of a snapshot plan.
    ///
    /// One bundle is published per refresh, for the version it ends on,
    /// even when the plan crosses several versions: attachments are built
    /// once, not once per delta.
    ///
    /// # Cancellation
    ///
    /// `cancel` is checked while waiting for a refresh in progress, before
    /// each lookup and transition, on every read of a blob, and before the
    /// attachments are built for the state reached, so a refresh stops
    /// within one read buffer of a cancellation (or one attachment build,
    /// once the blobs are read). A cancelled
    /// refresh returns [`Error::Cancelled`] and publishes nothing: the
    /// consumer stays at the bundle it had. A cancellation is not a failure
    /// of the blob being read: it is not remembered as a failed transition,
    /// and does not make the next refresh load a snapshot.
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
    /// When called from code that runs for a refresh (see [`Consumer`]).
    pub fn refresh_with(
        &self,
        target: RefreshTarget,
        cancel: &CancelToken,
    ) -> Result<Arc<Bundle>, Error> {
        self.refresh_target(target, cancel, true)
    }

    /// The follower also takes the refresh lock before reading the
    /// announcement. A poll with no announcement leaves even a new
    /// consumer alone, whereas a manual refresh initializes an empty state.
    pub(super) fn refresh_target(
        &self,
        target: RefreshTarget,
        cancel: &CancelToken,
        initialize_empty: bool,
    ) -> Result<Arc<Bundle>, Error> {
        let inner = &self.inner;
        RefreshingThread::check(inner.id, "refresh");
        let _lock = inner.refresh_lock.lock(Some(cancel))?;
        let _refreshing = RefreshingThread::enter(inner.id);
        let info = match target {
            RefreshTarget::Version(info) => info,
            RefreshTarget::Announced => match &inner.watcher {
                None => VersionInfo::new(LATEST_VERSION),
                Some(watcher) => match watcher.latest().map_err(|err| self.watch_failed(err))? {
                    Some(info) => info,
                    // A missing announcement is no request to move backwards.
                    None if !initialize_empty || inner.initialized.load(Ordering::Acquire) => {
                        return Ok(self.current());
                    }
                    None => VersionInfo::announced(VERSION_NONE, BTreeMap::new()),
                },
            },
        };
        self.update_to(info, cancel)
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
    /// A refresh builds the values of its bundle after it has applied its
    /// plan, each attachment independently of the others: in parallel,
    /// on up to [`ReadOptions::max_threads`] threads (the refreshing one
    /// included), when there are several. Dropping every clone of the
    /// handle detaches the value: later bundles no longer build it.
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
    /// When called from code that runs for a refresh (see [`Consumer`]).
    #[must_use = "dropping the handle detaches the value at once"]
    pub fn attach<A: Attach>(&self, attachment: A) -> Attachment<A::Value> {
        let inner = &self.inner;
        RefreshingThread::check(inner.id, "attach");
        let _lock = inner
            .refresh_lock
            .lock(None)
            .expect("waiting without a cancel token never gives up");
        let _refreshing = RefreshingThread::enter(inner.id);
        let registration = {
            let mut registrations = lock(&inner.registrations);
            let slot = registrations
                .iter()
                .position(|r| r.strong_count() == 0)
                .unwrap_or(registrations.len());
            let registration = Arc::new(Registration::new(slot, Box::new(attachment)));
            if slot == registrations.len() {
                registrations.push(Arc::downgrade(&registration));
            } else {
                registrations[slot] = Arc::downgrade(&registration);
            }
            registration
        };
        let current = self.current();
        if current.version().is_some() {
            let value = registration.attach.build_erased(current.state());
            let mut slots = current.slots().to_vec();
            if slots.len() <= registration.slot {
                slots.resize(registration.slot + 1, None);
            }
            slots[registration.slot] = Some(Slot {
                registration: registration.id,
                value,
            });
            self.publish(Bundle::new(
                current.version(),
                current.state().clone(),
                slots.into_boxed_slice(),
            ));
        }
        Attachment::new(registration)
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
    ///     .attach_index(|state| HashIndex::new(state, "Movie", ["actors.element.actorId"]));
    /// # }
    /// ```
    ///
    /// # Panics
    ///
    /// When called from code that runs for a refresh (see [`Consumer`]).
    #[must_use = "dropping the handle detaches the index at once"]
    pub fn attach_index<I, F>(&self, build: F) -> Attachment<I>
    where
        I: Updatable,
        F: Fn(&ReadState) -> Result<I, index::Error> + Send + Sync + 'static,
    {
        self.attach(IndexAttach {
            build,
            index: PhantomData,
        })
    }

    /// Registers a listener, told of every refresh from the next one on,
    /// after the listeners registered before it; returns the id that
    /// removes it ([`remove_listener`](Consumer::remove_listener)). Java's
    /// `addRefreshListener`; adding the same listener twice registers it
    /// twice. It may be called from a listener.
    pub fn add_listener(&self, listener: impl RefreshListener + 'static) -> ListenerId {
        let id = self.inner.next_listener.fetch_add(1, Ordering::Relaxed);
        let mut listeners = lock(&self.inner.listeners);
        let mut list: Vec<RegisteredListener> = listeners
            .iter()
            .map(|l| RegisteredListener {
                id: l.id,
                listener: Arc::clone(&l.listener),
            })
            .collect();
        list.push(RegisteredListener {
            id,
            listener: Arc::new(listener),
        });
        *listeners = list.into();
        ListenerId(id)
    }

    /// Unregisters the listener `id` names, from the next refresh on (Java's
    /// `removeRefreshListener`). Returns whether it was registered. It may
    /// be called from a listener.
    pub fn remove_listener(&self, id: ListenerId) -> bool {
        let mut listeners = lock(&self.inner.listeners);
        if !listeners.iter().any(|l| l.id == id.0) {
            return false;
        }
        let list: Vec<RegisteredListener> = listeners
            .iter()
            .filter(|l| l.id != id.0)
            .map(|l| RegisteredListener {
                id: l.id,
                listener: Arc::clone(&l.listener),
            })
            .collect();
        *listeners = list.into();
        true
    }

    /// Makes the next refresh load a snapshot rather than follow deltas, if
    /// double snapshots are allowed (Java's `forceDoubleSnapshotNextUpdate`).
    pub fn force_double_snapshot_next_update(&self) {
        self.inner
            .force_double_snapshot
            .store(true, Ordering::Release);
    }

    /// Forgets the transitions that failed, so that plans including them are
    /// tried again (Java's `clearFailedTransitions`).
    pub fn clear_failed_transitions(&self) {
        let mut failed = lock(&self.inner.failed);
        failed.snapshots.clear();
        failed.deltas.clear();
    }

    /// The consumer's running metrics (Java's `getMetrics`), as the metrics
    /// collector last received them, with the current version and failed
    /// transition counts as they are now.
    pub fn metrics(&self) -> Metrics {
        let mut metrics = lock(&self.inner.metrics).clone();
        metrics.current_version = self.current().version();
        let failed = lock(&self.inner.failed);
        metrics.failed_snapshot_transitions = failed.snapshots.len();
        metrics.failed_delta_transitions = failed.deltas.len();
        metrics
    }

    /// Waits until the consumer has published its first version, for at
    /// most `timeout`, and returns whether it has (Java's `getInitialLoad`,
    /// as a blocking wait): a readiness check for a service whose
    /// [`Follower`](super::Follower) does the loading. Readers can use the
    /// version as soon as it is published, even while the success listeners
    /// or metrics collector are still running.
    pub fn wait_for_initial_load(&self, timeout: Duration) -> bool {
        let inner = &self.inner;
        let loaded = lock(&inner.loaded);
        let (loaded, _) = inner
            .loaded_changed
            .wait_timeout_while(loaded, timeout, |loaded| !*loaded)
            .unwrap_or_else(PoisonError::into_inner);
        *loaded
    }

    /// Java's `HollowClientUpdater.updateTo`; the caller holds the refresh
    /// lock.
    fn update_to(&self, info: VersionInfo, cancel: &CancelToken) -> Result<Arc<Bundle>, Error> {
        let inner = &self.inner;
        let current = self.current();
        let current_version = current.version().unwrap_or(VERSION_NONE);
        let requested = info.version;
        if requested == current_version {
            if requested == VERSION_NONE && !inner.initialized.load(Ordering::Acquire) {
                // Nothing announced yet: start from the empty state, as
                // Java does, and load a snapshot next time.
                inner.initialized.store(true, Ordering::Release);
                inner.force_double_snapshot.store(true, Ordering::Release);
                return Ok(self.publish_state(&current, None, ReadState::empty()));
            }
            return Ok(current);
        }

        let listeners = Arc::clone(&lock(&inner.listeners));
        let listeners = Listeners(&listeners);
        listeners.each(|l| l.version_detected(&info));
        let before = current.version();
        listeners.each(|l| l.refresh_started(before, requested));
        let fail = |error: Error| self.fail(&listeners, before, requested, error);

        let planner = Planner {
            retriever: &*inner.retriever,
            max_deltas: inner.double_snapshot.max_deltas_before_double_snapshot,
            cancel,
        };
        let allow_snapshot = inner.double_snapshot.allow_double_snapshot;
        let plan = if self.should_create_snapshot_plan(&current, &info) {
            planner.snapshot_plan(requested)
        } else {
            planner.plan(current_version, requested, allow_snapshot)
        };
        let plan = plan.map_err(fail)?;
        listeners.each(|l| l.transitions_planned(before, requested, &plan));

        if plan.is_empty() {
            return Err(fail(Error::NoUpdatePlan { requested }));
        }
        let destination = plan::destination(&plan, current_version);
        if destination == current_version {
            return Ok(current);
        }

        let state = if plan::is_snapshot_plan(&plan) {
            // A snapshot plan from a state is planned only when double
            // snapshots are allowed; from no state (or the empty state),
            // the first snapshot is loaded either way.
            self.apply_snapshot_plan(&plan, cancel, &listeners)
                .map_err(fail)?
        } else {
            match self.apply_delta_plan(&current, &plan, cancel, &listeners) {
                Ok(state) => state,
                Err(failure) => {
                    if let (Some((version, state)), false) =
                        (failure.reached, cancel.is_cancelled())
                    {
                        // Java stays on the last version a delta plan
                        // reached; so does the consumer, with its
                        // attachments.
                        self.publish_state(&current, Some(version), state);
                    }
                    return Err(fail(failure.error));
                }
            }
        };

        // The attachments may take longer than the blobs did: a refresh
        // cancelled by now publishes nothing either.
        if cancel.is_cancelled() {
            return Err(fail(Error::Cancelled));
        }
        if plan::is_snapshot_plan(&plan) {
            inner.force_double_snapshot.store(false, Ordering::Release);
        }
        let bundle = self.publish_state(&current, Some(destination), state);
        inner.initialized.store(true, Ordering::Release);
        // A callback can panic after publication. A follower on this
        // version won't retry the refresh, so signal readiness first.
        *lock(&inner.loaded) = true;
        inner.loaded_changed.notify_all();
        listeners.each(|l| l.refresh_successful(before, bundle.version(), requested));
        self.record_metrics(true);
        Ok(bundle)
    }

    /// Tells listeners and metrics of a failed refresh, and makes the next
    /// one a double snapshot unless it was cancelled.
    fn fail(
        &self,
        listeners: &Listeners<'_>,
        before: Option<i64>,
        requested: i64,
        error: Error,
    ) -> Error {
        if !matches!(error, Error::Cancelled) {
            self.inner
                .force_double_snapshot
                .store(true, Ordering::Release);
        }
        let after = self.current().version();
        listeners.each(|l| l.refresh_failed(before, after, requested, &error));
        self.record_metrics(false);
        error
    }

    /// Java's `shouldCreateSnapshotPlan`: from no state, after a failure
    /// (when double snapshots are allowed), and on an announced schema
    /// change.
    fn should_create_snapshot_plan(&self, current: &Bundle, info: &VersionInfo) -> bool {
        let config = &self.inner.double_snapshot;
        if current.version().is_none()
            || (self.inner.force_double_snapshot.load(Ordering::Acquire)
                && config.allow_double_snapshot)
        {
            return true;
        }
        if !config.double_snapshot_on_schema_change || !config.allow_double_snapshot {
            return false;
        }
        let Some(incoming) = info.metadata.get(SCHEMA_HASH) else {
            return false;
        };
        // A filtered state holds only some of the producer's schemas, which
        // never hash to the announced value: compare with the producer's
        // hash, recorded in the header of the last blob applied, instead.
        let filtered = *self.inner.read_options.type_filter() != TypeFilter::default();
        let recorded = filtered
            .then(|| current.state().header_tags().get(SCHEMA_HASH).cloned())
            .flatten();
        let current_hash = recorded.unwrap_or_else(|| {
            crate::schema::schema_hash(current.state().types().iter().map(|t| t.schema()))
                .to_string()
        });
        current_hash != *incoming
    }

    /// Loads the snapshot of `plan` and applies its deltas; Java's
    /// `HollowDataHolder.applySnapshotPlan`.
    fn apply_snapshot_plan(
        &self,
        plan: &[Blob],
        cancel: &CancelToken,
        listeners: &Listeners<'_>,
    ) -> Result<ReadState, Error> {
        self.refuse_known_failures(plan)?;
        let (&snapshot, deltas) = plan.split_first().expect("a snapshot plan is not empty");
        let mut state = self.load(snapshot, cancel, |reader| {
            self.inner.read_options.read_snapshot(reader)
        })?;
        listeners.each(|l| l.blob_loaded(&snapshot));
        listeners.each(|l| l.snapshot_applied(snapshot.to_version(), &state));
        for &delta in deltas {
            state = self.apply_delta(&state, delta, cancel, listeners, true)?;
        }
        let version = plan::destination(plan, snapshot.to_version());
        listeners.each(|l| l.snapshot_update_occurred(version, &state));
        Ok(state)
    }

    /// Applies the deltas of `plan` to the current state; Java's
    /// `applyDeltaOnlyPlan`. A failure reports the last state reached.
    fn apply_delta_plan(
        &self,
        current: &Bundle,
        plan: &[Blob],
        cancel: &CancelToken,
        listeners: &Listeners<'_>,
    ) -> Result<ReadState, Box<Failure>> {
        self.refuse_known_failures(plan).map_err(|error| {
            Box::new(Failure {
                error,
                reached: None,
            })
        })?;
        let mut state = current.state().clone();
        let mut reached = None;
        for &delta in plan {
            match self.apply_delta(&state, delta, cancel, listeners, false) {
                Ok(next) => {
                    state = next;
                    reached = Some(delta.to_version());
                }
                Err(error) => {
                    return Err(Box::new(Failure {
                        error,
                        reached: reached.map(|version| (version, state)),
                    }));
                }
            }
        }
        Ok(state)
    }

    /// Applies one delta or reverse delta and tells listeners; Java's
    /// `applyDeltaTransition`.
    fn apply_delta(
        &self,
        state: &ReadState,
        delta: Blob,
        cancel: &CancelToken,
        listeners: &Listeners<'_>,
        in_snapshot_plan: bool,
    ) -> Result<ReadState, Error> {
        let next = self.load(delta, cancel, |reader| state.apply_delta(reader))?;
        let (from, to) = (
            delta.from_version().unwrap_or(VERSION_NONE),
            delta.to_version(),
        );
        listeners.each(|l| l.blob_loaded(&delta));
        listeners.each(|l| {
            if !in_snapshot_plan {
                l.delta_update_occurred(to, &next);
            }
            l.delta_applied(from, to, &next);
        });
        Ok(next)
    }

    /// Fails a plan with a transition that failed before, while double
    /// snapshots are allowed (Java's "Update plan contains known failing
    /// transition").
    fn refuse_known_failures(&self, plan: &[Blob]) -> Result<(), Error> {
        if !self.inner.double_snapshot.allow_double_snapshot {
            return Ok(());
        }
        let failed = lock(&self.inner.failed);
        match plan.iter().find(|b| failed.contains(b)) {
            Some(&blob) => Err(Error::KnownFailedTransition { blob }),
            None => Ok(()),
        }
    }

    /// Opens `blob` through the retriever (and the decompressor), with
    /// reads that stop once `cancel` is cancelled, and reads it with
    /// `read`. A failure that is not a cancellation is remembered as a
    /// failed transition.
    fn load<T>(
        &self,
        blob: Blob,
        cancel: &CancelToken,
        read: impl FnOnce(&mut dyn Read) -> Result<T, read::Error>,
    ) -> Result<T, Error> {
        let inner = &self.inner;
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let failed = |error: Error| {
            if cancel.is_cancelled() {
                return Error::Cancelled;
            }
            lock(&inner.failed).mark(blob);
            error
        };
        let source = inner
            .retriever
            .open(&blob)
            .map_err(|source| failed(Error::Open { blob, source }))?;
        let source: Box<dyn Read + Send + '_> = Box::new(Cancellable {
            inner: source,
            cancel,
        });
        let mut reader = match &inner.compressor {
            None => source,
            Some(compressor) => compressor.decompress(source).map_err(|err| {
                failed(Error::Read {
                    blob,
                    source: read::Error::Decode(err.into()),
                })
            })?,
        };
        let value = read(&mut reader).map_err(|source| failed(Error::Read { blob, source }))?;
        // Read on to the stream's end, which a retriever's reader may wait
        // for (a caching one saves the blob then): a blob has nothing after
        // its data, so a stream that is not over within DRAIN_LIMIT more
        // bytes is not read further, rather than hanging the refresh.
        let _ = io::copy(&mut (&mut reader).take(DRAIN_LIMIT), &mut io::sink());
        Ok(value)
    }

    /// Builds the attachments for `state`, from `previous`'s values, and
    /// publishes the bundle.
    fn publish_state(
        &self,
        previous: &Bundle,
        version: Option<i64>,
        state: ReadState,
    ) -> Arc<Bundle> {
        let attachments = self.build_attachments(previous, &state);
        self.publish(Bundle::new(version, state, attachments))
    }

    /// Makes `bundle` current. The bundle it replaces is dropped after the
    /// lock is released: freeing a state is not done under it.
    fn publish(&self, bundle: Bundle) -> Arc<Bundle> {
        let bundle = Arc::new(bundle);
        let replaced = self.inner.current.replace(Arc::clone(&bundle));
        drop(replaced);
        bundle
    }

    /// The value of every live attachment for `state`: updated from its
    /// value in `previous`, or built. Attachments are independent, so
    /// several are built on several threads.
    fn build_attachments(&self, previous: &Bundle, state: &ReadState) -> Box<[Option<Slot>]> {
        let inner = &self.inner;
        let (registrations, len) = {
            let registrations = lock(&inner.registrations);
            let live: Vec<Arc<Registration>> =
                registrations.iter().filter_map(Weak::upgrade).collect();
            (live, registrations.len())
        };
        let build = |registration: &Registration| -> Slot {
            let previous_value = match previous.slots().get(registration.slot) {
                Some(Some(slot)) if slot.registration == registration.id => {
                    slot.value.as_ref().ok()
                }
                _ => None,
            };
            let value = match previous_value {
                Some(value) => registration
                    .attach
                    .update_erased(&**value, previous.state(), state),
                None => registration.attach.build_erased(state),
            };
            Slot {
                registration: registration.id,
                value,
            }
        };
        let mut slots: Vec<Option<Slot>> = vec![None; len];
        let workers = inner.read_options.threads().min(registrations.len());
        if workers <= 1 {
            for registration in &registrations {
                slots[registration.slot] = Some(build(registration));
            }
            return slots.into_boxed_slice();
        }
        // Each worker takes the next attachment until none is left; the
        // refreshing thread is one of them.
        let next = AtomicUsize::new(0);
        let work = || {
            let mut built = Vec::new();
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(registration) = registrations.get(i) else {
                    return built;
                };
                built.push((registration.slot, build(registration)));
            }
        };
        thread::scope(|scope| {
            let helpers: Vec<_> = (1..workers)
                .map(|_| {
                    scope.spawn(|| {
                        let _refreshing = RefreshingThread::enter(inner.id);
                        work()
                    })
                })
                .collect();
            let mut built = work();
            for helper in helpers {
                match helper.join() {
                    Ok(more) => built.extend(more),
                    Err(panic) => panic::resume_unwind(panic),
                }
            }
            for (slot, value) in built {
                slots[slot] = Some(value);
            }
        });
        slots.into_boxed_slice()
    }

    /// Tells listeners and metrics that the announcement watcher failed
    /// with `err`, and returns it as an [`Error::Watcher`].
    fn watch_failed(&self, err: io::Error) -> Error {
        let error = Error::Watcher(err);
        let metrics = {
            let mut metrics = lock(&self.inner.metrics);
            metrics.failed_watches += 1;
            metrics.clone()
        };
        let listeners = Arc::clone(&lock(&self.inner.listeners));
        Listeners(&listeners).each(|l| l.watch_failed(&error));
        if let Some(collector) = &self.inner.metrics_collector {
            collector.collect(&metrics);
        }
        error
    }

    /// Counts a panic a follower caught from a refresh.
    pub(super) fn follower_panicked(&self) {
        lock(&self.inner.metrics).follower_panics += 1;
    }

    /// Records a refresh's outcome in the metrics and passes them on.
    fn record_metrics(&self, succeeded: bool) {
        let inner = &self.inner;
        let current = self.current();
        let metrics = {
            let mut metrics = lock(&inner.metrics);
            if succeeded {
                metrics.refreshes_succeeded += 1;
                metrics.last_refresh_success = Some(SystemTime::now());
            } else {
                metrics.refreshes_failed += 1;
            }
            metrics.current_version = current.version();
            metrics.total_populated_ordinals = current
                .state()
                .types()
                .iter()
                .map(|t| t.populated_ordinals().len() as u64)
                .sum();
            let failed = lock(&inner.failed);
            metrics.failed_snapshot_transitions = failed.snapshots.len();
            metrics.failed_delta_transitions = failed.deltas.len();
            metrics.clone()
        };
        if let Some(collector) = &inner.metrics_collector {
            collector.collect(&metrics);
        }
    }
}

impl fmt::Debug for Consumer {
    /// The current version and the configuration, not the data.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let inner = &self.inner;
        f.debug_struct("Consumer")
            .field("version", &self.current().version())
            .field("announcement_watcher", &inner.watcher.is_some())
            .field("read_options", &inner.read_options)
            .field("double_snapshot", &inner.double_snapshot)
            .field("listeners", &lock(&inner.listeners).len())
            .field("compressor", &inner.compressor.is_some())
            .finish_non_exhaustive()
    }
}

/// Why a delta plan failed, and the last version and state it reached
/// before the failure, if any. Returned boxed: it is large, and the
/// success path should not pay for it.
struct Failure {
    error: Error,
    reached: Option<(i64, ReadState)>,
}

/// The listeners of one refresh.
struct Listeners<'a>(&'a [RegisteredListener]);

impl Listeners<'_> {
    /// Tells every listener, in registration order.
    fn each(&self, mut tell: impl FnMut(&dyn RefreshListener)) {
        for l in self.0 {
            tell(&*l.listener);
        }
    }
}

/// The transitions that failed (Java's `FailedTransitionTracker`).
#[derive(Default)]
struct FailedTransitions {
    /// The versions of snapshots that failed.
    snapshots: HashSet<i64>,
    /// The (from, to) versions of deltas and reverse deltas that failed.
    deltas: HashSet<(i64, i64)>,
}

impl FailedTransitions {
    fn mark(&mut self, blob: Blob) {
        match blob.from_version() {
            None => self.snapshots.insert(blob.to_version()),
            Some(from) => self.deltas.insert((from, blob.to_version())),
        };
    }

    fn contains(&self, blob: &Blob) -> bool {
        match blob.from_version() {
            None => self.snapshots.contains(&blob.to_version()),
            Some(from) => self.deltas.contains(&(from, blob.to_version())),
        }
    }
}

/// A blob's reader that fails once its refresh is cancelled: Go's
/// `ctxReadCloser`. Blobs are read through large buffers, so the check is
/// cheap.
struct Cancellable<'a> {
    inner: Box<dyn Read + Send>,
    cancel: &'a CancelToken,
}

impl Read for Cancellable<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::other("refresh cancelled"));
        }
        self.inner.read(buf)
    }
}

/// The [`Attach`] of [`Consumer::attach_index`].
struct IndexAttach<I, F> {
    build: F,
    index: PhantomData<fn() -> I>,
}

impl<I, F> Attach for IndexAttach<I, F>
where
    I: Updatable,
    F: Fn(&ReadState) -> Result<I, index::Error> + Send + Sync + 'static,
{
    type Value = I;
    type Error = index::Error;

    fn build(&self, state: &ReadState) -> Result<I, index::Error> {
        (self.build)(state)
    }

    fn update(&self, previous: &I, _: &ReadState, state: &ReadState) -> Result<I, index::Error> {
        previous.updated(state)
    }
}

/// How far past a blob's data the consumer reads its stream, for the
/// stream's end (see `Consumer::load`): a compressed stream may end with a
/// few bytes of trailer.
const DRAIN_LIMIT: u64 = 64 << 10;

/// The refresh lock: one refresh (or registration) at a time, waited for
/// with an optional cancel token.
#[derive(Default)]
struct RefreshLock {
    busy: Mutex<bool>,
    freed: Condvar,
}

/// How often a refresh waiting for the lock with a cancel token checks it.
const CANCEL_POLL: Duration = Duration::from_millis(10);

impl RefreshLock {
    /// Waits for the lock; gives up with [`Error::Cancelled`] when `cancel`
    /// is cancelled first.
    fn lock(&self, cancel: Option<&CancelToken>) -> Result<RefreshGuard<'_>, Error> {
        let mut busy = lock(&self.busy);
        while *busy {
            busy = match cancel {
                None => self
                    .freed
                    .wait(busy)
                    .unwrap_or_else(PoisonError::into_inner),
                Some(cancel) => {
                    if cancel.is_cancelled() {
                        return Err(Error::Cancelled);
                    }
                    self.freed
                        .wait_timeout(busy, CANCEL_POLL)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
            };
        }
        *busy = true;
        Ok(RefreshGuard { lock: self })
    }
}

/// Holds the refresh lock; releases it when dropped, a panic included.
struct RefreshGuard<'a> {
    lock: &'a RefreshLock,
}

impl Drop for RefreshGuard<'_> {
    fn drop(&mut self) {
        *lock(&self.lock.busy) = false;
        self.lock.freed.notify_one();
    }
}

thread_local! {
    /// The consumers for which this thread is refreshing (or registering
    /// an attachment): a call from it that waits for their refresh lock
    /// would wait for itself.
    static REFRESHING: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

/// Marks the current thread as running a refresh of one consumer, until
/// dropped.
struct RefreshingThread(u64);

impl RefreshingThread {
    fn enter(consumer: u64) -> RefreshingThread {
        REFRESHING.with(|r| r.borrow_mut().push(consumer));
        RefreshingThread(consumer)
    }

    /// Panics when the current thread runs a refresh of `consumer`: `what`
    /// would wait for itself.
    fn check(consumer: u64, what: &str) {
        if REFRESHING.with(|r| r.borrow().contains(&consumer)) {
            panic!(
                "Consumer::{what} called from a listener, metrics collector or attachment builder \
                 of the same consumer: it would wait for the refresh that called it"
            );
        }
    }
}

impl Drop for RefreshingThread {
    fn drop(&mut self) {
        REFRESHING.with(|r| {
            let mut r = r.borrow_mut();
            if let Some(i) = r.iter().rposition(|&c| c == self.0) {
                r.remove(i);
            }
        });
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
        static NEXT_CONSUMER: AtomicU64 = AtomicU64::new(1);
        let listeners: Arc<[RegisteredListener]> = self
            .listeners
            .into_iter()
            .zip(0..)
            .map(|(listener, id)| RegisteredListener { id, listener })
            .collect();
        let next_listener = listeners.len() as u64;
        Consumer {
            inner: ConsumerInner {
                id: NEXT_CONSUMER.fetch_add(1, Ordering::Relaxed),
                retriever: self.retriever,
                watcher: self.watcher,
                read_options: self.read_options,
                double_snapshot: self.double_snapshot,
                metrics_collector: self.metrics_collector,
                compressor: self.compressor,
                current: Arc::new(CurrentBundle {
                    bundle: RwLock::new(Arc::new(Bundle::new(
                        None,
                        ReadState::empty(),
                        Box::new([]),
                    ))),
                    generation: AtomicU64::new(0),
                }),
                refresh_lock: RefreshLock::default(),
                registrations: Mutex::new(Vec::new()),
                listeners: Mutex::new(listeners),
                next_listener: AtomicU64::new(next_listener),
                initialized: AtomicBool::new(false),
                force_double_snapshot: AtomicBool::new(false),
                failed: Mutex::new(FailedTransitions::default()),
                metrics: Mutex::new(Metrics::default()),
                loaded: Mutex::new(false),
                loaded_changed: Condvar::new(),
            },
        }
    }
}

impl fmt::Debug for ConsumerBuilder {
    /// The configuration, without the trait objects' contents.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConsumerBuilder")
            .field("announcement_watcher", &self.watcher.is_some())
            .field("read_options", &self.read_options)
            .field("double_snapshot", &self.double_snapshot)
            .field("listeners", &self.listeners.len())
            .field("metrics_collector", &self.metrics_collector.is_some())
            .field("compressor", &self.compressor.is_some())
            .finish()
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
    /// Times the announcement watcher failed
    /// ([`RefreshListener::watch_failed`]).
    pub failed_watches: u64,
    /// Panics a [`Follower`](super::Follower) caught from a refresh (from a
    /// listener, a metrics collector or an attachment builder). The
    /// follower keeps following; the consumer stays on its bundle.
    pub follower_panics: u64,
}

/// Receives a consumer's [`Metrics`] after every refresh that succeeds or
/// fails: Java's `HollowMetricsCollector<HollowConsumerMetrics>`. It runs on
/// the refreshing thread.
pub trait MetricsCollector: Send + Sync {
    /// Receives the metrics after a refresh.
    fn collect(&self, metrics: &Metrics);
}
