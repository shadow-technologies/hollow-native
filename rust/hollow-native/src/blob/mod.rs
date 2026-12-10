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
//! Hollow's filesystem publisher, in Java, Go and here, names blobs with
//! [`local_name`] (`snapshot-<version>`, `delta-<from>-<to>`,
//! `reversedelta-<from>-<to>`) and announces the latest version in the file
//! [`ANNOUNCEMENT_FILE`], which [`write_announcement`] writes and
//! [`read_announcement`] reads.
//!
//! # Coming from Java
//!
//! [`BlobHeader`] is `HollowBlobHeader`, read and written by
//! `HollowBlobHeaderReader` and `HollowBlobHeaderWriter`. [`Compressor`] is
//! `HollowProducer.BlobCompressor` and [`BlobKind`] is
//! `HollowConsumer.Blob.BlobType`.

use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

mod error;
mod header;

pub use error::DecodeError;
pub use header::BlobHeader;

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
}

impl BlobKind {
    /// The kind's name in Hollow's filesystem layout: `snapshot`, `delta`
    /// or `reversedelta`.
    pub fn as_str(self) -> &'static str {
        match self {
            BlobKind::Snapshot => "snapshot",
            BlobKind::Delta => "delta",
            BlobKind::ReverseDelta => "reversedelta",
        }
    }
}

impl fmt::Display for BlobKind {
    /// Writes [`as_str`](BlobKind::as_str).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The file name of a blob in Hollow's filesystem layout:
/// `snapshot-<to_version>`, `delta-<from_version>-<to_version>` or
/// `reversedelta-<from_version>-<to_version>`. A snapshot's name ignores
/// `from_version`.
///
/// ```
/// use hollow_native::blob::{BlobKind, local_name};
///
/// assert_eq!(local_name(BlobKind::Snapshot, 0, 3), "snapshot-3");
/// assert_eq!(local_name(BlobKind::Delta, 3, 4), "delta-3-4");
/// assert_eq!(local_name(BlobKind::ReverseDelta, 4, 3), "reversedelta-4-3");
/// ```
pub fn local_name(kind: BlobKind, from_version: i64, to_version: i64) -> String {
    match kind {
        BlobKind::Snapshot => format!("snapshot-{to_version}"),
        BlobKind::Delta | BlobKind::ReverseDelta => format!("{kind}-{from_version}-{to_version}"),
    }
}

/// The path of a blob in the directory `root` (see [`local_name`]).
pub fn local_path(root: &Path, kind: BlobKind, from_version: i64, to_version: i64) -> PathBuf {
    root.join(local_name(kind, from_version, to_version))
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
/// temporary file which is then renamed over [`ANNOUNCEMENT_FILE`], so that
/// a reader sees the previous announcement or the new one, never part of a
/// file.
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
    let path = dir.join(ANNOUNCEMENT_FILE);
    let tmp = dir.join(format!("{ANNOUNCEMENT_FILE}.tmp"));
    fs::write(&tmp, version.to_string())?;
    fs::rename(&tmp, &path)
}

/// Compresses the blobs a producer publishes and decompresses them for a
/// consumer (Java's `HollowProducer.BlobCompressor`). The producer and its
/// consumers must be given the same one.
///
/// No codec is built in: implement this trait over the compression library
/// of your choice. [`NoCompression`] stores blobs as they are.
pub trait Compressor: Send + Sync {
    /// A writer that compresses what is written to it into `sink`. Its
    /// [`finish`](CompressWriter::finish) completes the compressed stream
    /// without closing `sink`.
    fn compress<'a>(&self, sink: &'a mut dyn Write) -> io::Result<Box<dyn CompressWriter + 'a>>;

    /// A reader of the data that `source` holds compressed.
    fn decompress<'a>(&self, source: &'a mut dyn Read) -> io::Result<Box<dyn Read + 'a>>;
}

/// The writer a [`Compressor`] compresses through.
pub trait CompressWriter: Write {
    /// Writes the end of the compressed stream, such as a trailer, and
    /// flushes it. What was written is incomplete until this returns `Ok`.
    fn finish(self: Box<Self>) -> io::Result<()>;
}

/// Stores blobs as they are (Java's `BlobCompressor.NO_COMPRESSION`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoCompression;

impl Compressor for NoCompression {
    fn compress<'a>(&self, sink: &'a mut dyn Write) -> io::Result<Box<dyn CompressWriter + 'a>> {
        Ok(Box::new(Uncompressed(sink)))
    }

    fn decompress<'a>(&self, source: &'a mut dyn Read) -> io::Result<Box<dyn Read + 'a>> {
        Ok(Box::new(source))
    }
}

/// The [`CompressWriter`] of [`NoCompression`]: writes pass through.
struct Uncompressed<'a>(&'a mut dyn Write);

impl Write for Uncompressed<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl CompressWriter for Uncompressed<'_> {
    fn finish(self: Box<Self>) -> io::Result<()> {
        self.0.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_compression_passes_data_through() {
        let mut sink = Vec::new();
        let mut writer = NoCompression.compress(&mut sink).unwrap();
        writer.write_all(b"hollow").unwrap();
        writer.finish().unwrap();
        assert_eq!(sink, b"hollow");

        let mut source: &[u8] = b"blob";
        let mut out = String::new();
        NoCompression
            .decompress(&mut source)
            .unwrap()
            .read_to_string(&mut out)
            .unwrap();
        assert_eq!(out, "blob");
    }

    #[test]
    fn blob_names() {
        let root = Path::new("/blobs");
        assert_eq!(
            local_path(root, BlobKind::Delta, 1, 2),
            Path::new("/blobs/delta-1-2")
        );
        assert_eq!(local_name(BlobKind::Snapshot, -1, 2), "snapshot-2");
        assert_eq!(local_name(BlobKind::ReverseDelta, 2, 1), "reversedelta-2-1");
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
