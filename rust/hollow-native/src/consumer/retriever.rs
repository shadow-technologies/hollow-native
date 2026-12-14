// SPDX-License-Identifier: Apache-2.0

//! Blob retrievers: how a consumer finds and reads the blobs of a blob
//! store.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use crate::blob::{Blob, BlobKind};

/// Finds and opens the blobs of a Hollow blob store: Java's
/// `HollowConsumer.BlobRetriever`.
///
/// A consumer plans a refresh from the three lookups, then opens the blobs
/// of the plan one at a time. Each lookup returns the blob it found, or
/// `None` when the store has none; it never returns a
/// [`Blob::Header`]. The transitions of a refresh are
/// [`Blob`](crate::blob::Blob)s, the vocabulary a producer publishes in.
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

/// A shared retriever is a retriever, so that the code that gives one to a
/// consumer can keep using it (another consumer, a producer that restores
/// from the same store).
impl<R: BlobRetriever + ?Sized> BlobRetriever for Arc<R> {
    fn snapshot(&self, desired_version: i64) -> io::Result<Option<Blob>> {
        (**self).snapshot(desired_version)
    }

    fn delta(&self, current_version: i64, desired_version: i64) -> io::Result<Option<Blob>> {
        (**self).delta(current_version, desired_version)
    }

    fn reverse_delta(
        &self,
        current_version: i64,
        desired_version: i64,
    ) -> io::Result<Option<Blob>> {
        (**self).reverse_delta(current_version, desired_version)
    }

    fn open(&self, blob: &Blob) -> io::Result<Box<dyn Read + Send>> {
        (**self).open(blob)
    }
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
    let mut best: Option<Blob> = None;
    for &candidate in candidates {
        if best.is_none_or(|b| better_delta(candidate, b, desired_version)) {
            best = Some(candidate);
        }
    }
    best
}

/// Whether `c` is a better choice than `b` for a refresh toward `desired`;
/// both are deltas, or both reverse deltas, from the same version.
fn better_delta(c: Blob, b: Blob, desired: i64) -> bool {
    let (c_to, b_to) = (c.to_version(), b.to_version());
    if matches!(c, Blob::ReverseDelta { .. }) {
        let (c_ok, b_ok) = (c_to >= desired, b_to >= desired);
        match (c_ok, b_ok) {
            (true, false) => true,
            (false, true) => false,
            (true, true) => c_to < b_to,
            (false, false) => c_to > b_to,
        }
    } else {
        let (c_ok, b_ok) = (c_to <= desired, b_to <= desired);
        match (c_ok, b_ok) {
            (true, false) => true,
            (false, true) => false,
            (true, true) => c_to > b_to,
            (false, false) => c_to < b_to,
        }
    }
}

/// Reads a blob store laid out on a filesystem as Java's
/// `HollowFilesystemPublisher` writes it (blobs named as [`Blob`] displays):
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

impl FilesystemRetriever {
    /// The blobs of `kind` in the directory, as their names say; a missing
    /// directory holds none. Only regular files count, and only names that
    /// are exactly a blob's ([`Blob::from_local_name`]).
    fn local(&self, kind: BlobKind) -> io::Result<Vec<Blob>> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err),
        };
        let mut blobs = Vec::new();
        for entry in entries {
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            let blob = entry.file_name().to_str().and_then(Blob::from_local_name);
            if let Some(blob) = blob.filter(|b| b.kind() == kind) {
                blobs.push(blob);
            }
        }
        Ok(blobs)
    }

    /// Deletes the local blobs of `kind` older than
    /// [`max_blob_age`](FilesystemRetriever::max_blob_age), if it is set.
    fn expire(&self, kind: BlobKind) -> io::Result<()> {
        let Some(age) = self.max_blob_age else {
            return Ok(());
        };
        let Some(cutoff) = SystemTime::now().checked_sub(age) else {
            return Ok(());
        };
        for blob in self.local(kind)? {
            let path = blob.local_path(&self.root);
            let expired = fs::metadata(&path)
                .and_then(|m| m.modified())
                .is_ok_and(|modified| modified < cutoff);
            if expired {
                match fs::remove_file(&path) {
                    Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// The delta or reverse delta (`kind`) from `current` that a refresh
    /// toward `desired` takes: the local one [`choose_delta`] picks, or the
    /// fallback's.
    fn delta_from(&self, kind: BlobKind, current: i64, desired: i64) -> io::Result<Option<Blob>> {
        self.expire(kind)?;
        // An exact transition always wins choose_delta. As in local(),
        // only regular files count, so do not follow a symlink.
        if desired != super::LATEST_VERSION {
            let exact = match kind {
                BlobKind::Delta => Blob::Delta {
                    from: current,
                    to: desired,
                },
                BlobKind::ReverseDelta => Blob::ReverseDelta {
                    from: current,
                    to: desired,
                },
                _ => unreachable!("delta_from only handles deltas"),
            };
            if fs::symlink_metadata(exact.local_path(&self.root)).is_ok_and(|m| m.is_file()) {
                return Ok(Some(exact));
            }
        }
        let candidates: Vec<Blob> = self
            .local(kind)?
            .into_iter()
            .filter(|b| b.from_version() == Some(current))
            .collect();
        if let Some(best) = choose_delta(&candidates, desired) {
            return Ok(Some(best));
        }
        match (&self.fallback, kind) {
            (Some(remote), BlobKind::Delta) => remote.delta(current, desired),
            (Some(remote), _) => remote.reverse_delta(current, desired),
            (None, _) => Ok(None),
        }
    }
}

impl BlobRetriever for FilesystemRetriever {
    /// `snapshot-<desired_version>` if it is in the directory, and otherwise
    /// the newest local snapshot before it, or the fallback's (as
    /// [`use_existing_stale_snapshot`](FilesystemRetriever::use_existing_stale_snapshot)
    /// decides).
    fn snapshot(&self, desired_version: i64) -> io::Result<Option<Blob>> {
        self.expire(BlobKind::Snapshot)?;
        let exact = Blob::Snapshot {
            version: desired_version,
        };
        if exact.local_path(&self.root).is_file() {
            return Ok(Some(exact));
        }
        let stale = self
            .local(BlobKind::Snapshot)?
            .into_iter()
            .filter(|b| b.to_version() < desired_version)
            .max_by_key(|b| b.to_version());
        if stale.is_some() && self.use_existing_stale_snapshot {
            return Ok(stale);
        }
        if let Some(remote) = &self.fallback {
            if let Some(blob) = remote.snapshot(desired_version)? {
                return Ok(Some(blob));
            }
        }
        Ok(stale)
    }

    /// The local delta from `current_version` ([`choose_delta`] among
    /// several), or the fallback's.
    fn delta(&self, current_version: i64, desired_version: i64) -> io::Result<Option<Blob>> {
        self.delta_from(BlobKind::Delta, current_version, desired_version)
    }

    /// The local reverse delta from `current_version` ([`choose_delta`]
    /// among several), or the fallback's.
    fn reverse_delta(
        &self,
        current_version: i64,
        desired_version: i64,
    ) -> io::Result<Option<Blob>> {
        self.delta_from(BlobKind::ReverseDelta, current_version, desired_version)
    }

    /// Opens the blob in the directory. A blob missing from it is opened
    /// from the fallback, and the reader returned saves what it reads into
    /// the directory: under a temporary name, synced and renamed to the
    /// blob's once the fallback's stream has been read to its end. A blob
    /// read only part way (a failed or cancelled refresh) leaves nothing
    /// behind, and a failure to save it does not fail the read: the blob is
    /// retrieved again next time.
    ///
    /// So a file under a blob's name is always a complete copy of what the
    /// fallback's stream returned: a crash while saving leaves at most a
    /// temporary file (`.<blob>.*.tmp`, never read as a blob), and the
    /// blob is retrieved again. The fallback's stream must therefore fail,
    /// rather than end, when it cannot deliver the whole blob: its end is
    /// taken as the blob's.
    fn open(&self, blob: &Blob) -> io::Result<Box<dyn Read + Send>> {
        let path = blob.local_path(&self.root);
        match File::open(&path) {
            Ok(file) => return Ok(Box::new(file)),
            Err(err) if err.kind() == io::ErrorKind::NotFound && self.fallback.is_some() => {}
            Err(err) => return Err(err),
        }
        let remote = self.fallback.as_ref().map(|f| f.open(blob));
        let source = remote.unwrap_or_else(|| Err(io::ErrorKind::NotFound.into()))?;
        Ok(Box::new(SavingReader::new(source, path)))
    }
}

impl fmt::Debug for FilesystemRetriever {
    /// The directory and the options.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FilesystemRetriever")
            .field("root", &self.root)
            .field("fallback", &self.fallback.is_some())
            .field(
                "use_existing_stale_snapshot",
                &self.use_existing_stale_snapshot,
            )
            .field("max_blob_age", &self.max_blob_age)
            .finish()
    }
}

/// Reads a blob from a fallback store and saves what it reads in the
/// local directory: a write-through cache that commits, by renaming its
/// temporary file, only once the whole blob has been read.
struct SavingReader {
    source: Box<dyn Read + Send>,
    /// The temporary file being written and its path; `None` once the blob
    /// is saved, or when saving it failed.
    cache: Option<(File, PathBuf)>,
    /// The blob's path in the directory.
    path: PathBuf,
}

impl SavingReader {
    fn new(source: Box<dyn Read + Send>, path: PathBuf) -> SavingReader {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let cache = path.parent().and_then(|dir| {
            fs::create_dir_all(dir).ok()?;
            let name = path.file_name()?.to_string_lossy();
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let tmp = dir.join(format!(".{name}.{}.{n}.tmp", std::process::id()));
            let file = File::create_new(&tmp).ok()?;
            Some((file, tmp))
        });
        SavingReader {
            source,
            cache,
            path,
        }
    }

    /// Stops saving: the temporary file is deleted.
    fn abandon(&mut self) {
        if let Some((file, tmp)) = self.cache.take() {
            drop(file);
            let _ = fs::remove_file(tmp);
        }
    }
}

impl Read for SavingReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = match self.source.read(buf) {
            Ok(n) => n,
            Err(err) => {
                if err.kind() != io::ErrorKind::Interrupted {
                    self.abandon();
                }
                return Err(err);
            }
        };
        if n == 0 {
            // The end of the blob: the copy, synced, takes the blob's name,
            // so that a file under a blob's name is always complete, after
            // a crash too.
            if let Some((file, tmp)) = self.cache.take() {
                // Synced through the handle that wrote it (write access,
                // which Windows needs to sync), and closed before the
                // rename.
                let synced = file.sync_all();
                drop(file);
                let saved = synced.and_then(|()| fs::rename(&tmp, &self.path));
                match saved {
                    Ok(()) => {
                        if let Some(dir) = self.path.parent() {
                            let _ = crate::blob::sync_dir(dir);
                        }
                    }
                    Err(_) => {
                        let _ = fs::remove_file(tmp);
                    }
                }
            }
        } else if let Some((file, _)) = &mut self.cache {
            if file.write_all(&buf[..n]).is_err() {
                self.abandon();
            }
        }
        Ok(n)
    }
}

impl Drop for SavingReader {
    /// A blob not read to its end is not saved.
    fn drop(&mut self) {
        self.abandon();
    }
}
