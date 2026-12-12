// SPDX-License-Identifier: Apache-2.0

//! What producers, consumers and tools share about Hollow blobs: the header
//! every blob starts with, the kinds of blob and their file names,
//! compression, and the announcement file of Hollow's filesystem layout.
//!
//! A *blob* is one file of a Hollow blob store. A [snapshot](BlobKind::Snapshot)
//! holds a whole state of the data set, a [delta](BlobKind::Delta) turns one
//! state into the next, and a [reverse delta](BlobKind::ReverseDelta) turns
//! it back. Every state has a *randomized tag*, a random 64-bit number; each
//! blob's [`BlobHeader`] names the tags of the states it leads from and to,
//! so that a consumer never applies a delta to the wrong state.
//!
//! # Filesystem layout
//!
//! Hollow's filesystem publisher, in Java, Go and here, names each blob as
//! its [`Blob`] displays (`snapshot-<version>`, `delta-<from>-<to>`,
//! `reversedelta-<from>-<to>`, `header-<version>`) and announces the latest
//! version in the file [`ANNOUNCEMENT_FILE`], which [`write_announcement`]
//! writes and [`read_announcement`] reads.
//!
//! # Coming from Java
//!
//! [`BlobHeader`] is `HollowBlobHeader`, read and written by
//! `HollowBlobHeaderReader` and `HollowBlobHeaderWriter`. [`Compressor`] is
//! `HollowProducer.BlobCompressor`. [`Blob`] is the identity of
//! `HollowConsumer.Blob`, `HollowProducer.Blob` and `HeaderBlob`, and
//! [`BlobKind`] their `BlobType` (with the header as a fourth kind).

use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

mod error;
mod header;

pub use error::DecodeError;
pub use header::BlobHeader;

/// The header tags a [`Producer`](crate::producer::Producer) writes into
/// every state it publishes, with the names Java's `HollowStateEngine` and
/// `HollowProducer` use. Consumers read them with
/// [`ReadState::header_tags`](crate::read::ReadState::header_tags); the
/// consumer and the read side act on some of them.
pub mod header_tags {
    /// The state's version, in decimal.
    pub const TO_VERSION: &str = "hollow.blob.to.version";
    /// When the cycle started, in milliseconds since the Unix epoch.
    pub const CYCLE_START: &str = "hollow.metric.cycle.start";
    /// A hash of the data model's schemas, which a consumer compares to
    /// load a snapshot on a schema change
    /// ([`DoubleSnapshotConfig::double_snapshot_on_schema_change`](crate::consumer::DoubleSnapshotConfig::double_snapshot_on_schema_change)).
    pub const SCHEMA_HASH: &str = "hollow.schema.hash";
    /// `true` in the first state whose data model differs from the previous
    /// state's, absent otherwise.
    pub const SCHEMA_CHANGE: &str = "hollow.schema.changedFromPriorVersion";
    /// The number of the state in its delta chain, from 1 for the state that
    /// starts it.
    pub const DELTA_CHAIN_COUNTER: &str = "hollow.delta.chain.version.counter";
    /// Whether the producer used Java's partitioned ordinal map, which lets
    /// a type hold ordinals up to 2^31 - 1 instead of 2^29 - 1: the read
    /// side's default limit on max ordinals
    /// ([`ReadOptions::max_ordinal`](crate::read::ReadOptions::max_ordinal))
    /// follows it. This crate's producer, which has no partitioned ordinal
    /// map, writes `false`.
    pub const PARTITIONED_ORDINAL_MAP: &str = "hollow.partitioned.ordinal.map";
    /// The types a resharding cycle resharded, with their shard counts
    /// before and after: `Movie:(2,4) Actor:(8,4)`.
    pub const TYPE_RESHARDING_INVOKED: &str = "hollow.type.resharding.invoked";
}

/// The format version every snapshot and delta starts with (Java's
/// `HollowBlobHeader.HOLLOW_BLOB_VERSION_HEADER`). Readers refuse any other.
pub const HEADER_VERSION: i32 = 1030;

/// The kind of a blob.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlobKind {
    /// A whole state.
    Snapshot,
    /// The changes from one state to the next.
    Delta,
    /// The changes from one state back to the previous one.
    ReverseDelta,
    /// The header of a state alone: its tags and schemas, without records
    /// (Java's `HollowProducer.HeaderBlob`). A producer publishes one for
    /// every state; consumers never load it.
    Header,
}

impl BlobKind {
    /// The kind's name in Hollow's filesystem layout: `snapshot`, `delta`,
    /// `reversedelta` or `header`.
    pub fn as_str(self) -> &'static str {
        match self {
            BlobKind::Snapshot => "snapshot",
            BlobKind::Delta => "delta",
            BlobKind::ReverseDelta => "reversedelta",
            BlobKind::Header => "header",
        }
    }
}

impl fmt::Display for BlobKind {
    /// Writes [`as_str`](BlobKind::as_str).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One blob of a blob store, identified by its kind and versions: the
/// vocabulary producers publish in and consumers retrieve in. Java's
/// `HollowConsumer.Blob` and `HollowProducer.Blob` (and `HeaderBlob`)
/// without their data.
///
/// Its [`Display`](fmt::Display) is the blob's name in Hollow's filesystem
/// layout, which Java's `HollowFilesystemPublisher`, Go's and this crate's
/// filesystem publishers write: `snapshot-<version>`, `delta-<from>-<to>`,
/// `reversedelta-<from>-<to>` and `header-<version>`.
///
/// ```
/// use hollow_native::blob::Blob;
///
/// let delta = Blob::Delta { from: 3, to: 4 };
/// assert_eq!(delta.to_string(), "delta-3-4");
/// assert_eq!(Blob::from_local_name("delta-3-4"), Some(delta));
/// assert_eq!(Blob::from_local_name("snapshot-x"), None);
/// ```
///
/// A consumer's update plan holds snapshots, deltas and reverse deltas; a
/// [`BlobRetriever`](crate::consumer::BlobRetriever) never returns a header.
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
    /// The header of a version (see [`BlobKind::Header`]).
    Header {
        /// The version whose header it holds.
        version: i64,
    },
}

impl Blob {
    /// The blob's kind.
    pub fn kind(self) -> BlobKind {
        match self {
            Blob::Snapshot { .. } => BlobKind::Snapshot,
            Blob::Delta { .. } => BlobKind::Delta,
            Blob::ReverseDelta { .. } => BlobKind::ReverseDelta,
            Blob::Header { .. } => BlobKind::Header,
        }
    }

    /// The version a delta applies to; `None` for a snapshot or a header.
    pub fn from_version(self) -> Option<i64> {
        match self {
            Blob::Snapshot { .. } | Blob::Header { .. } => None,
            Blob::Delta { from, .. } | Blob::ReverseDelta { from, .. } => Some(from),
        }
    }

    /// The version the blob holds or leads to.
    pub fn to_version(self) -> i64 {
        match self {
            Blob::Snapshot { version } | Blob::Header { version } => version,
            Blob::Delta { to, .. } | Blob::ReverseDelta { to, .. } => to,
        }
    }

    /// The path of the blob in the directory `root`, under its name in
    /// Hollow's filesystem layout (its [`Display`](fmt::Display)).
    ///
    /// ```
    /// use std::path::Path;
    ///
    /// use hollow_native::blob::Blob;
    ///
    /// let path = Blob::Snapshot { version: 3 }.local_path(Path::new("/blobs"));
    /// assert_eq!(path, Path::new("/blobs/snapshot-3"));
    /// ```
    pub fn local_path(self, root: &Path) -> PathBuf {
        root.join(self.to_string())
    }

    /// The blob a file of Hollow's filesystem layout holds, from the file's
    /// name; `None` for any other name. Versions are decimal and may be
    /// negative; nothing may follow them.
    pub fn from_local_name(name: &str) -> Option<Blob> {
        let (kind, versions) = name.split_once('-')?;
        let two = || {
            // A version may be negative, so split on the separator that
            // follows a digit.
            let at = versions
                .char_indices()
                .skip(1)
                .find(|&(i, c)| c == '-' && versions.as_bytes()[i - 1].is_ascii_digit())?
                .0;
            Some((
                versions[..at].parse().ok()?,
                versions[at + 1..].parse().ok()?,
            ))
        };
        match kind {
            "snapshot" => Some(Blob::Snapshot {
                version: versions.parse().ok()?,
            }),
            "header" => Some(Blob::Header {
                version: versions.parse().ok()?,
            }),
            "delta" => two().map(|(from, to)| Blob::Delta { from, to }),
            "reversedelta" => two().map(|(from, to)| Blob::ReverseDelta { from, to }),
            _ => None,
        }
    }
}

impl fmt::Display for Blob {
    /// Writes the blob's name in Hollow's filesystem layout.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Blob::Snapshot { version } | Blob::Header { version } => {
                write!(f, "{}-{version}", self.kind())
            }
            Blob::Delta { from, to } | Blob::ReverseDelta { from, to } => {
                write!(f, "{}-{from}-{to}", self.kind())
            }
        }
    }
}

/// The file in which Hollow's filesystem announcer records the announced
/// version (Java's `HollowFilesystemAnnouncer.ANNOUNCEMENT_FILENAME`).
pub const ANNOUNCEMENT_FILE: &str = "announced.version";

/// The version announced in the directory `dir`, or `None` if nothing has
/// been announced there (Java's `HollowFilesystemAnnouncementWatcher`).
///
/// The version is the decimal number on the file's first line, surrounded
/// by optional whitespace; anything else is an error of kind
/// [`InvalidData`](io::ErrorKind::InvalidData).
pub fn read_announcement(dir: &Path) -> io::Result<Option<i64>> {
    let path = dir.join(ANNOUNCEMENT_FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let line = text.lines().next().unwrap_or_default();
    line.trim().parse().map(Some).map_err(|err| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "announcement {} does not hold a version: {err}",
                path.display()
            ),
        )
    })
}

/// Announces `version` in the directory `dir`, which must exist, as Java's
/// `HollowFilesystemAnnouncer` does: the decimal version is written to a
/// temporary file of a name no other call uses, synced, and renamed over
/// [`ANNOUNCEMENT_FILE`], so that a reader sees the previous announcement
/// or the new one, never part of a file, and announcers racing on one
/// directory each replace it whole. The directory is then synced (where
/// the platform syncs directories), so that the announcement survives a
/// crash.
///
/// A crash before the rename leaves the previous announcement (and,
/// possibly, a temporary file named `.announced.version.*.tmp`); after it,
/// the new announcement, complete, or, if the crash came before the
/// directory reached the disk, the previous one. Announce only blobs that
/// are durable themselves:
/// [`FilesystemPublisher`](crate::producer::FilesystemPublisher)'s are.
///
/// ```
/// use hollow_native::blob::{read_announcement, write_announcement};
///
/// let dir = std::env::temp_dir().join(format!("hollow-announce-doc-{}", std::process::id()));
/// std::fs::create_dir_all(&dir)?;
/// assert_eq!(read_announcement(&dir)?, None);
/// write_announcement(&dir, 20261209120000001)?;
/// assert_eq!(read_announcement(&dir)?, Some(20261209120000001));
/// # std::fs::remove_dir_all(&dir)?;
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn write_announcement(dir: &Path, version: i64) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = dir.join(ANNOUNCEMENT_FILE);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(
        ".{ANNOUNCEMENT_FILE}.{}.{n}.tmp",
        std::process::id()
    ));
    let result = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut file| {
            file.write_all(version.to_string().as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&tmp, &path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result?;
    // The announcement is visible: a failure to make it durable is not a
    // failure to announce.
    let _ = sync_dir(dir);
    Ok(())
}

/// Syncs the directory `dir`, so that the names renamed into it survive a
/// crash. Directories are synced on Unix only: elsewhere a directory cannot
/// be opened as a file (on Windows `File::open` of a directory fails), and
/// this does nothing. The rename that precedes it is still atomic there
/// (`MoveFileExW` with `MOVEFILE_REPLACE_EXISTING`, which `fs::rename`
/// uses), so a reader sees the old file or the new one, never part of
/// one; NTFS journals the rename itself.
pub(crate) fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        fs::File::open(dir)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Ok(())
    }
}

/// Compresses the blobs a producer publishes and decompresses them for a
/// consumer (Java's `HollowProducer.BlobCompressor`). The producer and its
/// consumers must be given the same one.
///
/// No codec is built in: implement this trait over the compression library
/// of your choice. [`NoCompression`] stores blobs as they are.
///
/// Both directions take their stream by value, boxed, and return a boxed
/// stream that owns it, so that a stream can cross threads and outlive the
/// call: a consumer decompresses the reader its
/// [`BlobRetriever`](crate::consumer::BlobRetriever) opened, a producer
/// compresses into the writer of its
/// [`BlobStager`](crate::producer::BlobStager). The lifetime `'a` lets a
/// caller lend a stream it keeps (`Box::new(&mut file)`) instead of giving
/// it away.
///
/// ```
/// use std::io::{self, Read, Write};
///
/// use hollow_native::blob::{CompressWriter, Compressor};
///
/// /// A compressor that stores blobs reversed, standing in for a codec.
/// struct Reversed;
///
/// struct ReversingWriter<'a> {
///     buffer: Vec<u8>,
///     sink: Box<dyn Write + Send + 'a>,
/// }
///
/// impl Write for ReversingWriter<'_> {
///     fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
///         self.buffer.extend_from_slice(buf);
///         Ok(buf.len())
///     }
///
///     fn flush(&mut self) -> io::Result<()> {
///         Ok(())
///     }
/// }
///
/// impl CompressWriter for ReversingWriter<'_> {
///     fn finish(mut self: Box<Self>) -> io::Result<()> {
///         self.buffer.reverse();
///         self.sink.write_all(&self.buffer)?;
///         self.sink.flush()
///     }
/// }
///
/// impl Compressor for Reversed {
///     fn compress<'a>(
///         &self,
///         sink: Box<dyn Write + Send + 'a>,
///     ) -> io::Result<Box<dyn CompressWriter + 'a>> {
///         Ok(Box::new(ReversingWriter { buffer: Vec::new(), sink }))
///     }
///
///     fn decompress<'a>(
///         &self,
///         mut source: Box<dyn Read + Send + 'a>,
///     ) -> io::Result<Box<dyn Read + Send + 'a>> {
///         let mut data = Vec::new();
///         source.read_to_end(&mut data)?;
///         data.reverse();
///         Ok(Box::new(io::Cursor::new(data)))
///     }
/// }
///
/// let mut stored = Vec::new();
/// let mut writer = Reversed.compress(Box::new(&mut stored))?;
/// writer.write_all(b"hollow")?;
/// writer.finish()?;
/// assert_eq!(stored, b"wolloh");
///
/// let mut text = String::new();
/// Reversed.decompress(Box::new(&stored[..]))?.read_to_string(&mut text)?;
/// assert_eq!(text, "hollow");
/// # Ok::<(), io::Error>(())
/// ```
pub trait Compressor: Send + Sync {
    /// A writer that compresses what is written to it into `sink`. Its
    /// [`finish`](CompressWriter::finish) completes the compressed stream
    /// and flushes `sink`, which it then drops.
    ///
    /// # Errors
    ///
    /// When the compressed stream cannot be started, such as a header that
    /// cannot be written.
    fn compress<'a>(
        &self,
        sink: Box<dyn Write + Send + 'a>,
    ) -> io::Result<Box<dyn CompressWriter + 'a>>;

    /// A reader of the data that `source` holds compressed.
    ///
    /// # Errors
    ///
    /// When the compressed stream cannot be opened, such as a header that
    /// does not decode. Errors while reading are the returned reader's.
    fn decompress<'a>(
        &self,
        source: Box<dyn Read + Send + 'a>,
    ) -> io::Result<Box<dyn Read + Send + 'a>>;
}

/// The writer a [`Compressor`] compresses through.
pub trait CompressWriter: Write + Send {
    /// Writes the end of the compressed stream, such as a trailer, and
    /// flushes the sink. What was written is incomplete until this returns
    /// `Ok`; dropping the writer without calling it abandons the stream.
    ///
    /// # Errors
    ///
    /// When the end of the stream cannot be written or flushed.
    fn finish(self: Box<Self>) -> io::Result<()>;
}

/// Stores blobs as they are (Java's `BlobCompressor.NO_COMPRESSION`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoCompression;

impl Compressor for NoCompression {
    fn compress<'a>(
        &self,
        sink: Box<dyn Write + Send + 'a>,
    ) -> io::Result<Box<dyn CompressWriter + 'a>> {
        Ok(Box::new(Uncompressed(sink)))
    }

    fn decompress<'a>(
        &self,
        source: Box<dyn Read + Send + 'a>,
    ) -> io::Result<Box<dyn Read + Send + 'a>> {
        Ok(source)
    }
}

/// The [`CompressWriter`] of [`NoCompression`]: writes pass through.
struct Uncompressed<'a>(Box<dyn Write + Send + 'a>);

impl Write for Uncompressed<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl CompressWriter for Uncompressed<'_> {
    fn finish(mut self: Box<Self>) -> io::Result<()> {
        self.0.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Announcers racing on one directory (two producers, or a producer
    /// and a tool) each replace the announcement whole: every write
    /// succeeds and the file always holds one of the versions. With one
    /// fixed temporary name, one announcer's rename took the other's
    /// half-written file, and the other's rename failed.
    #[test]
    fn racing_announcers_each_replace_the_announcement_whole() {
        let dir = std::env::temp_dir().join(format!("hollow-announce-race-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let versions = |t: i64| (0..200).map(move |i| 1_000_000_000_000 * (t + 1) + i);
        std::thread::scope(|s| {
            for t in 0..4 {
                let dir = &dir;
                s.spawn(move || {
                    for v in versions(t) {
                        write_announcement(dir, v).unwrap();
                        let read = read_announcement(dir).unwrap().unwrap();
                        assert!((0..4).any(|t| versions(t).any(|v| v == read)), "{read}");
                    }
                });
            }
        });
        // Nothing but the announcement is left behind.
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, [ANNOUNCEMENT_FILE]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_compression_passes_data_through() {
        let mut sink = Vec::new();
        let mut writer = NoCompression.compress(Box::new(&mut sink)).unwrap();
        writer.write_all(b"hollow").unwrap();
        writer.finish().unwrap();
        assert_eq!(sink, b"hollow");

        let source: &[u8] = b"blob";
        let mut out = String::new();
        NoCompression
            .decompress(Box::new(source))
            .unwrap()
            .read_to_string(&mut out)
            .unwrap();
        assert_eq!(out, "blob");
    }

    #[test]
    fn blob_names() {
        let root = Path::new("/blobs");
        assert_eq!(
            Blob::Delta { from: 1, to: 2 }.local_path(root),
            Path::new("/blobs/delta-1-2")
        );
        let blobs = [
            (Blob::Snapshot { version: 2 }, "snapshot-2"),
            (Blob::ReverseDelta { from: 2, to: 1 }, "reversedelta-2-1"),
            (Blob::Header { version: 7 }, "header-7"),
            (Blob::Delta { from: -3, to: -2 }, "delta--3--2"),
        ];
        for (blob, name) in blobs {
            assert_eq!(blob.to_string(), name);
            assert_eq!(Blob::from_local_name(name), Some(blob));
        }
        for name in [
            "delta-1",
            "snapshot-",
            "snapshot-1-2",
            "delta-1-2x",
            "x-1",
            "header",
        ] {
            assert_eq!(Blob::from_local_name(name), None, "{name}");
        }
    }

    #[test]
    fn announcements_round_trip_and_reject_garbage() {
        let dir =
            std::env::temp_dir().join(format!("hollow-native-announce-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_announcement(&dir).unwrap(), None);
        write_announcement(&dir, 42).unwrap();
        assert_eq!(read_announcement(&dir).unwrap(), Some(42));
        // Java reads the first line and trims it.
        fs::write(dir.join(ANNOUNCEMENT_FILE), " 43 \nignored").unwrap();
        assert_eq!(read_announcement(&dir).unwrap(), Some(43));
        fs::write(dir.join(ANNOUNCEMENT_FILE), "latest").unwrap();
        assert_eq!(
            read_announcement(&dir).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
