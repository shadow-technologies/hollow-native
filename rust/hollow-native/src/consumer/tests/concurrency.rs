// SPDX-License-Identifier: Apache-2.0

//! Readers during refreshes, serialised refreshes, re-entrant calls, and
//! the follower.

use super::*;

/// Readers never wait and always see one whole version, its attachments
/// included, while refreshes move the consumer forward, backward and
/// through double snapshots.
#[test]
fn readers_see_whole_versions_during_refreshes() {
    let consumer = Arc::new(Consumer::builder(RESHARD.store()).build());
    let tag = consumer.attach(|state: &ReadState| {
        Ok::<_, String>(state.header_tags().get("hollow.blob.to.version").cloned())
    });
    consumer.refresh_to(1).unwrap();
    let stop = AtomicBool::new(false);
    let reads = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    let bundle = consumer.current();
                    let version = bundle.version().unwrap();
                    assert_version(&bundle, &RESHARD, version);
                    assert_eq!(
                        bundle.get(&tag).unwrap().as_deref(),
                        Some(&*version.to_string())
                    );
                    reads.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
        for round in 0..20 {
            for version in [3, 6, 2, 5, 1] {
                if round % 3 == 0 && version == 5 {
                    consumer.force_double_snapshot_next_update();
                }
                consumer.refresh_to(version).unwrap();
            }
        }
        stop.store(true, Ordering::Relaxed);
    });
    assert!(reads.load(Ordering::Relaxed) > 0);
}

/// A bundle taken from the consumer keeps reading its version, unchanged,
/// after the consumer has moved on.
#[test]
fn bundles_outlive_refreshes() {
    let consumer = Consumer::builder(RESHARD.store()).build();
    let bundles: Vec<_> = (1..=6).map(|v| consumer.refresh_to(v).unwrap()).collect();
    consumer.refresh_to(1).unwrap();
    for (i, bundle) in bundles.iter().enumerate() {
        assert_version(bundle, &RESHARD, i as i64 + 1);
    }
}

/// Holds every snapshot open until released, and records how many
/// refreshes read one at once.
struct Gate {
    store: MemStore,
    open: Mutex<bool>,
    opened: std::sync::Condvar,
    released: AtomicBool,
    reading: AtomicUsize,
    most: AtomicUsize,
}

impl Gate {
    fn new(store: MemStore) -> Gate {
        Gate {
            store,
            open: Mutex::new(false),
            opened: std::sync::Condvar::new(),
            released: AtomicBool::new(false),
            reading: AtomicUsize::new(0),
            most: AtomicUsize::new(0),
        }
    }

    /// Waits until a snapshot is being read.
    fn wait_opened(&self) {
        let open = self.open.lock().unwrap();
        drop(self.opened.wait_while(open, |open| !*open).unwrap());
    }
}

impl BlobRetriever for Gate {
    fn snapshot(&self, desired: i64) -> io::Result<Option<Blob>> {
        self.store.snapshot(desired)
    }

    fn delta(&self, current: i64, desired: i64) -> io::Result<Option<Blob>> {
        self.store.delta(current, desired)
    }

    fn reverse_delta(&self, current: i64, desired: i64) -> io::Result<Option<Blob>> {
        self.store.reverse_delta(current, desired)
    }

    fn open(&self, blob: &Blob) -> io::Result<Box<dyn Read + Send>> {
        let now = self.reading.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(now, Ordering::SeqCst);
        *self.open.lock().unwrap() = true;
        self.opened.notify_all();
        while !self.released.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(1));
        }
        let reader = self.store.open(blob);
        self.reading.fetch_sub(1, Ordering::SeqCst);
        reader
    }
}

#[test]
fn refreshes_run_one_at_a_time() {
    let gate = Arc::new(Gate::new(RESHARD.store()));
    let consumer = Consumer::builder(Arc::clone(&gate)).build();
    thread::scope(|scope| {
        let refreshes: Vec<_> = [2, 4, 6]
            .into_iter()
            .map(|v| {
                scope.spawn({
                    let consumer = &consumer;
                    move || consumer.refresh_to(v).map(|b| b.version())
                })
            })
            .collect();
        gate.wait_opened();
        thread::sleep(Duration::from_millis(50));
        gate.released.store(true, Ordering::SeqCst);
        for refresh in refreshes {
            assert!(refresh.join().unwrap().is_ok());
        }
    });
    assert_eq!(gate.most.load(Ordering::SeqCst), 1);
}

/// A follower must read the announcement after any refresh already in
/// progress. Otherwise it can queue a stale version and roll back to it.
#[test]
fn a_follower_reads_the_announcement_under_the_refresh_lock() {
    struct Watch(std::sync::mpsc::Sender<()>);
    impl AnnouncementWatcher for Watch {
        fn latest(&self) -> io::Result<Option<VersionInfo>> {
            self.0.send(()).unwrap();
            Ok(Some(VersionInfo::new(3)))
        }
    }
    let (sent, received) = std::sync::mpsc::channel();
    let gate = Arc::new(Gate::new(RESHARD.store()));
    let consumer = Arc::new(
        Consumer::builder(Arc::clone(&gate))
            .announcement_watcher(Watch(sent))
            .build(),
    );
    thread::scope(|scope| {
        let refresh = scope.spawn(|| consumer.refresh_to(2));
        gate.wait_opened();
        let follower = Follower::spawn(Arc::clone(&consumer), Duration::from_secs(60)).unwrap();
        let early = received.recv_timeout(Duration::from_millis(100));
        gate.released.store(true, Ordering::SeqCst);
        assert_eq!(refresh.join().unwrap().unwrap().version(), Some(2));
        assert!(early.is_err(), "the watcher ran during a refresh");
        received.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(eventually(|| consumer.current().version() == Some(3)));
        follower.stop();
    });
}

/// A refresh waiting for another gives up when its token is cancelled.
#[test]
fn a_refresh_waiting_for_the_lock_honours_its_token() {
    let gate = Arc::new(Gate::new(RESHARD.store()));
    let consumer = Consumer::builder(Arc::clone(&gate)).build();
    let cancel = CancelToken::new();
    thread::scope(|scope| {
        let first = scope.spawn(|| consumer.refresh_to(1));
        gate.wait_opened();
        let waiting = scope
            .spawn(|| consumer.refresh_with(RefreshTarget::Version(VersionInfo::new(2)), &cancel));
        thread::sleep(Duration::from_millis(30));
        let cancelled = Instant::now();
        cancel.cancel();
        assert!(matches!(waiting.join().unwrap(), Err(Error::Cancelled)));
        assert!(cancelled.elapsed() < Duration::from_secs(5));
        gate.released.store(true, Ordering::SeqCst);
        assert_eq!(first.join().unwrap().unwrap().version(), Some(1));
    });
    // The cancelled refresh never started: nothing recorded of it.
    assert_eq!(consumer.metrics().refreshes_failed, 0);
}

/// Listeners may be added and removed while refreshes run, from other
/// threads and from listeners; changes take effect at the next refresh.
#[test]
fn listeners_change_during_refreshes() {
    struct AddsAnother {
        consumer: OnceLock<Weak<Consumer>>,
        added: Arc<Recorder>,
        done: AtomicBool,
    }
    impl RefreshListener for AddsAnother {
        fn refresh_started(&self, _: Option<i64>, _: i64) {
            if !self.done.swap(true, Ordering::Relaxed) {
                let consumer = self.consumer.get().unwrap().upgrade().unwrap();
                consumer.add_listener(Arc::clone(&self.added));
            }
        }
    }
    let added = Arc::new(Recorder::default());
    let adds = Arc::new(AddsAnother {
        consumer: OnceLock::new(),
        added: Arc::clone(&added),
        done: AtomicBool::new(false),
    });
    let consumer = Arc::new(
        Consumer::builder(RESHARD.store())
            .listener(Arc::clone(&adds))
            .build(),
    );
    adds.consumer.set(Arc::downgrade(&consumer)).unwrap();
    consumer.refresh_to(1).unwrap();
    assert!(
        added.take().is_empty(),
        "added during the refresh: heard from the next one"
    );
    consumer.refresh_to(2).unwrap();
    assert_eq!(transitions(&added.take()), "delta:2");

    thread::scope(|scope| {
        scope.spawn(|| {
            for _ in 0..50 {
                let id = consumer.add_listener(Recorder::default());
                assert!(consumer.remove_listener(id));
            }
        });
        for v in [3, 1, 6, 2] {
            consumer.refresh_to(v).unwrap();
        }
    });
}

/// What a re-entrant call from code running for a refresh does: it panics
/// rather than deadlocks (Go's consumer once deadlocked here), the panic
/// leaves the refresh call, and the consumer stays usable.
#[test]
fn re_entrant_calls_panic_instead_of_deadlocking() {
    struct AttachesFromListener(OnceLock<Weak<Consumer>>);
    impl RefreshListener for AttachesFromListener {
        fn refresh_successful(&self, _: Option<i64>, _: Option<i64>, _: i64) {
            let consumer = self.0.get().unwrap().upgrade().unwrap();
            let _ = consumer.attach(|_: &ReadState| Ok::<_, String>(()));
        }
    }
    let listener = Arc::new(AttachesFromListener(OnceLock::new()));
    let consumer = Arc::new(
        Consumer::builder(RESHARD.store())
            .listener(Arc::clone(&listener))
            .build(),
    );
    listener.0.set(Arc::downgrade(&consumer)).unwrap();
    let panicked = panic::catch_unwind(AssertUnwindSafe(|| consumer.refresh_to(1)));
    let message = panic_message(panicked.unwrap_err());
    assert!(message.contains("would wait for the refresh"), "{message}");
    // The refresh had published its version; the lock was released.
    assert_eq!(consumer.current().version(), Some(1));
    assert!(consumer.wait_for_initial_load(Duration::ZERO));
    let consumer = Arc::try_unwrap(consumer).ok().unwrap();
    drop(listener);
    // The listener is still registered, and its consumer gone: it panics.
    assert!(panic::catch_unwind(AssertUnwindSafe(|| consumer.refresh_to(2))).is_err());
    assert_eq!(consumer.current().version(), Some(2));

    // An attachment builder that refreshes, on a helper thread of a
    // parallel build or on the refreshing thread.
    struct Refreshes(OnceLock<Weak<Consumer>>);
    impl Attach for Refreshes {
        type Value = ();
        type Error = String;
        fn build(&self, _: &ReadState) -> Result<(), String> {
            let consumer = self.0.get().unwrap().upgrade().unwrap();
            consumer.refresh_to(3).map(drop).map_err(|e| e.to_string())
        }
    }
    let consumer = Arc::new(
        Consumer::builder(RESHARD.store())
            .read_options(ReadOptions::new().max_threads(4))
            .build(),
    );
    let refreshes = Refreshes(OnceLock::new());
    refreshes.0.set(Arc::downgrade(&consumer)).unwrap();
    let handles: Vec<_> = (0..3)
        .map(|_| consumer.attach(|_: &ReadState| Ok::<_, String>(())))
        .collect();
    let _refreshing = consumer.attach(refreshes);
    let panicked = panic::catch_unwind(AssertUnwindSafe(|| consumer.refresh_to(1)));
    let message = panic_message(panicked.unwrap_err());
    assert!(message.contains("would wait for the refresh"), "{message}");
    assert_eq!(consumer.current().version(), None, "nothing published");
    drop(handles);
}

#[test]
fn a_panicking_metrics_collector_cannot_hide_the_initial_load() {
    struct Panics;
    impl MetricsCollector for Panics {
        fn collect(&self, _: &Metrics) {
            panic!("collector failed");
        }
    }
    let consumer = Consumer::builder(COLLECTIONS.store())
        .metrics_collector(Panics)
        .build();
    let panicked = panic::catch_unwind(AssertUnwindSafe(|| consumer.refresh_to(1)));
    assert_eq!(panic_message(panicked.unwrap_err()), "collector failed");
    assert_eq!(consumer.current().version(), Some(1));
    assert!(consumer.wait_for_initial_load(Duration::ZERO));
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_default()
}

/// Polls `condition` for up to ten seconds.
fn eventually(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    false
}

/// The follower refreshes to each version announced in the directory, and
/// stops at once when dropped, even in the middle of a long interval.
#[test]
fn the_follower_follows_announcements_and_stops_when_dropped() {
    let dir = TempDir::new("follower");
    RESHARD.write_to(dir.path());
    let consumer = Arc::new(
        Consumer::builder(FilesystemRetriever::new(dir.path()))
            .announcement_watcher(FilesystemAnnouncementWatcher::new(dir.path()))
            .build(),
    );
    let follower = Follower::spawn(Arc::clone(&consumer), Duration::from_millis(10)).unwrap();
    assert!(
        !consumer.wait_for_initial_load(Duration::from_millis(50)),
        "nothing announced"
    );
    write_announcement(dir.path(), 2).unwrap();
    assert!(consumer.wait_for_initial_load(Duration::from_secs(10)));
    assert!(eventually(|| consumer.current().version() == Some(2)));
    write_announcement(dir.path(), 5).unwrap();
    assert!(eventually(|| consumer.current().version() == Some(5)));
    write_announcement(dir.path(), 3).unwrap();
    assert!(eventually(|| consumer.current().version() == Some(3)));
    assert!(format!("{follower:?}").contains("running: true"));
    follower.stop();

    // A follower in a long interval stops at once.
    let follower = Follower::spawn(Arc::clone(&consumer), Duration::from_secs(3600)).unwrap();
    thread::sleep(Duration::from_millis(20));
    let dropped = Instant::now();
    drop(follower);
    assert!(dropped.elapsed() < Duration::from_secs(5));
    assert_eq!(Arc::strong_count(&consumer), 1, "the thread is gone");
}

/// Without a watcher, the follower moves to the newest version.
#[test]
fn the_follower_without_a_watcher_moves_to_the_latest_version() {
    let consumer = Arc::new(Consumer::builder(COLLECTIONS.store()).build());
    let follower = Follower::spawn(Arc::clone(&consumer), Duration::from_millis(10)).unwrap();
    assert!(consumer.wait_for_initial_load(Duration::from_secs(10)));
    assert!(eventually(|| consumer.current().version() == Some(4)));
    assert_eq!(follower.consumer().current().version(), Some(4));
}

/// A listener that panics does not stop the follower.
#[test]
fn the_follower_survives_a_panicking_listener() {
    struct PanicsOnce(AtomicBool);
    impl RefreshListener for PanicsOnce {
        fn refresh_started(&self, _: Option<i64>, _: i64) {
            assert!(
                self.0.swap(true, Ordering::Relaxed),
                "the first refresh panics"
            );
        }
    }
    let consumer = Arc::new(
        Consumer::builder(COLLECTIONS.store())
            .listener(PanicsOnce(AtomicBool::new(false)))
            .build(),
    );
    let _follower = Follower::spawn(Arc::clone(&consumer), Duration::from_millis(10)).unwrap();
    assert!(consumer.wait_for_initial_load(Duration::from_secs(10)));
    assert_eq!(consumer.current().version(), Some(4));
    // The panic is counted.
    assert_eq!(consumer.metrics().follower_panics, 1);
}

/// A watcher that fails (a corrupt announcement file) is reported at every
/// check, to the listeners and the metrics, and the follower goes on once
/// it is readable again. It used to drop the error: refreshes stopped for
/// good, and nothing said so.
#[test]
fn the_follower_reports_a_failing_watcher() {
    #[derive(Default)]
    struct Watches(AtomicUsize);
    impl RefreshListener for Watches {
        fn watch_failed(&self, error: &Error) {
            assert!(matches!(error, Error::Watcher(_)), "{error}");
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
    let dir = TempDir::new("follower-watch");
    RESHARD.write_to(dir.path());
    std::fs::write(
        dir.path().join(crate::blob::ANNOUNCEMENT_FILE),
        "not a version",
    )
    .unwrap();
    let watches = Arc::new(Watches::default());
    let consumer = Arc::new(
        Consumer::builder(FilesystemRetriever::new(dir.path()))
            .announcement_watcher(FilesystemAnnouncementWatcher::new(dir.path()))
            .listener(Arc::clone(&watches))
            .build(),
    );
    let follower = Follower::spawn(Arc::clone(&consumer), Duration::from_millis(10)).unwrap();
    assert!(eventually(|| watches.0.load(Ordering::Relaxed) >= 2));
    assert!(consumer.metrics().failed_watches >= 2);
    assert_eq!(consumer.current().version(), None);
    // A refresh to the announced version fails alike.
    assert!(matches!(consumer.refresh(), Err(Error::Watcher(_))));
    write_announcement(dir.path(), 2).unwrap();
    assert!(consumer.wait_for_initial_load(Duration::from_secs(10)));
    assert_eq!(consumer.current().version(), Some(2));
    drop(follower);
}

/// A reader returns the bundle it holds until the consumer publishes
/// another (a refresh, or a value attached), and then the new one; one per
/// thread, they follow refreshes made on another thread.
#[test]
fn readers_follow_the_current_bundle() {
    let consumer = Arc::new(Consumer::builder(COLLECTIONS.store()).build());
    let mut reader = consumer.reader();
    assert_eq!(reader.current().version(), None);
    consumer.refresh_to(1).unwrap();
    let first = Arc::clone(reader.current());
    assert_eq!(first.version(), Some(1));
    assert!(Arc::ptr_eq(&first, &consumer.current()));
    assert!(Arc::ptr_eq(reader.current(), &first), "nothing published");
    // A new bundle of the same version.
    let _versions = consumer.attach(|state: &ReadState| Ok::<_, Error>(state.types().len()));
    assert!(!Arc::ptr_eq(reader.current(), &first));
    assert!(Arc::ptr_eq(reader.current(), &consumer.current()));

    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        let readers: Vec<_> = (0..3)
            .map(|_| {
                let mut reader = consumer.reader();
                let stop = &stop;
                scope.spawn(move || {
                    let mut seen = std::collections::HashSet::new();
                    while !stop.load(Ordering::Relaxed) {
                        seen.insert(reader.current().version());
                    }
                    seen.insert(reader.current().version());
                    seen
                })
            })
            .collect();
        for v in [2, 3, 4] {
            consumer.refresh_to(v).unwrap();
            thread::sleep(Duration::from_millis(5));
        }
        stop.store(true, Ordering::Relaxed);
        for r in readers {
            let seen = r.join().unwrap();
            assert!(seen.contains(&Some(4)), "{seen:?}");
            assert!(seen.iter().all(|v| matches!(v, Some(1..=4))), "{seen:?}");
        }
    });
}
