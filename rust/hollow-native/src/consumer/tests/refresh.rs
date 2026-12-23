// SPDX-License-Identifier: Apache-2.0

//! Refreshes: the transitions Java takes, failures, cancellations, double
//! snapshot settings, listener events and metrics.

use super::*;

/// The parity suite's refresh sequence (first, next, last, back to first,
/// middle, last again), with `HollowConsumer`'s transitions, through a
/// filesystem store.
#[test]
fn refresh_to_takes_hollow_consumers_transitions() {
    let dir = TempDir::new("transitions");
    RESHARD.write_to(dir.path());
    let recorder = Arc::new(Recorder::default());
    let consumer = consumer_with(FilesystemRetriever::new(dir.path()), &recorder);
    let steps = [
        (1, "snapshot:1"),
        (2, "delta:2"),
        (5, "delta:3,delta:4,delta:5"),
        (1, "delta:4,delta:3,delta:2,delta:1"),
        (3, "delta:2,delta:3"),
        (6, "delta:4,delta:5,delta:6"),
    ];
    for (version, want) in steps {
        let bundle = consumer.refresh_to(version).unwrap();
        assert_version(&bundle, &RESHARD, version);
        assert!(Arc::ptr_eq(&bundle, &consumer.current()));
        assert_eq!(transitions(&recorder.take()), want, "refresh to {version}");
    }
}

#[test]
fn refresh_without_a_watcher_moves_to_the_latest_version() {
    let consumer = Consumer::builder(COLLECTIONS.store()).build();
    let bundle = consumer.refresh().unwrap();
    assert_version(&bundle, &COLLECTIONS, 4);
}

#[test]
fn refresh_follows_the_announcement_watcher() {
    let announcer = Arc::new(Announcer::default());
    announcer.announce(3);
    let consumer = Consumer::builder(COLLECTIONS.store())
        .announcement_watcher(Arc::clone(&announcer))
        .build();
    assert_version(&consumer.refresh().unwrap(), &COLLECTIONS, 3);
    announcer.announce(2);
    assert_version(&consumer.refresh().unwrap(), &COLLECTIONS, 2);
}

#[test]
fn a_missing_announcement_keeps_the_loaded_version() {
    let announcer = Arc::new(Announcer::default());
    let recorder = Arc::new(Recorder::default());
    let store = Arc::new(COLLECTIONS.store());
    let consumer = Consumer::builder(Arc::clone(&store))
        .announcement_watcher(Arc::clone(&announcer))
        .listener(Arc::clone(&recorder))
        .build();
    announcer.announce(3);
    let bundle = consumer.refresh().unwrap();
    recorder.take();
    store.take_opened();

    *announcer.0.lock().unwrap() = None;
    assert!(Arc::ptr_eq(&consumer.refresh().unwrap(), &bundle));
    assert!(recorder.take().is_empty());
    assert!(store.take_opened().is_empty());

    announcer.announce(2);
    assert_version(&consumer.refresh().unwrap(), &COLLECTIONS, 2);
    assert_eq!(store.take_opened(), ["reversedelta-3-2"]);
}

/// Before anything is announced, a refresh publishes the empty state, as
/// Java does, without telling listeners; the next one loads a snapshot.
#[test]
fn refresh_with_nothing_announced_publishes_the_empty_state() {
    let recorder = Arc::new(Recorder::default());
    let announcer = Arc::new(Announcer::default());
    let consumer = Consumer::builder(COLLECTIONS.store())
        .listener(Arc::clone(&recorder))
        .announcement_watcher(Arc::clone(&announcer))
        .build();
    let before = consumer.current();
    let bundle = consumer.refresh().unwrap();
    assert!(
        !Arc::ptr_eq(&before, &bundle),
        "the empty state is published"
    );
    assert_eq!(bundle.version(), None);
    assert!(bundle.state().types().is_empty());
    assert!(recorder.take().is_empty());
    // Refreshing again changes nothing.
    assert!(Arc::ptr_eq(&consumer.refresh().unwrap(), &bundle));
    assert!(!consumer.wait_for_initial_load(Duration::ZERO));

    announcer.announce(2);
    assert_version(&consumer.refresh().unwrap(), &COLLECTIONS, 2);
    assert_eq!(transitions(&recorder.take()), "snapshot:1,delta:2");
    assert!(consumer.wait_for_initial_load(Duration::ZERO));
}

/// A version the store does not have: the refresh succeeds at the nearest
/// version below it, as Java's does.
#[test]
fn refresh_to_a_missing_version_stops_at_the_nearest_below() {
    let recorder = Arc::new(Recorder::default());
    let consumer = consumer_with(COLLECTIONS.store(), &recorder);
    let bundle = consumer.refresh_to(7).unwrap();
    assert_version(&bundle, &COLLECTIONS, 4);
    let events = recorder.take();
    assert_eq!(events.last().unwrap(), "refreshSuccessful none 4 7");
}

#[test]
fn refresh_to_an_unreachable_version_fails() {
    // Snapshots of versions 1 and 4; without the first, nothing reaches 1.
    let consumer = Consumer::builder(MODEL.store().without(&["snapshot-1"])).build();
    let err = consumer.refresh_to(1).unwrap_err();
    assert!(matches!(err, Error::NoUpdatePlan { requested: 1 }), "{err}");
    assert_eq!(consumer.current().version(), None);
    assert_version(&consumer.refresh_to(4).unwrap(), &MODEL, 4);
    // Moving down goes as far as reverse deltas lead, as in Java.
    assert_version(&consumer.refresh_to(0).unwrap(), &MODEL, 1);
    let err = consumer.refresh_to(0).unwrap_err();
    assert!(matches!(err, Error::NoUpdatePlan { requested: 0 }), "{err}");
    assert_version(&consumer.current(), &MODEL, 1);
}

#[test]
fn refresh_to_the_current_version_does_nothing() {
    let store = Arc::new(COLLECTIONS.store());
    let recorder = Arc::new(Recorder::default());
    let consumer = consumer_with(Arc::clone(&store), &recorder);
    let bundle = consumer.refresh_to(2).unwrap();
    recorder.take();
    store.take_opened();
    assert!(Arc::ptr_eq(&consumer.refresh_to(2).unwrap(), &bundle));
    assert!(recorder.take().is_empty());
    assert!(store.take_opened().is_empty());
}

/// Listener events come in Java's order: per delta of a delta plan,
/// each listener hears `deltaUpdateOccurred` then `deltaApplied`.
#[test]
fn listener_events_come_in_javas_order() {
    let recorder = Arc::new(Recorder::default());
    let consumer = consumer_with(COLLECTIONS.store(), &recorder);
    consumer.refresh_to(2).unwrap();
    assert_eq!(
        recorder.take(),
        [
            "versionDetected 2",
            "refreshStarted none 2",
            "transitionsPlanned none 2 [snapshot delta]",
            "blobLoaded snapshot-1",
            "snapshotApplied 1",
            "blobLoaded delta-1-2",
            "deltaApplied 1-2",
            "snapshotUpdateOccurred 2",
            "refreshSuccessful none 2 2",
        ]
    );
    consumer.refresh_to(4).unwrap();
    assert_eq!(
        recorder.take(),
        [
            "versionDetected 4",
            "refreshStarted 2 4",
            "transitionsPlanned 2 4 [delta delta]",
            "blobLoaded delta-2-3",
            "deltaUpdateOccurred 3",
            "deltaApplied 2-3",
            "blobLoaded delta-3-4",
            "deltaUpdateOccurred 4",
            "deltaApplied 3-4",
            "refreshSuccessful 2 4 4",
        ]
    );
    consumer.refresh_to(3).unwrap();
    assert_eq!(
        recorder.take(),
        [
            "versionDetected 3",
            "refreshStarted 4 3",
            "transitionsPlanned 4 3 [reversedelta]",
            "blobLoaded reversedelta-4-3",
            "deltaUpdateOccurred 3",
            "deltaApplied 4-3",
            "refreshSuccessful 4 3 3",
        ]
    );
}

/// Listeners hear events in registration order; one added twice hears
/// them twice; a removed one hears nothing from the next refresh on.
#[test]
fn listeners_are_added_and_removed() {
    let consumer = Consumer::builder(COLLECTIONS.store()).build();
    let recorder = Arc::new(Recorder::default());
    let first = consumer.add_listener(Arc::clone(&recorder));
    let second = consumer.add_listener(Arc::clone(&recorder));
    assert_ne!(first, second);
    consumer.refresh_to(1).unwrap();
    let events = recorder.take();
    assert_eq!(
        events
            .iter()
            .filter(|e| e.starts_with("refreshSuccessful"))
            .count(),
        2
    );
    assert!(consumer.remove_listener(first));
    assert!(!consumer.remove_listener(first));
    consumer.refresh_to(2).unwrap();
    assert_eq!(transitions(&recorder.take()), "delta:2");
    assert!(consumer.remove_listener(second));
    consumer.refresh_to(3).unwrap();
    assert!(recorder.take().is_empty());
}

#[derive(Default)]
struct Collected(Mutex<Vec<Metrics>>);

impl MetricsCollector for Collected {
    fn collect(&self, metrics: &Metrics) {
        self.0.lock().unwrap().push(metrics.clone());
    }
}

#[test]
fn metrics_are_collected_after_every_refresh() {
    let collected = Arc::new(Collected::default());
    struct Forward(Arc<Collected>);
    impl MetricsCollector for Forward {
        fn collect(&self, metrics: &Metrics) {
            self.0.collect(metrics);
        }
    }
    let store = COLLECTIONS.store().corrupt("delta-1-2");
    let consumer = Consumer::builder(store)
        .metrics_collector(Forward(Arc::clone(&collected)))
        .build();
    consumer.refresh_to(1).unwrap();
    consumer.refresh_to(2).unwrap_err();
    let all = collected.0.lock().unwrap().clone();
    assert_eq!(all.len(), 2);
    let (first, last) = (&all[0], &all[1]);
    assert_eq!((first.refreshes_succeeded, first.refreshes_failed), (1, 0));
    assert_eq!(first.current_version, Some(1));
    assert!(first.last_refresh_success.is_some());
    let records: usize = consumer
        .current()
        .state()
        .types()
        .iter()
        .map(|t| t.populated_ordinals().len())
        .sum();
    assert_eq!(first.total_populated_ordinals, records as u64);
    assert_eq!((last.refreshes_succeeded, last.refreshes_failed), (1, 1));
    assert_eq!(last.current_version, Some(1));
    assert_eq!(last.failed_delta_transitions, 1);
    assert_eq!(consumer.metrics(), *last);
}

/// A failed delta in a delta plan leaves the consumer on the last version
/// it reached, published; the next refresh is a double snapshot.
#[test]
fn a_failed_delta_publishes_the_last_version_reached_and_forces_a_double_snapshot() {
    let recorder = Arc::new(Recorder::default());
    let consumer = consumer_with(MODEL.store().corrupt("delta-3-4"), &recorder);
    consumer.refresh_to(1).unwrap();
    recorder.take();
    let err = consumer.refresh_to(4).unwrap_err();
    assert!(
        matches!(
            err,
            Error::Read {
                blob: Blob::Delta { from: 3, to: 4 },
                ..
            }
        ),
        "{err}"
    );
    assert_version(&consumer.current(), &MODEL, 3);
    let events = recorder.take();
    assert_eq!(events.last().unwrap(), "refreshFailed 1 3 4");
    assert_eq!(consumer.metrics().failed_delta_transitions, 1);
    assert_version(&consumer.refresh_to(4).unwrap(), &MODEL, 4);
    assert_eq!(transitions(&recorder.take()), "snapshot:4");
}

/// A snapshot plan that fails part way publishes nothing, and a plan with
/// a known failed transition is refused until the failures are cleared.
#[test]
fn a_failed_snapshot_plan_publishes_nothing() {
    let store = Arc::new(Switch::new(COLLECTIONS.store().corrupt("delta-3-4")));
    let consumer = Consumer::builder(Arc::clone(&store)).build();
    let before = consumer.refresh_to(1).unwrap();
    consumer.force_double_snapshot_next_update();
    consumer.refresh_to(4).unwrap_err();
    assert!(
        Arc::ptr_eq(&consumer.current(), &before),
        "nothing published"
    );

    store.set(COLLECTIONS.store());
    let err = consumer.refresh_to(4).unwrap_err();
    assert!(
        matches!(
            err,
            Error::KnownFailedTransition {
                blob: Blob::Delta { from: 3, to: 4 }
            }
        ),
        "{err}"
    );
    assert!(Arc::ptr_eq(&consumer.current(), &before));
    consumer.clear_failed_transitions();
    assert_eq!(consumer.metrics().failed_delta_transitions, 0);
    assert_version(&consumer.refresh_to(4).unwrap(), &COLLECTIONS, 4);
}

#[test]
fn a_corrupt_initial_snapshot_fails() {
    let consumer = Consumer::builder(COLLECTIONS.store().corrupt("snapshot-1")).build();
    let err = consumer.refresh_to(1).unwrap_err();
    assert!(
        matches!(
            err,
            Error::Read {
                blob: Blob::Snapshot { version: 1 },
                ..
            }
        ),
        "{err}"
    );
    assert_eq!(consumer.current().version(), None);
    assert_eq!(consumer.metrics().failed_snapshot_transitions, 1);
}

/// Each error of a chain describes its own layer: walking `source()` from a
/// failed refresh of a corrupt blob, no message repeats the one after it
/// (each printed its cause, which `source()` returned again).
#[test]
fn an_error_chain_says_each_thing_once() {
    let consumer = Consumer::builder(COLLECTIONS.store().corrupt("snapshot-1")).build();
    let err = consumer.refresh_to(1).unwrap_err();
    let mut messages = vec![err.to_string()];
    let mut next = std::error::Error::source(&err);
    while let Some(err) = next {
        messages.push(err.to_string());
        next = err.source();
    }
    assert!(messages.len() >= 3, "{messages:?}");
    assert_eq!(messages[0], "loading snapshot-1 failed");
    assert!(messages[1].starts_with("in "), "the type: {messages:?}");
    for pair in messages.windows(2) {
        assert!(!pair[0].contains(&pair[1]), "{messages:?}");
    }
    let joined = messages.join(": ");
    assert!(joined.contains("hollow blob"), "{joined}");
}

/// A failure mid-blob, at the first delta of a plan, leaves the consumer
/// on the bundle it had: nothing of the partial work is visible.
#[test]
fn a_truncated_delta_leaves_the_previous_bundle() {
    let consumer = Consumer::builder(RESHARD.store().corrupt("delta-1-2")).build();
    let before = consumer.refresh_to(1).unwrap();
    consumer.refresh_to(2).unwrap_err();
    assert!(Arc::ptr_eq(&consumer.current(), &before));
    assert_version(&before, &RESHARD, 1);
}

/// Without double snapshots, a missing delta is a dead end: the consumer
/// goes as far as deltas take it.
#[test]
fn without_double_snapshots_deltas_go_as_far_as_they_reach() {
    let recorder = Arc::new(Recorder::default());
    let config = DoubleSnapshotConfig {
        allow_double_snapshot: false,
        ..Default::default()
    };
    let consumer = Consumer::builder(RESHARD.store().without(&["delta-2-3"]))
        .listener(Arc::clone(&recorder))
        .double_snapshot(config)
        .build();
    consumer.refresh_to(1).unwrap();
    assert_version(&consumer.refresh_to(4).unwrap(), &RESHARD, 2);
    assert_eq!(transitions(&recorder.take()), "snapshot:1,delta:2");
}

/// Without double snapshots, a failure is remembered but does not refuse
/// plans (Java only refuses them while snapshots are allowed).
#[test]
fn without_double_snapshots_failed_transitions_are_retried() {
    let store = Arc::new(Switch::new(RESHARD.store().corrupt("delta-1-2")));
    let config = DoubleSnapshotConfig {
        allow_double_snapshot: false,
        ..Default::default()
    };
    let consumer = Consumer::builder(Arc::clone(&store))
        .double_snapshot(config)
        .build();
    consumer.refresh_to(1).unwrap();
    consumer.refresh_to(2).unwrap_err();
    store.set(RESHARD.store());
    assert_version(&consumer.refresh_to(2).unwrap(), &RESHARD, 2);
}

#[test]
fn max_deltas_before_a_double_snapshot() {
    let recorder = Arc::new(Recorder::default());
    let config = DoubleSnapshotConfig {
        max_deltas_before_double_snapshot: 2,
        ..Default::default()
    };
    let consumer = Consumer::builder(RESHARD.store())
        .listener(Arc::clone(&recorder))
        .double_snapshot(config)
        .build();
    for version in [1, 3, 4, 1] {
        assert_version(&consumer.refresh_to(version).unwrap(), &RESHARD, version);
    }
    assert_eq!(
        transitions(&recorder.take()),
        "snapshot:1,delta:2,delta:3,delta:4,snapshot:1"
    );
}

/// The schema hash an announcement carries is compared with the state's:
/// the hash of its schemas, which is what Java's producer recorded, or,
/// for a filtered consumer (whose schemas are some of the producer's), the
/// producer's hash recorded in the blob's header.
#[test]
fn a_schema_change_loads_a_snapshot() {
    for filtered in [false, true] {
        let recorder = Arc::new(Recorder::default());
        let config = DoubleSnapshotConfig {
            double_snapshot_on_schema_change: true,
            ..Default::default()
        };
        let mut builder = Consumer::builder(MODEL.store())
            .listener(Arc::clone(&recorder))
            .double_snapshot(config);
        if filtered {
            let filter = TypeFilter::new().exclude_recursive("Person");
            builder = builder.read_options(ReadOptions::new().filter(filter));
        }
        let consumer = builder.build();
        let bundle = consumer.refresh_to(1).unwrap();
        let recorded = &bundle.state().header_tags()[SCHEMA_HASH];
        if !filtered {
            // The hash of the schemas is Java's HollowSchemaHash.
            assert_eq!(
                crate::schema::schema_hash(bundle.state().types().iter().map(|t| t.schema()))
                    .to_string(),
                *recorded
            );
        }
        let info = |version, hash: &str| {
            let metadata = BTreeMap::from([(SCHEMA_HASH.to_owned(), hash.to_owned())]);
            RefreshTarget::Version(VersionInfo::announced(version, metadata))
        };
        consumer
            .refresh_with(info(2, recorded), &CancelToken::new())
            .unwrap();
        consumer
            .refresh_with(info(4, "changed"), &CancelToken::new())
            .unwrap();
        assert_eq!(
            transitions(&recorder.take()),
            "snapshot:1,delta:2,snapshot:4",
            "filtered: {filtered}"
        );
        assert_eq!(
            consumer.current().state().type_state("Person").is_none(),
            filtered
        );
    }
}

/// A filtered consumer follows deltas, as Java's does, and stays filtered.
#[test]
fn a_filtered_consumer_follows_deltas() {
    let recorder = Arc::new(Recorder::default());
    let filter = TypeFilter::new().exclude("MapOfCastToInteger");
    let consumer = Consumer::builder(COLLECTIONS.store())
        .listener(Arc::clone(&recorder))
        .read_options(ReadOptions::new().filter(filter))
        .build();
    for version in [1, 3, 2] {
        let bundle = consumer.refresh_to(version).unwrap();
        assert_eq!(bundle.version(), Some(version));
        assert!(bundle.state().type_state("MapOfCastToInteger").is_none());
        assert!(bundle.state().type_state("Catalog").is_some());
    }
    assert_eq!(
        transitions(&recorder.take()),
        "snapshot:1,delta:2,delta:3,delta:2"
    );
}

/// A consumer that starts empty loads its first snapshot even when double
/// snapshots are disallowed (Java's would stay empty).
#[test]
fn the_empty_state_loads_without_double_snapshots() {
    let config = DoubleSnapshotConfig {
        allow_double_snapshot: false,
        ..Default::default()
    };
    let consumer = Consumer::builder(COLLECTIONS.store())
        .double_snapshot(config)
        .build();
    // An empty announcement: the empty state.
    consumer.refresh_to(i64::MIN).unwrap();
    assert_version(&consumer.refresh_to(2).unwrap(), &COLLECTIONS, 2);
}

/// A retriever that cancels a token when it opens a given blob, so that
/// the read that follows sees the cancellation.
struct CancelOnOpen {
    store: MemStore,
    blob: Blob,
    cancel: CancelToken,
}

impl BlobRetriever for CancelOnOpen {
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
        let reader = self.store.open(blob);
        if *blob == self.blob {
            self.cancel.cancel();
        }
        reader
    }
}

/// A cancelled load is not a failed transition: it publishes nothing and
/// forces nothing (Go once marked it failed).
#[test]
fn a_cancelled_load_is_not_a_failed_transition() {
    let cancel = CancelToken::new();
    let recorder = Arc::new(Recorder::default());
    let store = CancelOnOpen {
        store: COLLECTIONS.store(),
        blob: Blob::Snapshot { version: 1 },
        cancel: cancel.clone(),
    };
    let consumer = consumer_with(store, &recorder);
    let target = RefreshTarget::Version(VersionInfo::new(1));
    let err = consumer.refresh_with(target, &cancel).unwrap_err();
    assert!(matches!(err, Error::Cancelled), "{err}");
    assert_eq!(consumer.current().version(), None);
    assert_eq!(consumer.metrics().failed_snapshot_transitions, 0);
    assert_eq!(consumer.metrics().refreshes_failed, 1);
    assert_eq!(recorder.take().last().unwrap(), "refreshFailed none none 1");
    assert_version(&consumer.refresh_to(1).unwrap(), &COLLECTIONS, 1);
}

/// A delta plan cancelled part way publishes nothing, and the next refresh
/// follows deltas again.
#[test]
fn a_delta_plan_cancelled_part_way_publishes_nothing() {
    let cancel = CancelToken::new();
    let recorder = Arc::new(Recorder::default());
    let store = CancelOnOpen {
        store: COLLECTIONS.store(),
        blob: Blob::Delta { from: 2, to: 3 },
        cancel: cancel.clone(),
    };
    let consumer = consumer_with(store, &recorder);
    let before = consumer.refresh_to(1).unwrap();
    recorder.take();
    let target = RefreshTarget::Version(VersionInfo::new(4));
    assert!(matches!(
        consumer.refresh_with(target, &cancel),
        Err(Error::Cancelled)
    ));
    assert!(Arc::ptr_eq(&consumer.current(), &before));
    assert_eq!(consumer.metrics().failed_delta_transitions, 0);
    recorder.take();
    assert_version(&consumer.refresh_to(4).unwrap(), &COLLECTIONS, 4);
    assert_eq!(transitions(&recorder.take()), "delta:2,delta:3,delta:4");
}

#[test]
fn a_cancelled_token_stops_a_refresh_before_it_starts() {
    let store = Arc::new(COLLECTIONS.store());
    let consumer = Consumer::builder(Arc::clone(&store)).build();
    let cancel = CancelToken::new();
    cancel.cancel();
    let target = RefreshTarget::Version(VersionInfo::new(2));
    assert!(matches!(
        consumer.refresh_with(target, &cancel),
        Err(Error::Cancelled)
    ));
    assert!(store.take_opened().is_empty());
    assert_eq!(consumer.metrics().failed_snapshot_transitions, 0);
}

/// XORs every byte with a constant: a stand-in for a codec.
struct Xor;

impl Read for XorReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(buf)?;
        buf[..n].iter_mut().for_each(|b| *b ^= 0x5a);
        Ok(n)
    }
}

struct XorReader<'a>(Box<dyn Read + Send + 'a>);

impl Compressor for Xor {
    fn compress<'a>(
        &self,
        _: Box<dyn io::Write + Send + 'a>,
    ) -> io::Result<Box<dyn CompressWriter + 'a>> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn decompress<'a>(
        &self,
        source: Box<dyn Read + Send + 'a>,
    ) -> io::Result<Box<dyn Read + Send + 'a>> {
        Ok(Box::new(XorReader(source)))
    }
}

/// A consumer with a compressor decompresses every blob with it.
#[test]
fn blobs_are_decompressed_with_the_compressor() {
    let blobs = COLLECTIONS
        .blobs()
        .into_iter()
        .map(|(blob, bytes)| (blob, bytes.iter().map(|b| b ^ 0x5a).collect()));
    let consumer = Consumer::builder(MemStore::new(blobs))
        .compressor(Xor)
        .build();
    assert_version(&consumer.refresh_to(3).unwrap(), &COLLECTIONS, 3);
    assert_version(&consumer.refresh_to(1).unwrap(), &COLLECTIONS, 1);

    // Without it, the blobs do not load.
    let blobs = COLLECTIONS
        .blobs()
        .into_iter()
        .map(|(blob, bytes)| (blob, bytes.iter().map(|b| b ^ 0x5a).collect()));
    let consumer = Consumer::builder(MemStore::new(blobs)).build();
    assert!(matches!(consumer.refresh_to(1), Err(Error::Read { .. })));
}

/// A producer publishes a cycle's blobs before validating it: a cycle that
/// failed validation from version 1 left `delta-1-2` (and its reverse
/// delta) to version 2, which was never announced; the next cycle
/// published `delta-1-3`. A consumer never lands on, nor passes through,
/// version 2, with double snapshots allowed or not.
#[test]
fn refreshes_never_land_on_a_rejected_cycle() {
    // Versions 1, 3 and 4 hold the chain's versions 1, 2 and 3; version 2
    // is a rejected cycle's (here: a copy of the delta to 2, which a
    // consumer must not take).
    let store = || {
        MemStore::new(
            COLLECTIONS
                .blobs()
                .into_iter()
                .filter(|(b, _)| *b == Blob::Snapshot { version: 1 }),
        )
    };
    let chain = MemStore::new(COLLECTIONS.blobs());
    let bytes = |name: &str| {
        let blob = Blob::from_local_name(name).unwrap();
        chain.blobs.lock().unwrap()[&blob].to_vec()
    };
    let build = || {
        let store = store();
        {
            let mut blobs = store.blobs.lock().unwrap();
            for (name, like) in [
                ("delta-1-2", "delta-1-2"),
                ("reversedelta-2-1", "reversedelta-2-1"),
                ("delta-1-3", "delta-1-2"),
                ("reversedelta-3-1", "reversedelta-2-1"),
                ("delta-3-4", "delta-2-3"),
                ("reversedelta-4-3", "reversedelta-3-2"),
            ] {
                blobs.insert(Blob::from_local_name(name).unwrap(), bytes(like).into());
            }
        }
        Arc::new(store)
    };
    // A rejected snapshot is nearer, but no delta from it leads to 4.
    let branched = build();
    branched
        .blobs
        .lock()
        .unwrap()
        .insert(Blob::Snapshot { version: 2 }, bytes("snapshot-1").into());
    let consumer = Consumer::builder(Arc::clone(&branched)).build();
    assert_eq!(consumer.refresh_to(4).unwrap().version(), Some(4));
    assert_eq!(
        branched.take_opened(),
        ["snapshot-1", "delta-1-3", "delta-3-4"]
    );

    for allow_double_snapshot in [true, false] {
        let config = DoubleSnapshotConfig {
            allow_double_snapshot,
            ..Default::default()
        };
        let store = build();
        let consumer = Consumer::builder(Arc::clone(&store))
            .double_snapshot(config)
            .build();
        consumer.refresh_to(1).unwrap();
        let bundle = consumer.refresh_to(3).unwrap();
        assert_eq!(bundle.version(), Some(3));
        assert_eq!(bundle.state().checksum(), COLLECTIONS.checksums[1]);
        let bundle = consumer.refresh_to(1).unwrap();
        assert_eq!(bundle.state().checksum(), COLLECTIONS.checksums[0]);
        let bundle = consumer.refresh().unwrap();
        assert_eq!(bundle.version(), Some(4));
        assert_eq!(bundle.state().checksum(), COLLECTIONS.checksums[2]);
        assert_eq!(
            store.take_opened(),
            [
                "snapshot-1",
                "delta-1-3",
                "reversedelta-3-1",
                "delta-1-3",
                "delta-3-4"
            ]
        );
        // Asked for the rejected version itself, the consumer goes there:
        // it is in the store, and nothing says it was rejected.
        let consumer = Consumer::builder(Arc::clone(&store))
            .double_snapshot(config)
            .build();
        consumer.refresh_to(1).unwrap();
        assert_eq!(consumer.refresh_to(2).unwrap().version(), Some(2));
    }
}

/// `choose_delta`'s rules (Go's table).
#[test]
fn choose_delta_prefers_the_delta_that_reaches_the_version() {
    let d = |from, to| Blob::Delta { from, to };
    let r = |from, to| Blob::ReverseDelta { from, to };
    assert_eq!(choose_delta(&[], 3), None);
    assert_eq!(choose_delta(&[d(1, 2), d(1, 3)], 3), Some(d(1, 3)));
    assert_eq!(choose_delta(&[d(1, 3), d(1, 2)], 2), Some(d(1, 2)));
    assert_eq!(
        choose_delta(&[d(1, 2), d(1, 3)], LATEST_VERSION),
        Some(d(1, 3))
    );
    // Every candidate passes the version: the lowest, which is not applied.
    assert_eq!(choose_delta(&[d(1, 5), d(1, 4)], 2), Some(d(1, 4)));
    assert_eq!(choose_delta(&[r(5, 3), r(5, 1)], 3), Some(r(5, 3)));
    assert_eq!(choose_delta(&[r(5, 1), r(5, 3)], 1), Some(r(5, 1)));
    assert_eq!(choose_delta(&[r(5, 2), r(5, 1)], 4), Some(r(5, 2)));
    // Of two with the same to-version, the first.
    let twins = [d(1, 2), d(1, 2)];
    assert_eq!(choose_delta(&twins, 9), Some(d(1, 2)));
}

/// The defaults are Java's.
#[test]
fn double_snapshot_defaults_are_javas() {
    let config = DoubleSnapshotConfig::default();
    assert!(config.allow_double_snapshot);
    assert_eq!(config.max_deltas_before_double_snapshot, 32);
    assert!(!config.double_snapshot_on_schema_change);
}

/// Cancels a token when the plan's last transition is applied: after every
/// blob is read, before the attachments are built.
struct CancelAfter {
    to: i64,
    cancel: CancelToken,
}

impl RefreshListener for CancelAfter {
    fn delta_applied(&self, _: i64, to: i64, _: &ReadState) {
        if to == self.to {
            self.cancel.cancel();
        }
    }

    fn snapshot_applied(&self, version: i64, _: &ReadState) {
        if version == self.to {
            self.cancel.cancel();
        }
    }
}

/// A refresh cancelled once its blobs are read does not build the
/// attachments, publishes nothing, and leaves a forced snapshot forced.
#[test]
fn a_refresh_cancelled_after_its_last_blob_publishes_nothing() {
    let cancel = CancelToken::new();
    let consumer = Consumer::builder(COLLECTIONS.store())
        .listener(CancelAfter {
            to: 4,
            cancel: cancel.clone(),
        })
        .build();
    let built = Arc::new(AtomicUsize::new(0));
    let _count = consumer.attach({
        let built = Arc::clone(&built);
        move |_: &ReadState| Ok::<_, Error>(built.fetch_add(1, Ordering::SeqCst))
    });
    let before = consumer.refresh_to(1).unwrap();
    assert_eq!(built.load(Ordering::SeqCst), 1);
    let target = RefreshTarget::Version(VersionInfo::new(4));
    assert!(matches!(
        consumer.refresh_with(target.clone(), &cancel),
        Err(Error::Cancelled)
    ));
    assert!(Arc::ptr_eq(&consumer.current(), &before));
    assert_eq!(built.load(Ordering::SeqCst), 1, "attachments were built");
    // A snapshot plan forced by `force_double_snapshot_next_update` and
    // cancelled at its end stays forced.
    let cancel = CancelToken::new();
    let consumer2 = Consumer::builder(COLLECTIONS.store())
        .listener(CancelAfter {
            to: 4,
            cancel: cancel.clone(),
        })
        .build();
    consumer2.refresh_to(1).unwrap();
    consumer2.force_double_snapshot_next_update();
    assert!(matches!(
        consumer2.refresh_with(target, &cancel),
        Err(Error::Cancelled)
    ));
    assert_eq!(consumer2.current().version(), Some(1));
    let recorder = Arc::new(Recorder::default());
    consumer2.add_listener(Arc::clone(&recorder));
    assert_version(&consumer2.refresh_to(4).unwrap(), &COLLECTIONS, 4);
    assert!(transitions(&recorder.take()).starts_with("snapshot:"));
}

/// A blob stream that does not end where the blob does (here, never)
/// does not hang a refresh: the consumer reads on past a blob's data only
/// a little, for a caching retriever to see its stream's end. It drained
/// every stream to its end.
#[test]
fn a_stream_that_does_not_end_with_its_blob_does_not_hang_a_refresh() {
    struct EndlessTail(MemStore);
    impl BlobRetriever for EndlessTail {
        fn snapshot(&self, desired: i64) -> io::Result<Option<Blob>> {
            self.0.snapshot(desired)
        }
        fn delta(&self, current: i64, desired: i64) -> io::Result<Option<Blob>> {
            self.0.delta(current, desired)
        }
        fn reverse_delta(&self, current: i64, desired: i64) -> io::Result<Option<Blob>> {
            self.0.reverse_delta(current, desired)
        }
        fn open(&self, blob: &Blob) -> io::Result<Box<dyn Read + Send>> {
            Ok(Box::new(self.0.open(blob)?.chain(io::repeat(0))))
        }
    }
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let consumer = Consumer::builder(EndlessTail(COLLECTIONS.store())).build();
        let reached = consumer.refresh_to(1).map(|b| b.version());
        let _ = done.send(reached.map_err(|e| e.to_string()));
    });
    let reached = finished
        .recv_timeout(std::time::Duration::from_secs(60))
        .expect("the refresh ends");
    assert_eq!(reached, Ok(Some(1)));
}
