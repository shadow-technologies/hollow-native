// SPDX-License-Identifier: Apache-2.0

//! What a producer needs from its environment: staging, publishing and
//! announcing blobs, and minting versions; with the filesystem and
//! in-memory implementations.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::blob::Blob;
use crate::consumer::{BlobRetriever, choose_delta};

/// Publishes the blobs of a cycle to a blob store: Java's
/// `HollowProducer.Publisher`.
///
/// The producer stages each blob of a cycle (a header, a delta and reverse
/// delta from the previous state, and a snapshot when one is due) and hands
/// it to [`publish`](Publisher::publish), before it checks and validates
/// the state and announces it. Blobs must be stored under their identity
/// ([`Blob`]), so that a retriever finds them by version: Hollow's
/// filesystem layout names them as `Blob` displays.
///
/// The trait is object safe, and a publisher must be `Send + Sync`. It is
/// synchronous: an adapter over an async client blocks on its runtime.
/// Errors are [`io::Error`]s: wrap a client's error with `io::Error::other`.
#[allow(
    unused_variables,
    reason = "the default withdraw names its parameter for the documentation"
)]
pub trait Publisher: Send + Sync {
    /// Stores `blob` in the blob store, replacing a blob of the same
    /// identity.
    ///
    /// # Errors
    ///
    /// When the blob cannot be stored; the cycle fails with
    /// [`Error::Publish`](super::Error::Publish), and the blobs it published
    /// before are withdrawn.
    fn publish(&self, blob: &dyn StagedBlob) -> io::Result<()>;

    /// Removes a blob this publisher published, for a cycle that failed
    /// after publishing (its integrity check or a validator failed, or
    /// publishing failed part way): the producer withdraws the cycle's blobs,
    /// newest first, so that no consumer finds a delta to a version that was
    /// never announced. Blobs are not withdrawn when announcing fails, since
    /// the announcement may have reached consumers.
    ///
    /// The default does nothing, leaving the blobs in the store, as Java's
    /// producer always does; consumers then choose between deltas from one
    /// version with [`choose_delta`](crate::consumer::choose_delta).
    ///
    /// # Errors
    ///
    /// When the blob cannot be removed; the blob then stays, the other
    /// blobs are still withdrawn, and the cycle fails with the error of the
    /// stage that failed.
    fn withdraw(&self, blob: &Blob) -> io::Result<()> {
        Ok(())
    }
}

/// Announces a published version to consumers: Java's
/// `HollowProducer.Announcer`.
///
/// The trait is object safe, and an announcer must be `Send + Sync`.
pub trait Announcer: Send + Sync {
    /// Makes `version` the announced version (Java's `announce(version,
    /// metadata)`). `metadata` is the version's header tags, among them
    /// `hollow.schema.hash`, which a consumer's watcher can pass on as its
    /// [`VersionInfo::metadata`](crate::consumer::VersionInfo::metadata); an
    /// announcer may ignore it, as the filesystem one does.
    ///
    /// # Errors
    ///
    /// When the version cannot be announced; the cycle fails with
    /// [`Error::Announce`](super::Error::Announce).
    fn announce(&self, version: i64, metadata: &BTreeMap<String, String>) -> io::Result<()>;
}

/// Where a producer writes each blob before publishing it: Java's
/// `HollowProducer.BlobStager`.
///
/// The producer calls [`stage`](BlobStager::stage) once per blob with a
/// function that writes the blob, compressed by the producer's
/// [`Compressor`](crate::blob::Compressor); the stager provides the writer
/// (a file, a buffer) and returns the staged blob, which the producer
/// publishes, reads back for its integrity check, and drops when the cycle
/// ends.
///
/// The trait is object safe, and a stager must be `Send + Sync`.
pub trait BlobStager: Send + Sync {
    /// Stages `blob`: calls `write` once with a writer for its bytes, and
    /// returns the staged blob.
    ///
    /// # Errors
    ///
    /// `write`'s error, and the stager's own when it cannot store the blob.
    fn stage(
        &self,
        blob: Blob,
        write: &mut dyn FnMut(&mut (dyn Write + Send)) -> io::Result<()>,
    ) -> io::Result<Box<dyn StagedBlob>>;
}

/// A staged blob: its identity and bytes, as a [`BlobStager`] holds them
/// (Java's `HollowProducer.Blob`). Dropping it releases what the stager
/// holds (Java's `cleanup`).
pub trait StagedBlob: Send + Sync {
    /// The blob's identity.
    fn blob(&self) -> Blob;

    /// The blob's size in bytes, as staged.
    fn size(&self) -> u64;

    /// A reader of the blob's bytes, as staged (compressed). Each call reads
    /// from the start.
    ///
    /// # Errors
    ///
    /// When the staged bytes cannot be opened.
    fn open(&self) -> io::Result<Box<dyn Read + Send + '_>>;

    /// The file the blob is staged in, if it is a file, so that a publisher
    /// to a filesystem can move or copy it rather than read it (Java's
    /// `getPath`).
    fn path(&self) -> Option<&Path> {
        None
    }
}

/// Mints the version of each cycle: Java's `HollowProducer.VersionMinter`.
/// Versions must increase from cycle to cycle.
///
/// Any `Fn() -> i64 + Send + Sync` closure is a minter:
///
/// ```
/// use std::sync::atomic::{AtomicI64, Ordering};
///
/// use hollow_native::producer::VersionMinter;
///
/// let next = AtomicI64::new(0);
/// let minter = move || next.fetch_add(1, Ordering::Relaxed) + 1;
/// assert_eq!((minter.mint(), minter.mint()), (1, 2));
/// ```
pub trait VersionMinter: Send + Sync {
    /// The version of the next cycle, greater than every version minted
    /// before.
    fn mint(&self) -> i64;
}

impl<F: Fn() -> i64 + Send + Sync> VersionMinter for F {
    fn mint(&self) -> i64 {
        self()
    }
}

/// The default version minter (Java's `VersionMinterWithCounter`): the UTC
/// time as `yyyyMMddHHmmss` followed by a three-digit counter, such as
/// `20261210143005001`. Versions increase within the process even if the
/// counter fills or the clock moves backwards. The timestamp may then run
/// ahead of wall time.
#[derive(Clone, Copy, Debug, Default)]
pub struct VersionMinterWithCounter;

impl VersionMinter for VersionMinterWithCounter {
    fn mint(&self) -> i64 {
        static LAST: AtomicU64 = AtomicU64::new(0);
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        mint_at(&LAST, seconds)
    }
}

// Count in Unix milliseconds so that carrying past 999 also handles
// minute, day and year boundaries before formatting the UTC timestamp.
fn mint_at(last: &AtomicU64, seconds: u64) -> i64 {
    let mut previous = last.load(Ordering::Relaxed);
    let tick = loop {
        let next = (previous + 1).max(seconds * 1000 + 1);
        match last.compare_exchange_weak(previous, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => break next,
            Err(actual) => previous = actual,
        }
    };
    utc_stamp(tick / 1000) * 1000 + (tick % 1000) as i64
}

#[test]
fn minter_carries_into_next_year_and_handles_clock_rollback() {
    let last = AtomicU64::new(0);
    let seconds = 1_735_689_599; // 2024-12-31 23:59:59 UTC
    for n in 1..=999 {
        assert_eq!(mint_at(&last, seconds), 20241231235959000 + n);
    }
    assert_eq!(mint_at(&last, seconds), 20250101000000000);
    assert_eq!(mint_at(&last, seconds - 1), 20250101000000001);
    assert_eq!(mint_at(&last, seconds + 2), 20250101000001001);
}

/// The UTC time `seconds` after the Unix epoch as the decimal number
/// `yyyyMMddHHmmss`.
fn utc_stamp(seconds: u64) -> i64 {
    let days = (seconds / 86_400) as i64;
    let secs = (seconds % 86_400) as i64;
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    ((year * 100 + month) * 100 + day) * 1_000_000
        + (secs / 3600) * 10_000
        + (secs / 60 % 60) * 100
        + secs % 60
}

/// A file name no other staged or published blob of this process uses.
fn unique_name(prefix: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    format!(
        "{prefix}-{}-{}-{nanos:08x}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Writes a file under a temporary name in `path`'s directory with
/// `write`, syncs it and renames it to `path`; on failure, the temporary
/// file is removed.
fn write_atomically(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("blob");
    let tmp = dir.join(unique_name(&format!(".{name}.tmp")));
    let result = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut file| {
            write(&mut file)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Syncs the directory a blob was renamed into: a blob is announced after
/// it is published, and must survive a crash that the announcement does.
fn sync_published(dir: &Path) -> io::Result<()> {
    crate::blob::sync_dir(dir)
}

/// Publishes blobs into a directory, in Hollow's filesystem layout: Java's
/// `HollowFilesystemPublisher`. A blob is written under a temporary name,
/// synced and renamed into place, and the directory is synced, so that a
/// reader never sees part of one and a published blob survives a crash; a
/// blob staged in a file on the same filesystem is hard-linked rather than
/// copied. It withdraws a failed cycle's blobs by deleting them.
///
/// Consumers read the directory with a
/// [`FilesystemRetriever`](crate::consumer::FilesystemRetriever).
#[derive(Clone, Debug)]
pub struct FilesystemPublisher {
    dir: PathBuf,
}

impl FilesystemPublisher {
    /// A publisher into `dir`, created on the first publish if missing.
    pub fn new(dir: impl Into<PathBuf>) -> FilesystemPublisher {
        FilesystemPublisher { dir: dir.into() }
    }

    /// The directory blobs are published into.
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

impl Publisher for FilesystemPublisher {
    fn publish(&self, blob: &dyn StagedBlob) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let path = blob.blob().local_path(&self.dir);
        // A staged file is linked into place where the filesystem allows
        // (no copy, and the staged file stays for the integrity check), and
        // copied otherwise.
        if let Some(staged) = blob.path() {
            let tmp = self.dir.join(unique_name(&format!(".{}.tmp", blob.blob())));
            if fs::hard_link(staged, &tmp).is_ok() {
                // The staged file's data, now the blob's, is synced before
                // the blob gets its name. The handle is opened for writing
                // (nothing is written): on Windows, syncing
                // (`FlushFileBuffers`) needs write access, and fails on a
                // read-only handle. It is closed before the rename. A
                // staged file that cannot be opened for writing (read-only)
                // is copied instead.
                let linked = fs::OpenOptions::new()
                    .write(true)
                    .open(&tmp)
                    .and_then(|file| file.sync_all())
                    .and_then(|()| fs::rename(&tmp, &path));
                if linked.is_ok() {
                    return sync_published(&self.dir);
                }
                let _ = fs::remove_file(&tmp);
            }
        }
        write_atomically(&path, |file| {
            let mut out = io::BufWriter::with_capacity(1 << 16, file);
            io::copy(&mut blob.open()?, &mut out)?;
            out.flush()
        })?;
        sync_published(&self.dir)
    }

    fn withdraw(&self, blob: &Blob) -> io::Result<()> {
        match fs::remove_file(blob.local_path(&self.dir)) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
            _ => Ok(()),
        }
    }
}

/// Announces versions in a directory, as Java's
/// `HollowFilesystemAnnouncer` does: the file
/// [`ANNOUNCEMENT_FILE`](crate::blob::ANNOUNCEMENT_FILE), replaced
/// atomically ([`blob::write_announcement`](crate::blob::write_announcement)),
/// which a [`FilesystemAnnouncementWatcher`](crate::consumer::FilesystemAnnouncementWatcher)
/// reads. Metadata is ignored.
#[derive(Clone, Debug)]
pub struct FilesystemAnnouncer {
    dir: PathBuf,
}

impl FilesystemAnnouncer {
    /// An announcer into `dir`, which must exist when a version is
    /// announced (the publisher of the same directory creates it).
    pub fn new(dir: impl Into<PathBuf>) -> FilesystemAnnouncer {
        FilesystemAnnouncer { dir: dir.into() }
    }
}

impl Announcer for FilesystemAnnouncer {
    fn announce(&self, version: i64, _metadata: &BTreeMap<String, String>) -> io::Result<()> {
        crate::blob::write_announcement(&self.dir, version)
    }
}

/// Stages blobs as files in a directory: Java's
/// `HollowFilesystemBlobStager`, and a producer's default (in
/// [`std::env::temp_dir`]). Each blob gets a file of its own, with a random
/// suffix, deleted when the staged blob is dropped.
#[derive(Clone, Debug)]
pub struct FilesystemBlobStager {
    dir: PathBuf,
}

impl FilesystemBlobStager {
    /// A stager into `dir` (Java's `withBlobStagingDir`), created on first
    /// use if missing. Staging next to the published directory, on the same
    /// filesystem, lets a [`FilesystemPublisher`] move blobs rather than
    /// copy them.
    pub fn new(dir: impl Into<PathBuf>) -> FilesystemBlobStager {
        FilesystemBlobStager { dir: dir.into() }
    }
}

impl BlobStager for FilesystemBlobStager {
    fn stage(
        &self,
        blob: Blob,
        write: &mut dyn FnMut(&mut (dyn Write + Send)) -> io::Result<()>,
    ) -> io::Result<Box<dyn StagedBlob>> {
        fs::create_dir_all(&self.dir)?;
        let path = self.dir.join(unique_name(&blob.to_string()));
        let mut staged = StagedFile {
            blob,
            path,
            size: 0,
        };
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged.path)?;
        let mut out = io::BufWriter::with_capacity(1 << 16, file);
        write(&mut out)?;
        let file = out.into_inner().map_err(io::IntoInnerError::into_error)?;
        // On error, dropping `staged` removes the file.
        staged.size = file.metadata()?.len();
        Ok(Box::new(staged))
    }
}

/// A blob staged in a file, removed when dropped.
struct StagedFile {
    blob: Blob,
    path: PathBuf,
    size: u64,
}

impl StagedBlob for StagedFile {
    fn blob(&self) -> Blob {
        self.blob
    }

    fn size(&self) -> u64 {
        self.size
    }

    fn open(&self) -> io::Result<Box<dyn Read + Send + '_>> {
        Ok(Box::new(fs::File::open(&self.path)?))
    }

    fn path(&self) -> Option<&Path> {
        Some(&self.path)
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Stages blobs in memory: Java's `HollowInMemoryBlobStager`. A cycle then
/// holds its blobs in memory until it ends, which suits small data sets and
/// tests.
#[derive(Clone, Copy, Debug, Default)]
pub struct InMemoryBlobStager;

impl BlobStager for InMemoryBlobStager {
    fn stage(
        &self,
        blob: Blob,
        write: &mut dyn FnMut(&mut (dyn Write + Send)) -> io::Result<()>,
    ) -> io::Result<Box<dyn StagedBlob>> {
        let mut data = Vec::new();
        write(&mut data)?;
        Ok(Box::new(StagedBytes {
            blob,
            data: Arc::from(data),
        }))
    }
}

/// A blob staged in memory.
struct StagedBytes {
    blob: Blob,
    data: Arc<[u8]>,
}

impl StagedBlob for StagedBytes {
    fn blob(&self) -> Blob {
        self.blob
    }

    fn size(&self) -> u64 {
        self.data.len() as u64
    }

    fn open(&self) -> io::Result<Box<dyn Read + Send + '_>> {
        Ok(Box::new(&self.data[..]))
    }
}

/// A blob store in memory, for tests: a [`Publisher`] whose blobs a
/// consumer reads back, since it is also a [`BlobRetriever`] (Go's
/// `InMemoryPublisher` and its `Retriever`).
///
/// Clones share the store: give one to the producer and another to a
/// consumer.
///
/// ```no_run
/// use hollow_native::consumer::Consumer;
/// use hollow_native::producer::{InMemoryBlobStager, InMemoryPublisher, Producer};
///
/// let store = InMemoryPublisher::new();
/// let mut producer = Producer::builder(store.clone()).blob_stager(InMemoryBlobStager).build()?;
/// let consumer = Consumer::builder(store.clone()).build();
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Default)]
pub struct InMemoryPublisher {
    blobs: Arc<RwLock<BTreeMap<String, Arc<[u8]>>>>,
}

impl InMemoryPublisher {
    /// An empty store.
    pub fn new() -> InMemoryPublisher {
        InMemoryPublisher::default()
    }

    /// The bytes of `blob`, as published (compressed), if the store holds
    /// it.
    pub fn get(&self, blob: &Blob) -> Option<Arc<[u8]>> {
        read_lock(&self.blobs).get(&blob.to_string()).cloned()
    }

    /// The blobs the store holds, in name order.
    pub fn blobs(&self) -> Vec<Blob> {
        read_lock(&self.blobs)
            .keys()
            .filter_map(|name| Blob::from_local_name(name))
            .collect()
    }

    /// The blobs of `kind` that apply to `from`.
    fn deltas_from(&self, reverse: bool, from: i64) -> Vec<Blob> {
        self.blobs()
            .into_iter()
            .filter(|b| match *b {
                Blob::Delta { from: f, .. } => !reverse && f == from,
                Blob::ReverseDelta { from: f, .. } => reverse && f == from,
                _ => false,
            })
            .collect()
    }
}

fn read_lock<T>(lock: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(PoisonError::into_inner)
}

fn write_lock<T>(lock: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(PoisonError::into_inner)
}

impl Publisher for InMemoryPublisher {
    fn publish(&self, blob: &dyn StagedBlob) -> io::Result<()> {
        let mut data = Vec::with_capacity(usize::try_from(blob.size()).unwrap_or(0));
        blob.open()?.read_to_end(&mut data)?;
        write_lock(&self.blobs).insert(blob.blob().to_string(), Arc::from(data));
        Ok(())
    }

    /// Removes the blob: the store withdraws, as Go's does.
    fn withdraw(&self, blob: &Blob) -> io::Result<()> {
        write_lock(&self.blobs).remove(&blob.to_string());
        Ok(())
    }
}

/// Retrieves what the store holds, choosing among several deltas from one
/// version with [`choose_delta`](crate::consumer::choose_delta).
impl BlobRetriever for InMemoryPublisher {
    fn snapshot(&self, desired_version: i64) -> io::Result<Option<Blob>> {
        Ok(self
            .blobs()
            .into_iter()
            .filter(|b| matches!(*b, Blob::Snapshot { version } if version <= desired_version))
            .max_by_key(|b| b.to_version()))
    }

    fn delta(&self, current_version: i64, desired_version: i64) -> io::Result<Option<Blob>> {
        Ok(choose_delta(
            &self.deltas_from(false, current_version),
            desired_version,
        ))
    }

    fn reverse_delta(
        &self,
        current_version: i64,
        desired_version: i64,
    ) -> io::Result<Option<Blob>> {
        Ok(choose_delta(
            &self.deltas_from(true, current_version),
            desired_version,
        ))
    }

    fn open(&self, blob: &Blob) -> io::Result<Box<dyn Read + Send>> {
        match self.get(blob) {
            Some(data) => Ok(Box::new(io::Cursor::new(data))),
            None => Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("the store holds no {blob}"),
            )),
        }
    }
}

impl fmt::Debug for InMemoryPublisher {
    /// The blobs held.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InMemoryPublisher")
            .field("blobs", &self.blobs())
            .finish()
    }
}
