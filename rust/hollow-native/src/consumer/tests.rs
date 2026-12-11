// SPDX-License-Identifier: Apache-2.0

//! The consumer's behaviour, over blob stores built from the delta chains
//! Java wrote (`tests/data`, see the README there): the transitions Java's
//! `HollowConsumer` takes, failed and cancelled refreshes, double snapshot
//! settings, listener events in Java's order, never landing on a rejected
//! cycle's version, attachments, readers during refreshes, re-entrant
//! calls, the filesystem retriever and the follower.

use std::collections::{BTreeMap, HashMap};
use std::io::{self, Cursor, Read};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::thread;
use std::time::{Duration, Instant};

use super::*;
use crate::blob::{CompressWriter, Compressor, write_announcement};
use crate::index::UniqueKeyIndex;
use crate::producer::header_tags::SCHEMA_HASH;
use crate::read::tests::data;
use crate::read::{ReadOptions, ReadState, TypeFilter};

mod attach;
mod concurrency;
mod filesystem;
mod perf;
mod refresh;

// ---------------------------------------------------------------------------
// Blob stores

/// A delta chain of `tests/data` and Java's checksum of each of its
/// versions (from the read module's delta tests).
struct Chain {
    name: &'static str,
    checksums: &'static [i32],
}

/// Lists, sets and maps; records added, removed and replaced.
const COLLECTIONS: Chain = Chain {
    name: "delta-collections",
    checksums: &[-276_998_546, -1_624_315_415, -229_555_310, 1_185_284_743],
};

/// Six versions of movies, types resharded up and down.
const RESHARD: Chain = Chain {
    name: "delta-reshard",
    checksums: &[
        360_638_574,
        -898_467_193,
        1_701_092_157,
        -1_215_985_357,
        1_372_366_127,
        -1_090_950_741,
    ],
};

/// Four versions of movies; the data model changes at 3, and there is a
/// snapshot of version 4 as well as of 1.
const MODEL: Chain = Chain {
    name: "delta-model",
    checksums: &[],
};

impl Chain {
    /// The number of versions; the model chain has 4.
    fn versions(&self) -> i64 {
        if self.checksums.is_empty() {
            4
        } else {
            self.checksums.len() as i64
        }
    }

    /// Every blob of the chain, by its name in a blob store.
    fn blobs(&self) -> Vec<(Blob, Vec<u8>)> {
        let mut blobs = Vec::new();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
        for v in 1..=self.versions() {
            let snapshot = format!("{}-snapshot-{v}.blob", self.name);
            if dir.join(&snapshot).exists() {
                blobs.push((Blob::Snapshot { version: v }, data(&snapshot)));
            }
            if v > 1 {
                let delta = format!("{}-delta-{}-{v}.blob", self.name, v - 1);
                let reverse = format!("{}-reversedelta-{v}-{}.blob", self.name, v - 1);
                blobs.push((Blob::Delta { from: v - 1, to: v }, data(&delta)));
                blobs.push((Blob::ReverseDelta { from: v, to: v - 1 }, data(&reverse)));
            }
        }
        blobs
    }

    /// An in-memory store of the chain.
    fn store(&self) -> MemStore {
        MemStore::new(self.blobs())
    }

    /// Writes the chain into `dir`, in Hollow's filesystem layout.
    fn write_to(&self, dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        for (blob, bytes) in self.blobs() {
            std::fs::write(blob.local_path(dir), bytes).unwrap();
        }
    }
}

/// A blob store in memory, which records the blobs it opens.
#[derive(Default)]
struct MemStore {
    blobs: Mutex<HashMap<Blob, Arc<[u8]>>>,
    opened: Mutex<Vec<Blob>>,
}

impl MemStore {
    fn new(blobs: impl IntoIterator<Item = (Blob, Vec<u8>)>) -> MemStore {
        MemStore {
            blobs: Mutex::new(blobs.into_iter().map(|(b, d)| (b, d.into())).collect()),
            opened: Mutex::default(),
        }
    }

    /// The store without the named blobs.
    fn without(self, names: &[&str]) -> MemStore {
        for name in names {
            let blob = Blob::from_local_name(name).unwrap();
            assert!(self.blobs.lock().unwrap().remove(&blob).is_some(), "{name}");
        }
        self
    }

    /// The store with the named blob truncated to half its length: it
    /// fails to load.
    fn corrupt(self, name: &str) -> MemStore {
        let blob = Blob::from_local_name(name).unwrap();
        let mut blobs = self.blobs.lock().unwrap();
        let bytes = blobs.get_mut(&blob).unwrap();
        *bytes = bytes[..bytes.len() / 2].into();
        drop(blobs);
        self
    }

    /// The names of the blobs opened since the last call.
    fn take_opened(&self) -> Vec<String> {
        std::mem::take(&mut *self.opened.lock().unwrap())
            .iter()
            .map(Blob::to_string)
            .collect()
    }

    fn deltas(&self, current: i64, desired: i64, reverse: bool) -> Option<Blob> {
        let candidates: Vec<Blob> = self
            .blobs
            .lock()
            .unwrap()
            .keys()
            .copied()
            .filter(|b| {
                b.from_version() == Some(current)
                    && matches!(b, Blob::ReverseDelta { .. }) == reverse
            })
            .collect();
        choose_delta(&candidates, desired)
    }
}

impl BlobRetriever for MemStore {
    fn snapshot(&self, desired: i64) -> io::Result<Option<Blob>> {
        Ok(self
            .blobs
            .lock()
            .unwrap()
            .keys()
            .copied()
            .filter(|b| matches!(b, Blob::Snapshot { version } if *version <= desired))
            .max_by_key(|b| b.to_version()))
    }

    fn delta(&self, current: i64, desired: i64) -> io::Result<Option<Blob>> {
        Ok(self.deltas(current, desired, false))
    }

    fn reverse_delta(&self, current: i64, desired: i64) -> io::Result<Option<Blob>> {
        Ok(self.deltas(current, desired, true))
    }

    fn open(&self, blob: &Blob) -> io::Result<Box<dyn Read + Send>> {
        self.opened.lock().unwrap().push(*blob);
        let bytes = self.blobs.lock().unwrap().get(blob).cloned();
        let bytes =
            bytes.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, blob.to_string()))?;
        Ok(Box::new(Cursor::new(bytes)))
    }
}

/// A retriever whose store a test can replace.
struct Switch(Mutex<Arc<MemStore>>);

impl Switch {
    fn new(store: MemStore) -> Switch {
        Switch(Mutex::new(Arc::new(store)))
    }

    fn set(&self, store: MemStore) {
        *self.0.lock().unwrap() = Arc::new(store);
    }

    fn store(&self) -> Arc<MemStore> {
        Arc::clone(&self.0.lock().unwrap())
    }
}

impl BlobRetriever for Switch {
    fn snapshot(&self, desired: i64) -> io::Result<Option<Blob>> {
        self.store().snapshot(desired)
    }

    fn delta(&self, current: i64, desired: i64) -> io::Result<Option<Blob>> {
        self.store().delta(current, desired)
    }

    fn reverse_delta(&self, current: i64, desired: i64) -> io::Result<Option<Blob>> {
        self.store().reverse_delta(current, desired)
    }

    fn open(&self, blob: &Blob) -> io::Result<Box<dyn Read + Send>> {
        self.store().open(blob)
    }
}

/// An announcement watcher whose announcement a test sets.
#[derive(Default)]
struct Announcer(Mutex<Option<VersionInfo>>);

impl Announcer {
    fn announce(&self, version: i64) {
        *self.0.lock().unwrap() = Some(VersionInfo::announced(version, BTreeMap::new()));
    }
}

impl AnnouncementWatcher for Announcer {
    fn latest(&self) -> io::Result<Option<VersionInfo>> {
        Ok(self.0.lock().unwrap().clone())
    }
}

// ---------------------------------------------------------------------------
// Listeners

/// Records every listener event, as Go's consumer tests write them.
#[derive(Default)]
struct Recorder(Mutex<Vec<String>>);

/// A version as the recorder writes it.
fn v(version: Option<i64>) -> String {
    version.map_or_else(|| "none".to_owned(), |v| v.to_string())
}

impl Recorder {
    fn push(&self, event: String) {
        self.0.lock().unwrap().push(event);
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

impl RefreshListener for Recorder {
    fn version_detected(&self, info: &VersionInfo) {
        self.push(format!("versionDetected {}", info.version));
    }

    fn refresh_started(&self, current: Option<i64>, requested: i64) {
        self.push(format!("refreshStarted {} {requested}", v(current)));
    }

    fn transitions_planned(&self, current: Option<i64>, requested: i64, plan: &[Blob]) {
        let kinds: Vec<&str> = plan.iter().map(|b| b.kind().as_str()).collect();
        self.push(format!(
            "transitionsPlanned {} {requested} [{}]",
            v(current),
            kinds.join(" ")
        ));
    }

    fn blob_loaded(&self, blob: &Blob) {
        self.push(format!("blobLoaded {blob}"));
    }

    fn snapshot_applied(&self, version: i64, _: &ReadState) {
        self.push(format!("snapshotApplied {version}"));
    }

    fn delta_applied(&self, from: i64, to: i64, _: &ReadState) {
        self.push(format!("deltaApplied {from}-{to}"));
    }

    fn snapshot_update_occurred(&self, version: i64, _: &ReadState) {
        self.push(format!("snapshotUpdateOccurred {version}"));
    }

    fn delta_update_occurred(&self, version: i64, _: &ReadState) {
        self.push(format!("deltaUpdateOccurred {version}"));
    }

    fn refresh_successful(&self, before: Option<i64>, after: Option<i64>, requested: i64) {
        self.push(format!(
            "refreshSuccessful {} {} {requested}",
            v(before),
            v(after)
        ));
    }

    fn refresh_failed(&self, before: Option<i64>, after: Option<i64>, requested: i64, _: &Error) {
        self.push(format!(
            "refreshFailed {} {} {requested}",
            v(before),
            v(after)
        ));
    }
}

/// The transitions of recorded events, as the parity dumps write them:
/// `snapshot:1,delta:2`.
fn transitions(events: &[String]) -> String {
    events
        .iter()
        .filter_map(|e| {
            if let Some(version) = e.strip_prefix("snapshotApplied ") {
                Some(format!("snapshot:{version}"))
            } else {
                let (_, to) = e.strip_prefix("deltaApplied ")?.split_once('-')?;
                Some(format!("delta:{to}"))
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// A consumer of `retriever` with `recorder` listening.
fn consumer_with(retriever: impl BlobRetriever + 'static, recorder: &Arc<Recorder>) -> Consumer {
    Consumer::builder(retriever)
        .listener(Arc::clone(recorder))
        .build()
}

/// Asserts that `bundle` is version `version` of `chain`, with its data.
fn assert_version(bundle: &Bundle, chain: &Chain, version: i64) {
    assert_eq!(bundle.version(), Some(version), "{}", chain.name);
    let tag = bundle.state().header_tags().get("hollow.blob.to.version");
    assert_eq!(tag, Some(&version.to_string()), "{}", chain.name);
    if let Some(&checksum) = chain.checksums.get(version as usize - 1) {
        assert_eq!(
            bundle.state().checksum(),
            checksum,
            "{} {version}",
            chain.name
        );
    }
}

/// A directory of its own under the system's temporary directory, deleted
/// when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!(
            "hollow-native-consumer-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Every type the consumer shares between threads is `Send + Sync`, and
/// the traits are object safe.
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
