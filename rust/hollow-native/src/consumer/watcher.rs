// SPDX-License-Identifier: Apache-2.0

//! Announcement watchers, and following announcements in the background.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::{CancelToken, Consumer, RefreshTarget, VersionInfo};
use crate::blob::read_announcement;

/// Reports the version consumers should be on: Java's
/// `HollowConsumer.AnnouncementWatcher`.
///
/// [`Consumer::refresh`] asks it for the version to move to. It may be the
/// announced version, or a pinned one (Hollow's *pinning*: a watcher that
/// reads a pinned version next to the announced one reports it instead,
/// and consumers move back to it along reverse deltas).
///
/// Java's watchers also push announcements to the consumer
/// (`subscribeToUpdates`). Here a watcher only answers; a
/// [`Follower`] polls it, and code that is told of announcements by other
/// means (a message queue, a long poll) calls [`Consumer::refresh`] itself.
///
/// The trait is object safe, and a watcher must be `Send + Sync`.
pub trait AnnouncementWatcher: Send + Sync {
    /// The version to be on, with its announcement's metadata, or `None`
    /// when nothing is announced yet (Java's `getLatestVersionInfo`, and its
    /// `NO_ANNOUNCEMENT_AVAILABLE`).
    ///
    /// # Errors
    ///
    /// When the announcement cannot be read; [`Consumer::refresh`] then
    /// fails with [`Error::Watcher`](super::Error::Watcher).
    fn latest(&self) -> io::Result<Option<VersionInfo>>;
}

/// A shared watcher is a watcher, so that the code that gives one to a
/// consumer can keep using it.
impl<W: AnnouncementWatcher + ?Sized> AnnouncementWatcher for Arc<W> {
    fn latest(&self) -> io::Result<Option<VersionInfo>> {
        (**self).latest()
    }
}

/// Reads the announcement file that Java's `HollowFilesystemAnnouncer` and
/// this crate's announcer write ([`blob::read_announcement`](crate::blob::read_announcement)):
/// Java's `HollowFilesystemAnnouncementWatcher`, without its thread.
///
/// Each call of [`latest`](AnnouncementWatcher::latest) reads the file,
/// which is tiny. To refresh when it changes, run a [`Follower`].
#[derive(Clone, Debug)]
pub struct FilesystemAnnouncementWatcher {
    dir: PathBuf,
}

impl FilesystemAnnouncementWatcher {
    /// A watcher of the announcement file in the directory `dir`.
    pub fn new(dir: impl Into<PathBuf>) -> FilesystemAnnouncementWatcher {
        FilesystemAnnouncementWatcher { dir: dir.into() }
    }
}

impl AnnouncementWatcher for FilesystemAnnouncementWatcher {
    /// The version in the announcement file, announced, with no metadata;
    /// `None` when there is no file. Only the file's first line is read, as
    /// in Java.
    fn latest(&self) -> io::Result<Option<VersionInfo>> {
        Ok(read_announcement(&self.dir)?.map(|v| VersionInfo::announced(v, BTreeMap::new())))
    }
}

/// Keeps a consumer on the announced version from a thread of its own:
/// Java's announcement subscription and `triggerAsyncRefresh`, as an
/// explicit helper.
///
/// Every `interval`, the follower asks the consumer's announcement watcher
/// for the announced version and, when it differs from the consumer's,
/// refreshes to it ([`Consumer::refresh`]). Without a watcher it refreshes
/// to the newest version the blob store reaches at every tick. A failed
/// refresh is reported to the consumer's listeners and metrics, like any
/// other, and tried again at the next tick; so is a watcher that fails
/// ([`RefreshListener::watch_failed`](super::RefreshListener::watch_failed),
/// [`Metrics::failed_watches`](super::Metrics::failed_watches)): a corrupt
/// announcement file is reported at every tick until it is fixed.
///
/// A panic in a refresh (from a listener, the metrics collector or an
/// attachment builder) is caught, counted in
/// [`Metrics::follower_panics`](super::Metrics::follower_panics) (the
/// panic hook has printed it, as for any panic), and the follower keeps
/// following: the consumer is left on its bundle, usable, by a panicking
/// refresh, and the next version may well succeed where this one did not,
/// so stopping would turn one bad version into a consumer that stops
/// updating without anyone being told.
///
/// Dropping the follower (or calling [`stop`](Follower::stop)) stops it:
/// the refresh in progress, if any, is cancelled (it was given a
/// [`CancelToken`]), and the thread is joined, so that when `drop` returns
/// nothing runs any more.
///
/// ```no_run
/// use std::sync::Arc;
/// use std::time::Duration;
///
/// use hollow_native::consumer::{Consumer, FilesystemAnnouncementWatcher, FilesystemRetriever, Follower};
///
/// let consumer = Arc::new(
///     Consumer::builder(FilesystemRetriever::new("/data/movies"))
///         .announcement_watcher(FilesystemAnnouncementWatcher::new("/data/movies"))
///         .build(),
/// );
/// let follower = Follower::spawn(Arc::clone(&consumer), Duration::from_secs(1))?;
/// if !consumer.wait_for_initial_load(Duration::from_secs(60)) {
///     return Err("no data after a minute".into());
/// }
/// // ... serve requests from consumer.current() ...
/// follower.stop();
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct Follower {
    consumer: Arc<Consumer>,
    cancel: CancelToken,
    thread: Option<JoinHandle<()>>,
}

impl Follower {
    /// Starts following on a new thread, named `hollow-follower`, which
    /// checks the announcement at once and then every `interval` (Java's
    /// filesystem watcher checks every second).
    ///
    /// # Errors
    ///
    /// When the thread cannot be created.
    pub fn spawn(consumer: Arc<Consumer>, interval: Duration) -> io::Result<Follower> {
        let cancel = CancelToken::new();
        let thread = thread::Builder::new()
            .name("hollow-follower".to_owned())
            .spawn({
                let consumer = Arc::clone(&consumer);
                let cancel = cancel.clone();
                move || follow(&consumer, interval, &cancel)
            })?;
        Ok(Follower {
            consumer,
            cancel,
            thread: Some(thread),
        })
    }

    /// The consumer it follows.
    pub fn consumer(&self) -> &Arc<Consumer> {
        &self.consumer
    }

    /// Stops following and waits for the thread to end: what dropping the
    /// follower does, as a call that reads as one.
    pub fn stop(self) {
        drop(self);
    }
}

impl Drop for Follower {
    /// Cancels the refresh in progress, if any, and joins the thread. A
    /// panic of the thread (from a listener) is not propagated.
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            // Dropped by its own thread (a listener held it): that thread
            // ends at its next check of the token.
            if thread.thread().id() != thread::current().id() {
                let _ = thread.join();
            }
        }
    }
}

impl fmt::Debug for Follower {
    /// The consumer's current version and whether the thread is running.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Follower")
            .field("version", &self.consumer.current().version())
            .field(
                "running",
                &self.thread.as_ref().is_some_and(|t| !t.is_finished()),
            )
            .finish()
    }
}

/// The follower's thread: a check at once, then one per `interval`, until
/// `cancel` is cancelled.
fn follow(consumer: &Consumer, interval: Duration, cancel: &CancelToken) {
    while !cancel.is_cancelled() {
        // A panic fails this check only (see `Follower`); the next one runs.
        if panic::catch_unwind(AssertUnwindSafe(|| check(consumer, cancel))).is_err() {
            consumer.follower_panicked();
        }
        let deadline = Instant::now() + interval;
        loop {
            if cancel.is_cancelled() {
                return;
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            // Woken early by a stop, or spuriously.
            thread::park_timeout(deadline - now);
        }
    }
}

/// Refreshes `consumer` if the announced version is not its version, or
/// to the newest version without a watcher. A failure, of the watcher or
/// of the refresh, is reported to the consumer's listeners and metrics;
/// the next check tries again.
fn check(consumer: &Consumer, cancel: &CancelToken) {
    let target = match consumer.watcher() {
        None => RefreshTarget::Announced,
        Some(watcher) => match watcher.latest() {
            Ok(None) => return,
            Err(err) => {
                consumer.watch_failed(err);
                return;
            }
            Ok(Some(info)) if Some(info.version) == consumer.current().version() => return,
            Ok(Some(info)) => RefreshTarget::Version(info),
        },
    };
    let _ = consumer.refresh_with(target, cancel);
}
