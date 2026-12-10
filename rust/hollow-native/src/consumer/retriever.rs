// SPDX-License-Identifier: Apache-2.0

//! Blob retrievers: how a consumer finds and reads the blobs of a blob
//! store.

use std::fmt;
use std::io::{self, Read};
use std::path::PathBuf;
use std::time::Duration;

use crate::blob::BlobKind;

/// One transition of a refresh: a snapshot, a delta or a reverse delta,
/// identified by its versions. Java's `HollowConsumer.Blob` without its
/// data, which [`BlobRetriever::open`] opens.
///
/// Its [`Display`](fmt::Display) is the blob's name in Hollow's filesystem
/// layout ([`blob::local_name`](crate::blob::local_name)):
/// `snapshot-<version>`, `delta-<from>-<to>`, `reversedelta-<from>-<to>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Blob {
    /// The snapshot of a version.
    Snapshot {
        /// The version the snapshot holds.
        version: i64,
    },
    /// A delta from one version to a later one.
    Delta {
        /// The version it applies to.
        from: i64,
        /// The version it leads to.
        to: i64,
    },
    /// A reverse delta from one version to an earlier one.
    ReverseDelta {
        /// The version it applies to.
        from: i64,
        /// The version it leads to.
        to: i64,
    },
}

impl Blob {
    /// The blob's kind.
    pub fn kind(self) -> BlobKind {
        match self {
            Blob::Snapshot { .. } => BlobKind::Snapshot,
            Blob::Delta { .. } => BlobKind::Delta,
            Blob::ReverseDelta { .. } => BlobKind::ReverseDelta,
        }
    }

    /// The version a delta applies to; `None` for a snapshot.
    pub fn from_version(self) -> Option<i64> {
        match self {
            Blob::Snapshot { .. } => None,
            Blob::Delta { from, .. } | Blob::ReverseDelta { from, .. } => Some(from),
        }
    }

    /// The version the blob leads to.
    pub fn to_version(self) -> i64 {
        match self {
            Blob::Snapshot { version } => version,
            Blob::Delta { to, .. } | Blob::ReverseDelta { to, .. } => to,
        }
    }
}

impl fmt::Display for Blob {
    /// Writes the blob's name in Hollow's filesystem layout.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let from = self.from_version().unwrap_or(i64::MIN);
        f.write_str(&crate::blob::local_name(
            self.kind(),
            from,
            self.to_version(),
        ))
    }
}

/// Finds and opens the blobs of a Hollow blob store: Java's
/// `HollowConsumer.BlobRetriever`.
///
/// A consumer plans a refresh from the three lookups, then opens the blobs
/// of the plan one at a time. Each lookup returns the blob it found, or
/// `None` when the store has none.
///
/// Unlike Java's, the delta lookups also receive the version the refresh is
/// heading for (`desired_version`, [`LATEST_VERSION`](super::LATEST_VERSION)
/// for the newest). A store normally holds one delta and one reverse delta
/// from each version, but it can hold several: a producer publishes a
/// cycle's blobs before validating it, so a cycle that fails validation
/// leaves blobs to a version never announced, and a producer restored to an
/// older version starts a second branch. A retriever that sees several
/// candidates chooses with [`choose_delta`], so that a refresh reaches the
/// requested version whenever the store allows it.
///
/// The trait is object safe, and a retriever must be `Send + Sync`: the
/// consumer calls it from whichever thread refreshes. It is synchronous; an
/// adapter over an async client blocks on its runtime (e.g. tokio's
/// `Handle::block_on`), since refreshes run on blocking threads anyway.
/// Errors are [`io::Error`]s: wrap a client's error with
/// `io::Error::other`.
pub trait BlobRetriever: Send + Sync {
    /// The snapshot of `desired_version` or, when there is none, of the
    /// newest version before it (Java's `retrieveSnapshotBlob`).
    ///
    /// # Errors
    ///
    /// When the store cannot be queried. A missing snapshot is `Ok(None)`.
    fn snapshot(&self, desired_version: i64) -> io::Result<Option<Blob>>;

    /// A delta that applies to `current_version`, the one [`choose_delta`]
    /// picks for `desired_version` when there are several (Java's
    /// `retrieveDeltaBlob`).
    ///
    /// # Errors
    ///
    /// When the store cannot be queried. A missing delta is `Ok(None)`.
    fn delta(&self, current_version: i64, desired_version: i64) -> io::Result<Option<Blob>>;

    /// A reverse delta that applies to `current_version`, the one
    /// [`choose_delta`] picks for `desired_version` when there are several
    /// (Java's `retrieveReverseDeltaBlob`).
    ///
    /// # Errors
    ///
    /// When the store cannot be queried. A missing reverse delta is
    /// `Ok(None)`.
    fn reverse_delta(&self, current_version: i64, desired_version: i64)
    -> io::Result<Option<Blob>>;

    /// Opens the data of `blob`, which a lookup returned, as stored (the
    /// consumer decompresses it if it has a compressor). The consumer reads
    /// it to the end through a buffer of its own, and drops it.
    ///
    /// # Errors
    ///
    /// When the blob cannot be opened. Errors while reading it are the
    /// reader's.
    fn open(&self, blob: &Blob) -> io::Result<Box<dyn Read + Send>>;
}

/// Picks, among deltas (or reverse deltas) that apply to the same version,
/// the one a refresh toward `desired_version` should take; `None` when
/// there is none:
///
/// - a delta: the one with the highest to-version at or below
///   `desired_version`, so that a refresh lands on the requested version when
///   a delta leads there and never moves past it; if every candidate passes
///   it, the one with the lowest to-version (which the consumer will not
///   apply);
/// - a reverse delta: the one with the lowest to-version at or above
///   `desired_version`; if every candidate passes below it, the one with the
///   highest to-version.
///
/// Of two candidates with the same to-version, the first is kept.
/// Retrievers call it with whatever deltas their store lists for the
/// current version. (Java's filesystem retriever takes whichever the
/// directory lists first; see the parity documentation's deliberate
/// differences.)
pub fn choose_delta(candidates: &[Blob], desired_version: i64) -> Option<Blob> {
    todo!()
}

/// Reads a blob store laid out on a filesystem as Java's
/// `HollowFilesystemPublisher` writes it ([`blob::local_name`](crate::blob::local_name)):
/// Java's `HollowFilesystemBlobRetriever`.
///
/// With a [`fallback`](FilesystemRetriever::fallback) it is a local blob
/// store in front of a remote one, as Java's `withLocalBlobStore`
/// configures: a blob found in the directory is read from there, any other
/// is retrieved from the fallback and saved in the directory as it is read,
/// so that a process restarting on the same machine loads from local disk.
///
/// A delta from version N must be named for exactly N (Java's prefix match
/// lets `delta-1` match `delta-10-11`), and of several deltas from one
/// version the retriever takes the one [`choose_delta`] picks.
///
/// ```no_run
/// use std::time::Duration;
///
/// use hollow_native::consumer::FilesystemRetriever;
///
/// # fn remote() -> FilesystemRetriever { FilesystemRetriever::new("/mnt/store") }
/// let local_store = FilesystemRetriever::new("/var/cache/movies")
///     .fallback(remote())
///     .max_blob_age(Duration::from_secs(7 * 24 * 3600));
/// ```
pub struct FilesystemRetriever {
    root: PathBuf,
    fallback: Option<Box<dyn BlobRetriever>>,
    use_existing_stale_snapshot: bool,
    max_blob_age: Option<Duration>,
}

impl FilesystemRetriever {
    /// A retriever of the blobs in the directory `root`.
    pub fn new(root: impl Into<PathBuf>) -> FilesystemRetriever {
        FilesystemRetriever {
            root: root.into(),
            fallback: None,
            use_existing_stale_snapshot: false,
            max_blob_age: None,
        }
    }

    /// Retrieves the blobs missing from the directory from `remote`, saving
    /// them in the directory as they are read (Java's
    /// `withLocalBlobStore`).
    pub fn fallback(mut self, remote: impl BlobRetriever + 'static) -> FilesystemRetriever {
        self.fallback = Some(Box::new(remote));
        self
    }

    /// When the requested snapshot is not in the directory, takes the
    /// newest local one before it without asking the fallback (Java's
    /// `useExistingStaleSnapshot`). Off by default.
    pub fn use_existing_stale_snapshot(mut self, yes: bool) -> FilesystemRetriever {
        self.use_existing_stale_snapshot = yes;
        self
    }

    /// Deletes local blobs older than `age` before each lookup (Java's
    /// `existingBlobMaxAge`). Only meaningful with a fallback; by default
    /// nothing is deleted.
    pub fn max_blob_age(mut self, age: Duration) -> FilesystemRetriever {
        self.max_blob_age = Some(age);
        self
    }
}

impl BlobRetriever for FilesystemRetriever {
    /// `snapshot-<desired_version>` if it is in the directory, and otherwise
    /// the newest local snapshot before it, or the fallback's (as
    /// [`use_existing_stale_snapshot`](FilesystemRetriever::use_existing_stale_snapshot)
    /// decides).
    fn snapshot(&self, desired_version: i64) -> io::Result<Option<Blob>> {
        todo!()
    }

    /// The local delta from `current_version` ([`choose_delta`] among
    /// several), or the fallback's.
    fn delta(&self, current_version: i64, desired_version: i64) -> io::Result<Option<Blob>> {
        todo!()
    }

    /// The local reverse delta from `current_version` ([`choose_delta`]
    /// among several), or the fallback's.
    fn reverse_delta(
        &self,
        current_version: i64,
        desired_version: i64,
    ) -> io::Result<Option<Blob>> {
        todo!()
    }

    /// Opens the blob in the directory, retrieving it from the fallback and
    /// saving it there first when it is missing.
    fn open(&self, blob: &Blob) -> io::Result<Box<dyn Read + Send>> {
        todo!()
    }
}

impl fmt::Debug for FilesystemRetriever {
    /// The directory and the options.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}
