// SPDX-License-Identifier: Apache-2.0

//! The filesystem retriever and announcement watcher.

use std::fs;
use std::time::SystemTime;

use super::*;

/// Writes an empty file `name` in `dir`.
fn touch(dir: &Path, name: &str) {
    fs::write(dir.join(name), b"").unwrap();
}

/// Blobs are found by their exact names: Java's prefix match would take
/// `delta-10-11` for a delta from 1. Other files, directories and names
/// that only start like a blob's are ignored.
#[test]
fn blobs_are_found_by_their_exact_names() {
    let dir = TempDir::new("exact-names");
    let d = dir.path();
    for name in [
        "snapshot-1",
        "snapshot-10",
        "delta-10-11",
        "delta-1-2",
        "reversedelta-2-1",
        "reversedelta-20-1",
        "delta-1",
        "snapshot-x",
        "delta-1-2.tmp",
        "announced.version",
    ] {
        touch(d, name);
    }
    fs::create_dir(d.join("snapshot-5")).unwrap();
    let r = FilesystemRetriever::new(d);
    assert_eq!(r.snapshot(5).unwrap(), Some(Blob::Snapshot { version: 1 }));
    assert_eq!(
        r.snapshot(10).unwrap(),
        Some(Blob::Snapshot { version: 10 })
    );
    assert_eq!(
        r.snapshot(LATEST_VERSION).unwrap(),
        Some(Blob::Snapshot { version: 10 })
    );
    assert_eq!(r.snapshot(0).unwrap(), None);
    assert_eq!(
        r.delta(1, LATEST_VERSION).unwrap(),
        Some(Blob::Delta { from: 1, to: 2 })
    );
    assert_eq!(
        r.delta(10, 11).unwrap(),
        Some(Blob::Delta { from: 10, to: 11 })
    );
    assert_eq!(r.delta(2, 3).unwrap(), None);
    assert_eq!(
        r.reverse_delta(2, 1).unwrap(),
        Some(Blob::ReverseDelta { from: 2, to: 1 })
    );
    assert_eq!(
        r.reverse_delta(20, 1).unwrap(),
        Some(Blob::ReverseDelta { from: 20, to: 1 })
    );
    assert_eq!(r.reverse_delta(1, 0).unwrap(), None);
    assert!(r.open(&Blob::Delta { from: 3, to: 4 }).is_err());
}

/// Of several deltas from one version in a directory, the retriever takes
/// the one `choose_delta` picks (Java's takes whichever is listed first).
#[test]
fn several_deltas_from_one_version_are_chosen_between() {
    let dir = TempDir::new("several-deltas");
    for name in [
        "delta-1-2",
        "delta-1-3",
        "reversedelta-3-2",
        "reversedelta-3-1",
    ] {
        touch(dir.path(), name);
    }
    let r = FilesystemRetriever::new(dir.path());
    assert_eq!(r.delta(1, 2).unwrap(), Some(Blob::Delta { from: 1, to: 2 }));
    assert_eq!(r.delta(1, 9).unwrap(), Some(Blob::Delta { from: 1, to: 3 }));
    assert_eq!(
        r.reverse_delta(3, 1).unwrap(),
        Some(Blob::ReverseDelta { from: 3, to: 1 })
    );
    assert_eq!(
        r.reverse_delta(3, 2).unwrap(),
        Some(Blob::ReverseDelta { from: 3, to: 2 })
    );
}

#[test]
fn a_missing_directory_holds_nothing() {
    let r = FilesystemRetriever::new(std::env::temp_dir().join("hollow-native-no-such-directory"));
    assert_eq!(r.snapshot(LATEST_VERSION).unwrap(), None);
    assert_eq!(r.delta(1, 2).unwrap(), None);
    assert_eq!(r.reverse_delta(2, 1).unwrap(), None);
    let consumer = Consumer::builder(r).build();
    assert!(matches!(
        consumer.refresh(),
        Err(Error::NoUpdatePlan { .. })
    ));
}

/// With a fallback, the directory is a local blob store: blobs missing
/// from it are read from the fallback and saved, once read to their end,
/// so that the next consumer reads them locally.
#[test]
fn a_fallback_makes_the_directory_a_local_cache() {
    let local = TempDir::new("cache-local");
    let remote = Arc::new(RESHARD.store());
    let consumer = Consumer::builder(
        FilesystemRetriever::new(local.path().join("blobs")).fallback(Arc::clone(&remote)),
    )
    .build();
    assert_version(&consumer.refresh_to(3).unwrap(), &RESHARD, 3);
    assert_eq!(
        remote.take_opened(),
        ["snapshot-1", "delta-1-2", "delta-2-3"]
    );
    let mut names: Vec<String> = fs::read_dir(local.path().join("blobs"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["delta-1-2", "delta-2-3", "snapshot-1"]);
    for name in &names {
        let blob = Blob::from_local_name(name).unwrap();
        let saved = fs::read(local.path().join("blobs").join(name)).unwrap();
        assert_eq!(saved, *remote.blobs.lock().unwrap()[&blob], "{name}");
    }

    // Another consumer, with the same fallback: the saved blobs are read
    // locally, the others remotely.
    let consumer = Consumer::builder(
        FilesystemRetriever::new(local.path().join("blobs")).fallback(Arc::clone(&remote)),
    )
    .build();
    assert_version(&consumer.refresh_to(4).unwrap(), &RESHARD, 4);
    assert_eq!(remote.take_opened(), ["delta-3-4"]);

    // A blob read part way is not saved, and leaves no temporary file.
    let retriever =
        FilesystemRetriever::new(local.path().join("blobs")).fallback(Arc::clone(&remote));
    let mut reader = retriever.open(&Blob::Delta { from: 4, to: 5 }).unwrap();
    let mut some = [0; 16];
    reader.read_exact(&mut some).unwrap();
    drop(reader);
    let names: Vec<String> = fs::read_dir(local.path().join("blobs"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 4, "{names:?}");
    assert!(!names.iter().any(|n| n.contains("delta-4-5")), "{names:?}");
}

/// The snapshot asked for comes from the fallback when it is not local,
/// unless a stale local one is allowed.
#[test]
fn a_stale_local_snapshot_is_used_only_when_allowed() {
    let local = TempDir::new("stale");
    touch(local.path(), "snapshot-1");
    let remote = || MemStore::new([(Blob::Snapshot { version: 3 }, Vec::new())]);
    let r = FilesystemRetriever::new(local.path()).fallback(remote());
    assert_eq!(r.snapshot(3).unwrap(), Some(Blob::Snapshot { version: 3 }));
    let r = FilesystemRetriever::new(local.path())
        .fallback(remote())
        .use_existing_stale_snapshot(true);
    assert_eq!(r.snapshot(3).unwrap(), Some(Blob::Snapshot { version: 1 }));
    // Nothing newer remotely: the local one.
    let r = FilesystemRetriever::new(local.path()).fallback(MemStore::default());
    assert_eq!(r.snapshot(3).unwrap(), Some(Blob::Snapshot { version: 1 }));
}

/// Local blobs older than the maximum age are deleted before a lookup.
#[test]
fn blobs_older_than_the_maximum_age_are_deleted() {
    let local = TempDir::new("max-age");
    for name in ["snapshot-1", "snapshot-2", "delta-1-2"] {
        touch(local.path(), name);
    }
    let old = SystemTime::now() - Duration::from_secs(3 * 24 * 3600);
    fs::File::options()
        .write(true)
        .open(local.path().join("snapshot-1"))
        .unwrap()
        .set_modified(old)
        .unwrap();
    let r = FilesystemRetriever::new(local.path()).max_blob_age(Duration::from_secs(24 * 3600));
    assert_eq!(r.snapshot(1).unwrap(), None);
    assert!(!local.path().join("snapshot-1").exists());
    assert!(local.path().join("snapshot-2").exists());
    assert_eq!(r.snapshot(5).unwrap(), Some(Blob::Snapshot { version: 2 }));
    assert!(format!("{r:?}").contains("max_blob_age"));
}

/// The announcement file holds the bare decimal version, which Java's
/// announcer writes and its watcher reads (the first line only).
#[test]
fn the_watcher_reads_the_announcement_file() {
    let dir = TempDir::new("announcement");
    let watcher = FilesystemAnnouncementWatcher::new(dir.path());
    assert_eq!(watcher.latest().unwrap(), None);
    write_announcement(dir.path(), 20_261_211_000_000_001).unwrap();
    let info = watcher.latest().unwrap().unwrap();
    assert_eq!(info.version, 20_261_211_000_000_001);
    assert!(info.announced);
    assert!(info.metadata.is_empty());
    fs::write(
        dir.path().join(crate::blob::ANNOUNCEMENT_FILE),
        "7\nignored\n",
    )
    .unwrap();
    assert_eq!(watcher.latest().unwrap().unwrap().version, 7);
    fs::write(dir.path().join(crate::blob::ANNOUNCEMENT_FILE), "latest").unwrap();
    assert!(watcher.latest().is_err());
    // A refresh reports the watcher's error.
    let consumer = Consumer::builder(MemStore::default())
        .announcement_watcher(watcher)
        .build();
    assert!(matches!(consumer.refresh(), Err(Error::Watcher(_))));
}

#[test]
fn exact_deltas_win_but_directories_and_symlinks_do_not() {
    let dir = TempDir::new("direct-deltas");
    let d = dir.path();
    for name in [
        "delta-1-2",
        "delta-1-4",
        "reversedelta-4-3",
        "reversedelta-4-1",
    ] {
        touch(d, name);
    }
    let r = FilesystemRetriever::new(d);
    assert_eq!(r.delta(1, 4).unwrap(), Some(Blob::Delta { from: 1, to: 4 }));
    assert_eq!(
        r.reverse_delta(4, 1).unwrap(),
        Some(Blob::ReverseDelta { from: 4, to: 1 })
    );
    fs::create_dir(d.join("delta-1-3")).unwrap();
    assert_eq!(r.delta(1, 3).unwrap(), Some(Blob::Delta { from: 1, to: 2 }));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(d.join("reversedelta-4-1"), d.join("reversedelta-4-2")).unwrap();
        assert_eq!(
            r.reverse_delta(4, 2).unwrap(),
            Some(Blob::ReverseDelta { from: 4, to: 3 })
        );
    }
}
