// SPDX-License-Identifier: Apache-2.0

//! Keeping a Hollow data set in memory and up to date: Java's
//! `HollowConsumer`.
//!
//! A [`Consumer`] loads the state a producer published from a blob store,
//! then follows the producer's versions by applying deltas. Readers take
//! the current version with [`Consumer::current`], an [`Arc`](std::sync::Arc) of an
//! immutable [`Bundle`]: the version, its [`ReadState`](crate::read::ReadState),
//! and the values *attached* to the consumer (indexes, typed views), built
//! for that state.
//!
//! **API draft.** The items of this module are declared and documented but
//! not implemented yet: their bodies panic with `todo!()`.
//!
//! # Starting points
//!
//! ```no_run
//! use std::sync::Arc;
//! use std::time::Duration;
//!
//! use hollow_native::consumer::{Consumer, FilesystemAnnouncementWatcher, FilesystemRetriever, Follower};
//! use hollow_native::index::UniqueKeyIndex;
//!
//! let consumer = Arc::new(
//!     Consumer::builder(FilesystemRetriever::new("/data/movies"))
//!         .announcement_watcher(FilesystemAnnouncementWatcher::new("/data/movies"))
//!         .build(),
//! );
//! let by_id = consumer.attach_index(|state| UniqueKeyIndex::primary_key(state, "Movie"));
//! consumer.refresh()?;
//! let _follower = Follower::spawn(Arc::clone(&consumer), Duration::from_secs(1))?;
//!
//! // Per request, on any thread:
//! let bundle = consumer.current();
//! if let Some(movie) = bundle.get(&by_id)?.find(6i64) {
//!     println!("movie 6 is record {movie} of version {:?}", bundle.version());
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! - [`Consumer::builder`] takes a [`BlobRetriever`], the interface to the
//!   blob store; [`FilesystemRetriever`] reads Hollow's filesystem layout,
//!   optionally as a local cache in front of a remote store. Implement the
//!   trait for any other store (S3, HTTP, ...).
//! - An [`AnnouncementWatcher`] tells the consumer which version is
//!   announced; [`FilesystemAnnouncementWatcher`] reads the announcement
//!   file Hollow's filesystem announcer writes.
//! - [`Consumer::refresh`] moves to the announced version,
//!   [`Consumer::refresh_to`] to a given one. A [`Follower`] refreshes in
//!   the background when the announcement changes, on a thread it owns.
//! - [`Consumer::attach`] and [`Consumer::attach_index`] attach values
//!   derived from the state, which every bundle then carries.
//!
//! # Hollow concepts
//!
//! - A *version* identifies a state the producer published. A *refresh*
//!   moves the consumer from its version to another, along an *update
//!   plan* of *transitions* ([`Blob`]s): from no state, the nearest
//!   snapshot at or before the requested version and the deltas after it;
//!   from a state, forward deltas when moving up and reverse deltas when
//!   moving down; a snapshot instead when no delta path exists, the path is
//!   too long, or a refresh failed before (a *double snapshot*, governed by
//!   [`DoubleSnapshotConfig`]). The planning is Java's
//!   `HollowUpdatePlanner`, which the parity suite compares transition by
//!   transition.
//! - A blob store can hold several deltas from one version (a cycle that
//!   failed validation leaves one); the retriever chooses with
//!   [`choose_delta`] the one that leads to the requested version.
//!
//! # Bundles and attachments
//!
//! The consumer publishes one [`Bundle`] per refresh: the version the
//! refresh reached, its state, and a value for each attachment, built for
//! that state *before* the bundle becomes current. A reader therefore never
//! sees a state and an index of different versions, and never waits for an
//! index to be built. An [`Attachment`] handle reads its value from any
//! bundle in O(1), typed: `bundle.get(&by_id)` is a
//! `Result<&UniqueKeyIndex, Error>`.
//!
//! An attachment is built from the state by [`Attach::build`], or, when the
//! previous bundle has a value, from that value by [`Attach::update`]
//! (indexes apply the delta's changes, typed views reuse what did not
//! change). When building fails for a version, the version is published
//! anyway, and the bundle holds the error for that attachment alone: one
//! bad record cannot stop a consumer, and every other reader goes on. The
//! next version builds it from scratch.
//!
//! # Reading and refreshing concurrently
//!
//! Reading never waits for a refresh. [`Consumer::current`] returns the
//! current bundle without waiting on a refresh in progress (it takes a
//! lock held only to swap a pointer), and a bundle, its state and its
//! attachments stay valid and unchanged for as long as the reader holds the
//! `Arc`, however the consumer moves on. A reader takes the bundle once per
//! request and reads one consistent version through it; this replaces
//! Java's refresh lock and object longevity. Holding a bundle keeps its
//! version in memory, so readers should not keep bundles longer than a task
//! needs them.
//!
//! Refreshes run one at a time: a refresh called while another runs waits
//! for it. Listeners, the metrics collector and attachment builders run on
//! the refreshing thread. Every type of this module is `Send + Sync`.
//!
//! # Synchronous by design
//!
//! Blob I/O is [`std::io::Read`], and refreshes block the calling thread.
//! There is no async runtime and no hidden thread: background refreshes
//! are the [`Follower`]'s, which a program starts explicitly. An async
//! program calls [`Consumer::current`] directly (it does not block on
//! refreshes) and runs refreshes on a blocking thread, such as tokio's
//! `spawn_blocking(move || consumer.refresh())`. To bound a refresh in
//! time, or stop it at shutdown, pass a [`CancelToken`] to
//! [`Consumer::refresh_with`] and cancel it from another thread or task.
//!
//! # Coming from Java
//!
//! | Java | Rust |
//! | --- | --- |
//! | `HollowConsumer.withBlobRetriever(r)...build()` | [`Consumer::builder`]`(r)...`[`build()`](ConsumerBuilder::build) |
//! | `triggerRefresh()`, `triggerRefreshTo(v)` | [`Consumer::refresh`], [`Consumer::refresh_to`] |
//! | `triggerAsyncRefresh()`, `subscribeToUpdates` | [`Follower`], or a thread calling [`Consumer::refresh`] |
//! | `getStateEngine()`, `getCurrentVersionId()`, `getAPI()` | [`Consumer::current`], then [`Bundle::state`], [`Bundle::version`], [`Bundle::get`] |
//! | `getRefreshLock()`, object longevity | not needed: a [`Bundle`] is immutable |
//! | `withGeneratedAPIClass`, indexes listening for delta updates | [`Consumer::attach`], [`Consumer::attach_index`] |
//! | `RefreshListener`, `TransitionAwareRefreshListener`, `AbstractRefreshListener` | [`RefreshListener`], whose methods all have empty defaults |
//! | `BlobRetriever`, `HollowConsumer.Blob` | [`BlobRetriever`], [`Blob`] |
//! | `HollowFilesystemBlobRetriever`, `withLocalBlobStore` | [`FilesystemRetriever`] |
//! | `AnnouncementWatcher`, `HollowFilesystemAnnouncementWatcher` | [`AnnouncementWatcher`], [`FilesystemAnnouncementWatcher`] |
//! | `DoubleSnapshotConfig`, `forceDoubleSnapshotNextUpdate` | [`DoubleSnapshotConfig`], [`Consumer::force_double_snapshot_next_update`] |
//! | `HollowConsumerMetrics`, `withMetricsCollector` | [`Metrics`], [`MetricsCollector`] |
//! | `holdVersion`, `HollowVersionHold`, `HollowVersionDiff` | an `Arc<Bundle>` held, and [`ReadState::changes_since`](crate::read::ReadState::changes_since) |

// The bodies of this module are `todo!()` until the consumer is built:
// parameters and private fields are unused until then. This allowance goes
// away when the bodies arrive.
#![allow(unused_variables, dead_code, clippy::needless_pass_by_value)]

mod bundle;
mod client;
mod error;
mod listener;
mod retriever;
mod watcher;

pub use bundle::{Attach, Attachment, Bundle};
pub use client::{
    CancelToken, Consumer, ConsumerBuilder, DoubleSnapshotConfig, ListenerId, Metrics,
    MetricsCollector, RefreshTarget, VersionInfo,
};
pub use error::Error;
pub use listener::RefreshListener;
pub use crate::blob::Blob;
pub use retriever::{BlobRetriever, FilesystemRetriever, choose_delta};
pub use watcher::{AnnouncementWatcher, FilesystemAnnouncementWatcher, Follower};

/// The version a refresh heads for when it is to reach the newest version
/// the blob store leads to (Java's `HollowConstants.VERSION_LATEST`):
/// `i64::MAX`. [`Consumer::refresh`] heads for it when the consumer has no
/// announcement watcher, and the delta lookups of a [`BlobRetriever`] may
/// receive it as the desired version.
pub const LATEST_VERSION: i64 = i64::MAX;

#[cfg(test)]
mod tests {
    use super::*;

    /// Every type a reader or a refreshing thread shares is `Send + Sync`,
    /// and the traits are object safe.
    #[test]
    fn types_are_send_and_sync() {
        fn check<T: Send + Sync + ?Sized>() {}
        check::<Consumer>();
        check::<Bundle>();
        check::<Attachment<crate::index::UniqueKeyIndex>>();
        check::<Follower>();
        check::<CancelToken>();
        check::<Error>();
        check::<dyn BlobRetriever>();
        check::<dyn AnnouncementWatcher>();
        check::<dyn RefreshListener>();
        check::<dyn MetricsCollector>();
    }
}
