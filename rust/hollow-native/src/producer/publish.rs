// SPDX-License-Identifier: Apache-2.0

//! What a producer needs from its environment: staging, publishing and
//! announcing blobs, and minting versions; with the filesystem and
//! in-memory implementations.

use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::blob::Blob;
use crate::consumer::BlobRetriever;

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
    /// When the blob cannot be removed; the failure is reported to
    /// listeners as part of the cycle's error and does not stop the
    /// withdrawal of the other blobs.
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
        write: &mut dyn FnMut(&mut dyn Write) -> io::Result<()>,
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
/// `20261210143005001`.
#[derive(Clone, Copy, Debug, Default)]
pub struct VersionMinterWithCounter;

impl VersionMinter for VersionMinterWithCounter {
    fn mint(&self) -> i64 {
        todo!()
    }
}

/// Publishes blobs into a directory, in Hollow's filesystem layout: Java's
/// `HollowFilesystemPublisher`. A blob is written under a temporary name
/// and renamed (moved from the staging directory when it is on the same
/// filesystem), so that a reader never sees part of one. It withdraws a
/// failed cycle's blobs by deleting them.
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
        todo!()
    }

    fn withdraw(&self, blob: &Blob) -> io::Result<()> {
        todo!()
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
    fn announce(&self, version: i64, metadata: &BTreeMap<String, String>) -> io::Result<()> {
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
        write: &mut dyn FnMut(&mut dyn Write) -> io::Result<()>,
    ) -> io::Result<Box<dyn StagedBlob>> {
        todo!()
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
        write: &mut dyn FnMut(&mut dyn Write) -> io::Result<()>,
    ) -> io::Result<Box<dyn StagedBlob>> {
        todo!()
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
    blobs: Arc<std::sync::RwLock<BTreeMap<String, Arc<[u8]>>>>,
}

impl InMemoryPublisher {
    /// An empty store.
    pub fn new() -> InMemoryPublisher {
        InMemoryPublisher::default()
    }

    /// The bytes of `blob`, as published (compressed), if the store holds
    /// it.
    pub fn get(&self, blob: &Blob) -> Option<Arc<[u8]>> {
        todo!()
    }

    /// The blobs the store holds, in name order.
    pub fn blobs(&self) -> Vec<Blob> {
        todo!()
    }
}

impl Publisher for InMemoryPublisher {
    fn publish(&self, blob: &dyn StagedBlob) -> io::Result<()> {
        todo!()
    }

    /// Removes the blob: the store withdraws, as Go's does.
    fn withdraw(&self, blob: &Blob) -> io::Result<()> {
        todo!()
    }
}

/// Retrieves what the store holds, choosing among several deltas from one
/// version with [`choose_delta`](crate::consumer::choose_delta).
impl BlobRetriever for InMemoryPublisher {
    fn snapshot(&self, desired_version: i64) -> io::Result<Option<Blob>> {
        todo!()
    }

    fn delta(&self, current_version: i64, desired_version: i64) -> io::Result<Option<Blob>> {
        todo!()
    }

    fn reverse_delta(
        &self,
        current_version: i64,
        desired_version: i64,
    ) -> io::Result<Option<Blob>> {
        todo!()
    }

    fn open(&self, blob: &Blob) -> io::Result<Box<dyn Read + Send>> {
        todo!()
    }
}

impl fmt::Debug for InMemoryPublisher {
    /// The blobs held.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}
