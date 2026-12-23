// SPDX-License-Identifier: Apache-2.0

//! Tests of the producer: the lessons of Go's `producer` tests (stage
//! order, rollback and withdrawal, restore, the integrity check through a
//! compressor, the incremental producer's closure, compaction) against the
//! in-memory store and a consumer that reads it.

use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use super::validation::{self, Outcome, ValidationStatus};
use super::*;
use crate::blob::{CompressWriter, Compressor, header_tags};
use crate::consumer::Consumer;
use crate::read::{KeyValue, ReadOptions, ReadState, TypeFilter};
use crate::schema::{self, Field, FieldType, ObjectSchema, Schema};
use crate::test_util::Rng;
use crate::write::{CompactionConfig, ObjectType, Writer};

const MODEL: &str = "Movie @PrimaryKey(id) { long id; string title; Actor lead; }
Actor @PrimaryKey(id) { long id; string name; }";

fn schemas() -> Vec<Schema> {
    schema::parse_all(MODEL).expect("schemas parse")
}

/// A minter counting from 1.
fn counter() -> impl Fn() -> i64 + Send + Sync {
    let next = AtomicI64::new(0);
    move || next.fetch_add(1, Ordering::Relaxed) + 1
}

fn producer(store: &InMemoryPublisher) -> ProducerBuilder {
    Producer::builder(store.clone())
        .blob_stager(InMemoryBlobStager)
        .version_minter(counter())
}

/// Adds a movie (id, title) led by the actor (id, name).
fn add_movie(
    w: &mut Writer<'_>,
    movie: &ObjectType,
    actor: &ObjectType,
    m: (i64, &str),
    a: (i64, &str),
) -> Result<u32, crate::write::Error> {
    let lead = w.object(actor).set_long(0, a.0).set_str(1, a.1).add()?;
    w.object(movie)
        .set_long(0, m.0)
        .set_str(1, m.1)
        .set_ref(2, lead)
        .add()
}

/// The movies of a state as (id, title, lead name), sorted.
fn movies(state: &ReadState) -> Vec<(i64, String, String)> {
    let Some(movies) = state.object_type("Movie") else {
        return Vec::new();
    };
    let actors = state.object_type("Actor").expect("actors");
    let mut out: Vec<_> = movies
        .populated_ordinals()
        .iter()
        .map(|o| {
            let lead = movies.read_ref(o, 2).and_then(|a| actors.read_str(a, 1));
            (
                movies.read_long(o, 0).unwrap_or(-1),
                movies
                    .read_str(o, 1)
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
                lead.map(|s| s.to_string()).unwrap_or_default(),
            )
        })
        .collect();
    out.sort();
    out
}

fn run(p: &mut Producer, data: &[(i64, &str, i64, &str)]) -> Result<Option<i64>, Error> {
    let movie = p.write_state().object_type("Movie")?;
    let actor = p.write_state().object_type("Actor")?;
    p.run_cycle(|c| {
        let mut w = c.writer();
        for &(id, title, aid, name) in data {
            add_movie(&mut w, &movie, &actor, (id, title), (aid, name))?;
        }
        Ok::<(), crate::write::Error>(())
    })
}

fn names(store: &InMemoryPublisher) -> Vec<String> {
    store.blobs().iter().map(ToString::to_string).collect()
}

#[test]
fn cycles_publish_a_chain_a_consumer_follows() {
    let store = InMemoryPublisher::new();
    let mut p = producer(&store).build().unwrap();
    p.initialize_data_model(&schemas()).unwrap();
    // An empty first cycle publishes nothing.
    assert_eq!(p.run_cycle(|_| Ok::<(), String>(())).unwrap(), None);
    assert!(store.blobs().is_empty());
    assert_eq!(run(&mut p, &[(1, "Alien", 10, "Weaver")]).unwrap(), Some(2));
    assert_eq!(
        run(
            &mut p,
            &[(1, "Alien", 10, "Weaver"), (2, "Heat", 11, "Pacino")]
        )
        .unwrap(),
        Some(3)
    );
    // Nothing changed: no delta, the last version returned.
    assert_eq!(
        run(
            &mut p,
            &[(2, "Heat", 11, "Pacino"), (1, "Alien", 10, "Weaver")]
        )
        .unwrap(),
        Some(3)
    );
    assert_eq!(
        names(&store),
        [
            "delta-2-3",
            "header-2",
            "header-3",
            "reversedelta-3-2",
            "snapshot-2",
            "snapshot-3"
        ]
    );
    let consumer = Consumer::builder(store.clone()).build();
    consumer.refresh_to(2).unwrap();
    let bundle = consumer.refresh_to(3).unwrap();
    assert_eq!(movies(bundle.state()), movies(p.read_state().unwrap()));
    assert_eq!(
        bundle.state().checksum(),
        p.read_state().unwrap().checksum()
    );
    let tags = bundle.state().header_tags();
    assert_eq!(tags[header_tags::TO_VERSION], "3");
    assert_eq!(tags[header_tags::DELTA_CHAIN_COUNTER], "2");
    assert_eq!(tags[header_tags::PARTITIONED_ORDINAL_MAP], "false");
    assert!(!tags.contains_key(header_tags::SCHEMA_CHANGE));
    let m = p.metrics();
    assert_eq!(
        (m.cycles_completed, m.cycles_succeeded, m.cycles_failed),
        (4, 4, 0)
    );
    assert_eq!(m.last_announced_version, Some(3));
    assert_eq!(m.total_populated_ordinals, 4);
}

#[test]
fn snapshots_every_few_states() {
    let store = InMemoryPublisher::new();
    let mut p = producer(&store)
        .num_states_between_snapshots(1)
        .build()
        .unwrap();
    p.initialize_data_model(&schemas()).unwrap();
    for i in 1..=4 {
        run(&mut p, &[(i, "m", 10, "a")]).unwrap();
    }
    let snapshots: Vec<_> = names(&store)
        .into_iter()
        .filter(|n| n.starts_with("snapshot"))
        .collect();
    assert_eq!(snapshots, ["snapshot-1", "snapshot-3"]);
    let consumer = Consumer::builder(store.clone()).build();
    let bundle = consumer.refresh_to(4).unwrap();
    assert_eq!(
        movies(bundle.state()),
        [(4, "m".to_owned(), "a".to_owned())]
    );
}

#[test]
fn only_successful_cycles_advance_the_snapshot_schedule() {
    for rejected in [2, 3] {
        let store = InMemoryPublisher::new();
        let mut p = producer(&store)
            .num_states_between_snapshots(1)
            .validator(validation::from_fn("reject", move |state| {
                if state.version == rejected {
                    Err("rejected")
                } else {
                    Ok(())
                }
            }))
            .build()
            .unwrap();
        p.initialize_data_model(&schemas()).unwrap();
        for i in 1..=4 {
            let result = run(&mut p, &[(i, "m", 10, "a")]);
            if i == rejected {
                assert!(matches!(result, Err(Error::Validation(_))));
            } else {
                assert_eq!(result.unwrap(), Some(i));
            }
        }
        let snapshots: Vec<_> = names(&store)
            .into_iter()
            .filter(|n| n.starts_with("snapshot"))
            .collect();
        assert_eq!(snapshots, ["snapshot-1", "snapshot-4"]);
    }
}

#[test]
fn a_changed_schema_publishes_a_snapshot_between_scheduled_ones() {
    for check in [true, false] {
        let store = InMemoryPublisher::new();
        let mut p = producer(&store)
            .num_states_between_snapshots(3)
            .integrity_check(check)
            .build()
            .unwrap();
        p.initialize_data_model(&schemas()).unwrap();
        run(&mut p, &[(1, "m", 10, "a")]).unwrap();
        p.initialize_data_model(&schema::parse_all("Rating { int stars; }").unwrap())
            .unwrap();
        p.restore(1, &store).unwrap();
        let rating = p.write_state().object_type("Rating").unwrap();
        p.run_cycle(|cycle| {
            cycle.writer().object(&rating).set_int(0, 5).add()?;
            Ok::<(), crate::write::Error>(())
        })
        .unwrap();
        assert!(names(&store).contains(&"snapshot-2".to_owned()));
        let consumer = Consumer::builder(store.clone()).build();
        let bundle = consumer.refresh_to(2).unwrap();
        for state in [bundle.state(), p.read_state().unwrap()] {
            assert_eq!(state.object_type("Rating").unwrap().read_int(0, 0), Some(5));
        }
        // Older stores can have a schema-changing delta without a snapshot.
        store
            .withdraw(&crate::blob::Blob::Snapshot { version: 2 })
            .unwrap();
        let mut q = producer(&store).build().unwrap();
        q.initialize_data_model(&schemas()).unwrap();
        assert!(matches!(q.restore(2, &store), Err(Error::FilteredState)));
        assert!(q.read_state().is_none());
    }
}

/// Records every event a listener receives.
#[derive(Default)]
struct Events(Mutex<Vec<String>>);

impl Events {
    fn push(&self, e: String) {
        self.0.lock().unwrap().push(e);
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

impl Listener for Events {
    fn new_delta_chain(&self, v: i64) {
        self.push(format!("new_delta_chain {v}"));
    }
    fn cycle_started(&self, v: i64) {
        self.push(format!("cycle_started {v}"));
    }
    fn populate_started(&self, _: i64) {
        self.push("populate_started".into());
    }
    fn populate_completed(&self, s: &Status<'_>) {
        self.push(format!("populate_completed {}", s.succeeded()));
    }
    fn incremental_populate_started(&self, _: i64) {
        self.push("incremental_populate_started".into());
    }
    fn incremental_populate_completed(&self, s: &Status<'_>, removed: usize, added: usize) {
        self.push(format!(
            "incremental_populate_completed {} {removed} {added}",
            s.succeeded()
        ));
    }
    fn no_delta(&self, _: i64) {
        self.push("no_delta".into());
    }
    fn publish_started(&self, _: i64) {
        self.push("publish_started".into());
    }
    fn blob_staged(&self, s: &BlobStatus<'_>) {
        self.push(format!("blob_staged {}", s.blob));
    }
    fn blob_published(&self, s: &BlobStatus<'_>) {
        self.push(format!("blob_published {}", s.blob));
    }
    fn publish_completed(&self, s: &Status<'_>) {
        self.push(format!("publish_completed {}", s.succeeded()));
    }
    fn integrity_check_started(&self, _: i64) {
        self.push("integrity_check_started".into());
    }
    fn integrity_check_completed(&self, s: &Status<'_>, state: Option<&ProducedState<'_>>) {
        let previous = state.and_then(|p| p.previous).map(|(v, _)| v);
        self.push(format!(
            "integrity_check_completed {} {previous:?}",
            s.succeeded()
        ));
    }
    fn validation_started(&self, _: i64) {
        self.push("validation_started".into());
    }
    fn validation_completed(&self, s: &ValidationStatus, _: i64, _: std::time::Duration) {
        self.push(format!("validation_completed {}", s.passed()));
    }
    fn announcement_started(&self, _: i64) {
        self.push("announcement_started".into());
    }
    fn announcement_completed(&self, s: &Status<'_>, _: Option<&ProducedState<'_>>) {
        self.push(format!("announcement_completed {}", s.succeeded()));
    }
    fn cycle_completed(&self, s: &Status<'_>, state: Option<&ProducedState<'_>>) {
        self.push(format!(
            "cycle_completed {} {:?}",
            s.succeeded(),
            state.map(|p| p.version)
        ));
    }
    fn restore_started(&self, v: i64) {
        self.push(format!("restore_started {v}"));
    }
    fn restore_completed(&self, s: &RestoreStatus<'_>) {
        self.push(format!("restore_completed {:?}", s.reached));
    }
}

/// An announcer that records versions, or fails.
#[derive(Default)]
struct Announced(Mutex<Vec<i64>>, bool);

impl Announcer for Arc<Announced> {
    fn announce(&self, v: i64, _: &std::collections::BTreeMap<String, String>) -> io::Result<()> {
        if self.1 {
            return Err(io::Error::other("announcer down"));
        }
        self.0.lock().unwrap().push(v);
        Ok(())
    }
}

#[test]
fn listeners_hear_the_stages_in_javas_order() {
    let store = InMemoryPublisher::new();
    let events = Arc::new(Events::default());
    let announced = Arc::new(Announced::default());
    let mut p = producer(&store)
        .listener(events.clone())
        .announcer(announced.clone())
        .validator(validation::from_fn("ok", |_| Ok::<(), String>(())))
        .build()
        .unwrap();
    p.initialize_data_model(&schemas()).unwrap();
    run(&mut p, &[(1, "a", 10, "x")]).unwrap();
    assert_eq!(
        events.take(),
        [
            "new_delta_chain 1",
            "cycle_started 1",
            "populate_started",
            "populate_completed true",
            "publish_started",
            "blob_staged snapshot-1",
            "blob_published snapshot-1",
            "publish_completed true",
            "integrity_check_started",
            "integrity_check_completed true None",
            "validation_started",
            "validation_completed true",
            "announcement_started",
            "announcement_completed true",
            "cycle_completed true Some(1)",
        ]
    );
    run(&mut p, &[(2, "b", 10, "x")]).unwrap();
    assert_eq!(
        events.take(),
        [
            "cycle_started 2",
            "populate_started",
            "populate_completed true",
            "publish_started",
            "blob_staged snapshot-2",
            "blob_staged delta-1-2",
            "blob_staged reversedelta-2-1",
            "blob_published delta-1-2",
            "blob_published reversedelta-2-1",
            "blob_published snapshot-2",
            "publish_completed true",
            "integrity_check_started",
            "integrity_check_completed true Some(1)",
            "validation_started",
            "validation_completed true",
            "announcement_started",
            "announcement_completed true",
            "cycle_completed true Some(2)",
        ]
    );
    run(&mut p, &[(2, "b", 10, "x")]).unwrap();
    assert_eq!(
        events.take(),
        [
            "cycle_started 3",
            "populate_started",
            "populate_completed true",
            "no_delta",
            "cycle_completed true Some(2)"
        ]
    );
    assert_eq!(*announced.0.lock().unwrap(), [1, 2]);
}

#[test]
fn a_failed_validation_rolls_back_and_withdraws() {
    let store = InMemoryPublisher::new();
    let fail = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let toggle = fail.clone();
    let mut p = producer(&store)
        .validator(validation::from_fn("toggle", move |_| {
            if toggle.load(Ordering::Relaxed) {
                Err("no")
            } else {
                Ok(())
            }
        }))
        .validator(validation::from_fn("panics", |p| {
            assert!(p.version != 3, "boom at {}", p.version);
            Ok::<(), String>(())
        }))
        .build()
        .unwrap();
    p.initialize_data_model(&schemas()).unwrap();
    run(&mut p, &[(1, "a", 10, "x")]).unwrap();
    fail.store(true, Ordering::Relaxed);
    let before = names(&store);
    let err = run(&mut p, &[(1, "a", 10, "x"), (2, "b", 11, "y")]).unwrap_err();
    let Error::Validation(status) = &err else {
        panic!("{err}")
    };
    assert_eq!(status.results().len(), 2);
    assert_eq!(status.results()[0].outcome(), Outcome::Failed);
    assert!(status.results()[1].is_passed());
    // The failed cycle's blobs are withdrawn and the producer stays on 1.
    assert_eq!(names(&store), before);
    assert_eq!(p.version(), Some(1));
    // A panicking validator is an ERROR result.
    fail.store(false, Ordering::Relaxed);
    let err = run(&mut p, &[(3, "c", 11, "y")]).unwrap_err();
    let Error::Validation(status) = &err else {
        panic!("{err}")
    };
    assert_eq!(status.results()[1].outcome(), Outcome::Error);
    assert!(
        status.results()[1].message().unwrap().contains("boom at 3"),
        "{status}"
    );
    // The next cycle continues the chain from 1.
    assert_eq!(run(&mut p, &[(4, "d", 12, "z")]).unwrap(), Some(4));
    assert!(names(&store).contains(&"delta-1-4".to_owned()));
    let consumer = Consumer::builder(store.clone()).build();
    consumer.refresh_to(1).unwrap();
    let bundle = consumer.refresh_to(4).unwrap();
    assert_eq!(
        movies(bundle.state()),
        [(4, "d".to_owned(), "z".to_owned())]
    );
    assert_eq!(p.metrics().cycles_failed, 2);
}

#[test]
fn a_failed_announcement_keeps_the_blobs() {
    let store = InMemoryPublisher::new();
    let announced = Arc::new(Announced(Mutex::default(), true));
    let mut p = producer(&store).announcer(announced).build().unwrap();
    p.initialize_data_model(&schemas()).unwrap();
    let err = run(&mut p, &[(1, "a", 10, "x")]).unwrap_err();
    assert!(matches!(err, Error::Announce { version: 1, .. }), "{err}");
    assert_eq!(names(&store), ["header-1", "snapshot-1"]);
    assert_eq!(p.version(), None);
}

#[test]
fn a_failed_populate_discards_its_records() {
    let store = InMemoryPublisher::new();
    let mut p = producer(&store).build().unwrap();
    p.initialize_data_model(&schemas()).unwrap();
    run(&mut p, &[(1, "a", 10, "x")]).unwrap();
    let movie = p.write_state().object_type("Movie").unwrap();
    let err = p
        .run_cycle(|c| {
            c.writer().object(&movie).set_long(0, 9).add()?;
            Err::<(), Box<dyn std::error::Error + Send + Sync>>("source down".into())
        })
        .unwrap_err();
    assert!(matches!(err, Error::Populate(_)));
    run(&mut p, &[(1, "a", 10, "x"), (2, "b", 10, "x")]).unwrap();
    assert_eq!(movies(p.read_state().unwrap()).len(), 2);
}

#[test]
fn restore_continues_the_chain_and_refuses_an_unreachable_version() {
    let store = InMemoryPublisher::new();
    let mut p = producer(&store)
        .num_states_between_snapshots(5)
        .build()
        .unwrap();
    p.initialize_data_model(&schemas()).unwrap();
    run(&mut p, &[(1, "a", 10, "x")]).unwrap();
    run(&mut p, &[(1, "a", 10, "x"), (2, "b", 11, "y")]).unwrap();
    let expected = p.read_state().unwrap().checksum();

    let events = Arc::new(Events::default());
    let next = AtomicI64::new(3);
    let mut q = Producer::builder(store.clone())
        .blob_stager(InMemoryBlobStager)
        .version_minter(move || next.fetch_add(1, Ordering::Relaxed))
        .listener(events.clone())
        .build()
        .unwrap();
    assert!(matches!(q.restore(2, &store), Err(Error::NoDataModel)));
    q.initialize_data_model(&schemas()).unwrap();
    let err = q.restore(7, &store).unwrap_err();
    assert!(
        matches!(
            err,
            Error::RestoreVersion {
                requested: 7,
                reached: Some(2)
            }
        ),
        "{err}"
    );
    // Version 2 has no snapshot: it is reached through the delta.
    q.restore(2, &store).unwrap();
    assert_eq!(q.version(), Some(2));
    assert_eq!(q.read_state().unwrap().checksum(), expected);
    run(&mut q, &[(2, "b", 11, "y"), (3, "c", 12, "z")]).unwrap();
    assert!(names(&store).contains(&"delta-2-3".to_owned()));
    let consumer = Consumer::builder(store.clone()).build();
    let bundle = consumer.refresh_to(3).unwrap();
    assert_eq!(movies(bundle.state()).len(), 2);
    let events = events.take();
    assert_eq!(
        &events[..6],
        [
            "restore_started 2",
            "restore_completed None",
            "restore_started 7",
            "restore_completed None",
            "restore_started 2",
            "restore_completed Some(2)"
        ]
    );
}

/// A compressor that stores blobs reversed, so that reading a blob without
/// it fails.
struct Reversed;

struct ReversingWriter<'a>(Vec<u8>, Box<dyn Write + Send + 'a>);

impl Write for ReversingWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl CompressWriter for ReversingWriter<'_> {
    fn finish(mut self: Box<Self>) -> io::Result<()> {
        self.0.reverse();
        self.1.write_all(&self.0)?;
        self.1.flush()
    }
}

impl Compressor for Reversed {
    fn compress<'a>(
        &self,
        sink: Box<dyn Write + Send + 'a>,
    ) -> io::Result<Box<dyn CompressWriter + 'a>> {
        Ok(Box::new(ReversingWriter(Vec::new(), sink)))
    }
    fn decompress<'a>(
        &self,
        mut source: Box<dyn Read + Send + 'a>,
    ) -> io::Result<Box<dyn Read + Send + 'a>> {
        let mut data = Vec::new();
        source.read_to_end(&mut data)?;
        data.reverse();
        Ok(Box::new(io::Cursor::new(data)))
    }
}

#[test]
fn the_integrity_check_and_restore_read_through_the_compressor() {
    let dir = std::env::temp_dir().join(format!("hollow-producer-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut p = Producer::builder(FilesystemPublisher::new(&dir))
        .blob_stager(FilesystemBlobStager::new(dir.join("staging")))
        .announcer(FilesystemAnnouncer::new(&dir))
        .compressor(Reversed)
        .version_minter(counter())
        .build()
        .unwrap();
    p.initialize_data_model(&schemas()).unwrap();
    run(&mut p, &[(1, "a", 10, "x")]).unwrap();
    run(&mut p, &[(2, "b", 10, "x")]).unwrap();
    assert_eq!(crate::blob::read_announcement(&dir).unwrap(), Some(2));
    let retriever = crate::consumer::FilesystemRetriever::new(&dir);
    let plain = Consumer::builder(crate::consumer::FilesystemRetriever::new(&dir)).build();
    assert!(plain.refresh_to(2).is_err(), "the blobs are compressed");
    let consumer = Consumer::builder(retriever).compressor(Reversed).build();
    assert_eq!(
        movies(consumer.refresh_to(2).unwrap().state()),
        movies(p.read_state().unwrap())
    );
    let mut q = Producer::builder(FilesystemPublisher::new(&dir))
        .compressor(Reversed)
        .build()
        .unwrap();
    q.initialize_data_model(&schemas()).unwrap();
    q.restore(2, &crate::consumer::FilesystemRetriever::new(&dir))
        .unwrap();
    // Staged files are gone once their cycle is over.
    assert_eq!(std::fs::read_dir(dir.join("staging")).unwrap().count(), 0);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn type_resharding_needs_the_integrity_check() {
    let store = InMemoryPublisher::new();
    let err = producer(&store)
        .type_resharding(true)
        .integrity_check(false)
        .build()
        .unwrap_err();
    assert!(matches!(err, Error::Config(_)));
}

#[test]
fn without_the_integrity_check_the_state_is_derived_by_the_delta() {
    let store = InMemoryPublisher::new();
    let mut p = producer(&store)
        .integrity_check(false)
        .num_states_between_snapshots(3)
        .build()
        .unwrap();
    p.initialize_data_model(&schemas()).unwrap();
    run(&mut p, &[(1, "a", 10, "x")]).unwrap();
    let first = p.read_state().unwrap().clone();
    run(&mut p, &[(2, "b", 10, "x")]).unwrap();
    // No snapshot was staged for version 2.
    assert!(!names(&store).contains(&"snapshot-2".to_owned()));
    let changes = p
        .read_state()
        .unwrap()
        .changes_since(&first)
        .expect("derived");
    assert_eq!(changes.get("Movie").unwrap().added().len(), 1);
}

fn incremental(store: &InMemoryPublisher) -> IncrementalProducer {
    let mut p = producer(store).build_incremental().unwrap();
    p.initialize_data_model(&schemas()).unwrap();
    p
}

fn change(
    p: &mut IncrementalProducer,
    adds: &[(i64, &str, i64, &str)],
    deletes: &[i64],
) -> Result<Option<i64>, Error> {
    let movie = p.write_state().object_type("Movie")?;
    let actor = p.write_state().object_type("Actor")?;
    p.run_cycle(|c| {
        for &id in deletes {
            c.changes().delete_key("Movie", id)?;
        }
        for &(id, title, aid, name) in adds {
            c.changes()
                .add_or_modify_with(|w| add_movie(w, &movie, &actor, (id, title), (aid, name)))?;
        }
        Ok::<(), crate::write::Error>(())
    })
}

#[test]
fn incremental_cycles_change_records_by_key() {
    let store = InMemoryPublisher::new();
    let events = Arc::new(Events::default());
    let mut p = incremental(&store);
    p.add_listener(events.clone());
    change(
        &mut p,
        &[(1, "a", 10, "x"), (2, "b", 10, "x"), (3, "c", 11, "y")],
        &[],
    )
    .unwrap();
    events.take();
    // Modify 1 (to a new actor), delete 3: actor 11 goes with it, actor 10
    // stays, still referenced by 2.
    change(&mut p, &[(1, "a2", 12, "z")], &[3]).unwrap();
    let state = p.read_state().unwrap();
    assert_eq!(
        movies(state),
        [
            (1, "a2".to_owned(), "z".to_owned()),
            (2, "b".to_owned(), "x".to_owned())
        ]
    );
    assert_eq!(
        state
            .object_type("Actor")
            .unwrap()
            .populated_ordinals()
            .len(),
        2
    );
    let events = events.take();
    assert!(
        events.contains(&"incremental_populate_completed true 1 1".to_owned()),
        "{events:?}"
    );
    let at = |e: &str| events.iter().position(|x| x == e).unwrap();
    assert!(at("populate_started") < at("incremental_populate_started"));
    assert!(at("incremental_populate_completed true 1 1") < at("populate_completed true"));
    // Nothing to change: no delta. Deleting an absent key does nothing.
    assert_eq!(change(&mut p, &[], &[99]).unwrap(), Some(2));
    let consumer = Consumer::builder(store.clone()).build();
    consumer.refresh_to(1).unwrap();
    assert_eq!(
        consumer.refresh_to(2).unwrap().state().checksum(),
        p.read_state().unwrap().checksum()
    );
}

#[test]
fn add_if_absent_never_replaces() {
    let store = InMemoryPublisher::new();
    let mut p = incremental(&store);
    change(&mut p, &[(1, "a", 10, "x")], &[]).unwrap();
    let movie = p.write_state().object_type("Movie").unwrap();
    let actor = p.write_state().object_type("Actor").unwrap();
    p.run_cycle(|c| {
        let ch = c.changes();
        ch.add_if_absent_with(|w| add_movie(w, &movie, &actor, (1, "replaced"), (10, "x")))?;
        ch.add_or_modify_with(|w| add_movie(w, &movie, &actor, (2, "first"), (10, "x")))?;
        // An earlier change to the key stands.
        ch.add_if_absent_with(|w| add_movie(w, &movie, &actor, (2, "second"), (10, "x")))?;
        assert_eq!(ch.len(), 2);
        Ok::<(), crate::write::Error>(())
    })
    .unwrap();
    assert_eq!(
        movies(p.read_state().unwrap()),
        [
            (1, "a".to_owned(), "x".to_owned()),
            (2, "first".to_owned(), "x".to_owned())
        ]
    );
}

#[test]
fn mutation_errors() {
    let store = InMemoryPublisher::new();
    let mut p = incremental(&store);
    change(&mut p, &[(1, "a", 10, "x")], &[]).unwrap();
    let movie = p.write_state().object_type("Movie").unwrap();
    let result = p.run_cycle(|c| {
        let ch = c.changes();
        let e = ch.delete_key("Movie", "not a long").unwrap_err();
        assert!(matches!(e, crate::write::Error::KeyMismatch { .. }), "{e}");
        let e = ch.delete_key("Movie", (1i64, 2i64)).unwrap_err();
        assert!(matches!(e, crate::write::Error::KeyMismatch { .. }), "{e}");
        let e = ch.delete_key("Nope", 1i64).unwrap_err();
        assert!(matches!(e, crate::write::Error::UnknownType { .. }), "{e}");
        // A reference to a record the mutation does not carry.
        let e = ch
            .add_or_modify_with(|w| w.object(&movie).set_long(0, 5).set_ref(2, 0).add())
            .unwrap_err();
        assert!(
            matches!(e, crate::write::Error::MutationReference { .. }),
            "{e}"
        );
        // A null key field.
        let e = ch
            .add_or_modify_with(|w| w.object(&movie).set_str(1, "t").add())
            .unwrap_err();
        assert!(matches!(e, crate::write::Error::Value { .. }), "{e}");
        ch.delete_key("Movie", &[KeyValue::Int(1)][..])?;
        // The closure fails after a valid change: nothing is applied.
        Err::<(), crate::write::Error>(crate::write::Error::CycleWritten)
    });
    assert!(matches!(result, Err(Error::Populate(_))));
    assert_eq!(movies(p.read_state().unwrap()).len(), 1);
    assert_eq!(p.version(), Some(1));
}

/// Go bug: after a restore with a changed data model, the records only a
/// deleted record referenced through a field the new model lacks were left
/// behind; the closure is found in the prior read state.
#[test]
fn the_removal_closure_follows_the_prior_state_when_the_model_changed() {
    let store = InMemoryPublisher::new();
    let wide = "Movie @PrimaryKey(id) { long id; Tag tag; } Tag { string name; }";
    let mut p = producer(&store).build_incremental().unwrap();
    p.initialize_data_model(&schema::parse_all(wide).unwrap())
        .unwrap();
    let movie = p.write_state().object_type("Movie").unwrap();
    let tag = p.write_state().object_type("Tag").unwrap();
    p.run_cycle(|c| {
        for (id, name) in [(1, "x"), (2, "y")] {
            c.changes().add_or_modify_with(|w| {
                let t = w.object(&tag).set_str(0, name).add()?;
                w.object(&movie).set_long(0, id).set_ref(1, t).add()
            })?;
        }
        Ok::<(), crate::write::Error>(())
    })
    .unwrap();
    // The new model drops Movie.tag but still has Tag.
    let narrow = "Movie @PrimaryKey(id) { long id; } Tag { string name; }";
    let mut q = Producer::builder(store.clone())
        .blob_stager(InMemoryBlobStager)
        .version_minter(|| 2)
        .build_incremental()
        .unwrap();
    q.initialize_data_model(&schema::parse_all(narrow).unwrap())
        .unwrap();
    q.restore(1, &store).unwrap();
    q.run_cycle(|c| c.changes().delete_key("Movie", 1i64))
        .unwrap();
    let state = q.read_state().unwrap();
    assert_eq!(
        state
            .object_type("Movie")
            .unwrap()
            .populated_ordinals()
            .len(),
        1
    );
    let tags = state.object_type("Tag").unwrap();
    let names: Vec<String> = tags
        .populated_ordinals()
        .iter()
        .map(|o| tags.read_str(o, 0).unwrap().to_string())
        .collect();
    assert_eq!(names, ["y"]);
}

/// A consumer's state read with a filter lacks the records, or the field
/// values, it filtered out: a producer restored from it would publish, in
/// its next cycle, a delta that adds records over live ones for every
/// unfiltered consumer (the integrity check, which compares the types both
/// states hold, would pass). Before the fix, the scenario below (Actor
/// filtered out, then a cycle that drops movie 2 and adds movie 3) published
/// a delta that an unfiltered Rust consumer refused as corrupt ("a record
/// the delta keeps is beyond its type's max ordinal"); a Java consumer keeps
/// the old records and adds the new ones. The restore is now refused; a
/// state read with a filter that left nothing out, and the blob store's,
/// restore.
#[test]
fn restore_refuses_a_filtered_state() {
    let store = InMemoryPublisher::new();
    let mut p = producer(&store).build().unwrap();
    p.initialize_data_model(&schemas()).unwrap();
    run(&mut p, &[(1, "a", 10, "x"), (2, "b", 11, "y")]).unwrap();
    run(
        &mut p,
        &[(1, "a", 10, "x"), (2, "b", 11, "y"), (3, "c", 12, "z")],
    )
    .unwrap();
    let filtered = |filter: TypeFilter| {
        let consumer = Consumer::builder(store.clone())
            .read_options(ReadOptions::new().filter(filter))
            .build();
        consumer.refresh_to(2).unwrap().state().clone()
    };
    let restored = |state: &ReadState| {
        let mut q = Producer::builder(store.clone())
            .blob_stager(InMemoryBlobStager)
            .version_minter(|| 3)
            .build()
            .unwrap();
        q.initialize_data_model(&schemas()).unwrap();
        q.restore_from_state(2, state).map(|()| q)
    };
    let without_actors = filtered(TypeFilter::new().exclude("Actor"));
    let without_titles = filtered(
        TypeFilter::new()
            .exclude("Movie")
            .include_field("Movie", "id")
            .include_field("Movie", "lead"),
    );
    for state in [&without_actors, &without_titles] {
        assert!(state.is_filtered());
        let err = restored(state).expect_err("a filtered state is refused");
        assert!(matches!(err, Error::FilteredState), "{err}");
    }
    // A filter that leaves out nothing the blobs hold, no filter, and the
    // blob store's state restore.
    let nothing = filtered(TypeFilter::new().exclude("Absent"));
    assert!(!nothing.is_filtered());
    let mut q = restored(&nothing).unwrap();
    run(&mut q, &[(3, "c", 12, "z"), (1, "a", 10, "x")]).unwrap();
    restored(&filtered(TypeFilter::new())).unwrap();
    let mut q = Producer::builder(store.clone())
        .blob_stager(InMemoryBlobStager)
        .version_minter(|| 4)
        .build()
        .unwrap();
    q.initialize_data_model(&schemas()).unwrap();
    q.restore(3, &store).unwrap();
    assert!(!q.read_state().unwrap().is_filtered());
    // The chain the restored producer continued is whole.
    let consumer = Consumer::builder(store.clone()).build();
    consumer.refresh_to(2).unwrap();
    let state = consumer.refresh_to(3).unwrap().state().clone();
    assert_eq!(
        movies(&state),
        [
            (1, "a".to_owned(), "x".to_owned()),
            (3, "c".to_owned(), "z".to_owned())
        ]
    );
}

#[test]
fn compaction_fills_holes_and_consumers_follow() {
    let store = InMemoryPublisher::new();
    let mut p = producer(&store).build().unwrap();
    p.initialize_data_model(&schemas()).unwrap();
    let mut rng = Rng::new(7);
    let all: Vec<(i64, String, i64, String)> = (0..200)
        .map(|i| (i, format!("m{i}"), i % 50, format!("a{}", i % 50)))
        .collect();
    let as_ref =
        |v: &[(i64, String, i64, String)]| -> Vec<(i64, String, i64, String)> { v.to_vec() };
    let run_owned = |p: &mut Producer, v: &[(i64, String, i64, String)]| {
        let rows: Vec<(i64, &str, i64, &str)> = v
            .iter()
            .map(|(a, b, c, d)| (*a, b.as_str(), *c, d.as_str()))
            .collect();
        run(p, &rows).unwrap()
    };
    run_owned(&mut p, &as_ref(&all));
    let kept: Vec<_> = all.iter().filter(|_| !rng.one_in(3)).cloned().collect();
    run_owned(&mut p, &kept);
    let before = movies(p.read_state().unwrap());
    let config = CompactionConfig::new(0, 0);
    // A type that depends on another compacted in the same cycle waits for
    // the next one (Java's rule): compact until nothing is left.
    let mut v = p.run_compaction_cycle(&config).unwrap().expect("compacted");
    while let Some(next) = p.run_compaction_cycle(&config).unwrap() {
        v = next;
        assert!(v < 10, "compaction does not converge");
    }
    let state = p.read_state().unwrap().clone();
    assert_eq!(movies(&state), before, "compaction keeps the data");
    let m = state.object_type("Movie").unwrap();
    assert_eq!(
        m.populated_ordinals().last().map(|o| o as usize + 1),
        Some(m.populated_ordinals().len()),
        "no holes left"
    );
    // A consumer follows the chain through the compaction, both ways.
    let consumer = Consumer::builder(store.clone()).build();
    consumer.refresh_to(2).unwrap();
    assert_eq!(
        consumer.refresh_to(v).unwrap().state().checksum(),
        state.checksum()
    );
    assert_eq!(movies(consumer.refresh_to(2).unwrap().state()), before);
    // Later cycles go on as usual.
    run_owned(&mut p, &kept[..10]);
    assert_eq!(movies(p.read_state().unwrap()).len(), 10);
}

#[test]
fn compaction_with_a_budget_converges_over_cycles() {
    let store = InMemoryPublisher::new();
    let mut p = producer(&store).build().unwrap();
    p.initialize_data_model(&schemas()).unwrap();
    let rows: Vec<(i64, String)> = (0..300).map(|i| (i, format!("title {i}"))).collect();
    let go = |p: &mut Producer, keep: &dyn Fn(i64) -> bool| {
        let r: Vec<(i64, &str, i64, &str)> = rows
            .iter()
            .filter(|(i, _)| keep(*i))
            .map(|(i, t)| (*i, t.as_str(), *i, "n"))
            .collect();
        run(p, &r).unwrap();
    };
    go(&mut p, &|_| true);
    go(&mut p, &|i| i % 2 == 0 || i > 250);
    let before = movies(p.read_state().unwrap());
    let mut config = CompactionConfig::new(0, 0);
    config.approx_delta_bytes_per_cycle = Some(400);
    let mut cycles = 0;
    while p.run_compaction_cycle(&config).unwrap().is_some() {
        cycles += 1;
        assert_eq!(movies(p.read_state().unwrap()), before);
        assert!(cycles < 100, "compaction does not converge");
    }
    assert!(cycles > 1, "a budget spreads compaction over cycles");
    for t in p.read_state().unwrap().types() {
        let n = t.populated_ordinals().len();
        assert_eq!(
            t.populated_ordinals()
                .iter()
                .filter(|&o| o as usize >= n)
                .count(),
            0,
            "{}",
            t.name()
        );
    }
}

/// A listener that panics once, at the event it is armed with.
#[derive(Default)]
struct PanicsAt(Mutex<Option<&'static str>>);

impl PanicsAt {
    fn event(&self, name: &'static str) {
        let mut armed = self.0.lock().unwrap();
        if *armed == Some(name) {
            *armed = None;
            drop(armed);
            panic!("listener panics at {name}");
        }
    }
}

impl Listener for PanicsAt {
    fn blob_published(&self, _: &BlobStatus<'_>) {
        self.event("blob_published");
    }
    fn publish_completed(&self, _: &Status<'_>) {
        self.event("publish_completed");
    }
    fn integrity_check_completed(&self, _: &Status<'_>, _: Option<&ProducedState<'_>>) {
        self.event("integrity_check_completed");
    }
    fn validation_completed(&self, _: &ValidationStatus, _: i64, _: std::time::Duration) {
        self.event("validation_completed");
    }
    fn announcement_started(&self, _: i64) {
        self.event("announcement_started");
    }
    fn announcement_completed(&self, _: &Status<'_>, _: Option<&ProducedState<'_>>) {
        self.event("announcement_completed");
    }
    fn cycle_completed(&self, _: &Status<'_>, _: Option<&ProducedState<'_>>) {
        self.event("cycle_completed");
    }
}

/// A listener that panics propagates the panic, and the producer stays
/// consistent with what it published and announced: before the
/// announcement, the cycle's blobs are withdrawn and the producer stays on
/// its last version; after it, the producer is on the announced version
/// (it stayed one behind its consumers, and published `delta-1-3` after
/// announcing 2).
#[test]
fn a_panicking_listener_leaves_the_producer_consistent() {
    let before_announcement = [
        "blob_published",
        "publish_completed",
        "integrity_check_completed",
        "validation_completed",
        "announcement_started",
    ];
    let after_announcement = ["announcement_completed", "cycle_completed"];
    for event in before_announcement.into_iter().chain(after_announcement) {
        let store = InMemoryPublisher::new();
        let panics = Arc::new(PanicsAt::default());
        let announced = Arc::new(Announced::default());
        let mut p = producer(&store)
            .listener(panics.clone())
            .announcer(announced.clone())
            .validator(validation::from_fn("ok", |_| Ok::<(), String>(())))
            .build()
            .unwrap();
        p.initialize_data_model(&schemas()).unwrap();
        run(&mut p, &[(1, "a", 10, "x")]).unwrap();
        let published = names(&store);
        *panics.0.lock().unwrap() = Some(event);
        let v2 = [(1, "a", 10, "x"), (2, "b", 11, "y")];
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&mut p, &v2)));
        assert!(result.is_err(), "{event}: the panic propagates");
        let announced_2 = after_announcement.contains(&event);
        if announced_2 {
            assert_eq!(*announced.0.lock().unwrap(), [1, 2], "{event}");
            assert_eq!(p.version(), Some(2), "{event}");
            assert_eq!(movies(p.read_state().unwrap()).len(), 2, "{event}");
            // The metrics were updated before the announcement's listeners
            // heard of it, as the listener documentation says.
            let metrics = p.metrics();
            assert_eq!(
                (
                    metrics.cycles_completed,
                    metrics.cycles_succeeded,
                    metrics.last_announced_version
                ),
                (2, 2, Some(2)),
                "{event}"
            );
        } else {
            assert_eq!(*announced.0.lock().unwrap(), [1], "{event}");
            assert_eq!(names(&store), published, "{event}: withdrawn");
            assert_eq!(p.version(), Some(1), "{event}");
        }
        // The next cycle continues from what consumers were told, and
        // counts once in the metrics (a cycle a panic interrupted before
        // its announcement is not counted).
        let v3 = [(1, "a", 10, "x"), (2, "b", 11, "y"), (3, "c", 12, "z")];
        assert_eq!(run(&mut p, &v3).unwrap(), Some(3), "{event}");
        let metrics = p.metrics();
        assert_eq!(
            (metrics.cycles_completed, metrics.last_announced_version),
            (if announced_2 { 3 } else { 2 }, Some(3)),
            "{event}"
        );
        let from = if announced_2 { 2 } else { 1 };
        assert!(
            names(&store).contains(&format!("delta-{from}-3")),
            "{event}: {:?}",
            names(&store)
        );
        let consumer = Consumer::builder(store.clone()).build();
        consumer.refresh_to(from).unwrap();
        let bundle = consumer.refresh_to(3).unwrap();
        assert_eq!(movies(bundle.state()).len(), 3, "{event}");
        assert_eq!(movies(bundle.state()), movies(p.read_state().unwrap()));
    }
}

/// A cycle starts from a clean slate: records added through
/// `write_state()` outside a cycle (here before the first cycle, after a
/// cycle that changed nothing, and after a failed one) are discarded when
/// the next cycle starts, as `run_cycle` says ("a record not added again is
/// removed"). They used to show up in the next version.
#[test]
fn records_added_between_cycles_are_discarded() {
    let store = InMemoryPublisher::new();
    let mut p = producer(&store).build().unwrap();
    p.initialize_data_model(&schemas()).unwrap();
    let movie = p.write_state().object_type("Movie").unwrap();
    let actor = p.write_state().object_type("Actor").unwrap();
    let stray = |p: &Producer, id: i64| {
        let mut w = p.write_state().writer();
        add_movie(&mut w, &movie, &actor, (id, "stray"), (id, "stray")).unwrap();
    };
    stray(&p, 90);
    run(&mut p, &[(1, "a", 10, "x")]).unwrap();
    assert_eq!(
        movies(p.read_state().unwrap()),
        [(1, "a".to_owned(), "x".to_owned())]
    );
    // After a cycle that changed nothing.
    assert_eq!(run(&mut p, &[(1, "a", 10, "x")]).unwrap(), Some(1));
    stray(&p, 91);
    assert_eq!(run(&mut p, &[(1, "a", 10, "x")]).unwrap(), Some(1));
    // After a failed cycle.
    let err = p.run_cycle(|_| Err::<(), String>("source down".into()));
    assert!(err.is_err());
    stray(&p, 92);
    run(&mut p, &[(1, "a", 10, "x"), (2, "b", 11, "y")]).unwrap();
    assert_eq!(
        movies(p.read_state().unwrap()),
        [
            (1, "a".to_owned(), "x".to_owned()),
            (2, "b".to_owned(), "y".to_owned())
        ]
    );
    // After a published cycle the state refuses records until the next.
    let mut w = p.write_state().writer();
    assert!(matches!(
        add_movie(&mut w, &movie, &actor, (93, "s"), (93, "s")),
        Err(crate::write::Error::CycleWritten)
    ));
}

/// The schema hash orders type names as Java's `TreeMap<String, _>` does,
/// by UTF-16 code units: U+10000 (the surrogates D800 DC00) before
/// U+E000, where `str`'s order (by UTF-8 bytes, or code points) puts it
/// after. The producer wrote a hash neither Java nor the consumer
/// computes for such names.
#[test]
fn the_schema_hash_orders_names_as_java() {
    let low = ObjectSchema::new("T\u{E000}", vec![Field::new("x", FieldType::Int)], &[]).unwrap();
    let high =
        ObjectSchema::new("T\u{10000}", vec![Field::new("y", FieldType::Long)], &[]).unwrap();
    let java_order = format!("{high}{low}");
    let str_order = format!("{low}{high}");
    let expected = crate::encoding::hash::hash_string(&java_order);
    assert_ne!(expected, crate::encoding::hash::hash_string(&str_order));

    let store = InMemoryPublisher::new();
    let mut p = producer(&store).build().unwrap();
    p.initialize_data_model(&[low.clone().into(), high.into()])
        .unwrap();
    let t = p.write_state().object_type(low.name()).unwrap();
    p.run_cycle(|c| {
        c.writer().object(&t).set_int(0, 1).add()?;
        Ok::<(), crate::write::Error>(())
    })
    .unwrap();
    let state = p.read_state().unwrap();
    assert_eq!(
        state.header_tags().get(header_tags::SCHEMA_HASH),
        Some(&expected.to_string())
    );
    assert_eq!(
        crate::schema::schema_hash(state.types().iter().map(|t| t.schema())),
        expected
    );
}

/// A file blob is published by linking it into place and syncing it through
/// a handle opened for writing, as Windows needs; a staged file that cannot
/// be opened for writing (read-only) is copied instead.
#[test]
fn a_read_only_staged_file_is_copied() {
    struct ReadOnly(std::path::PathBuf);
    impl StagedBlob for ReadOnly {
        fn blob(&self) -> crate::blob::Blob {
            crate::blob::Blob::Snapshot { version: 1 }
        }
        fn size(&self) -> u64 {
            5
        }
        fn open(&self) -> io::Result<Box<dyn Read + Send + '_>> {
            Ok(Box::new(std::fs::File::open(&self.0)?))
        }
        fn path(&self) -> Option<&std::path::Path> {
            Some(&self.0)
        }
    }
    let dir = std::env::temp_dir().join(format!("hollow-publish-ro-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for read_only in [false, true] {
        let staged = dir.join(format!("staged-{read_only}"));
        std::fs::write(&staged, b"hello").unwrap();
        let mut perms = std::fs::metadata(&staged).unwrap().permissions();
        perms.set_readonly(read_only);
        std::fs::set_permissions(&staged, perms).unwrap();
        let out = dir.join(format!("published-{read_only}"));
        let publisher = FilesystemPublisher::new(&out);
        publisher.publish(&ReadOnly(staged)).unwrap();
        assert_eq!(std::fs::read(out.join("snapshot-1")).unwrap(), b"hello");
        let leftovers: Vec<_> = std::fs::read_dir(&out)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(leftovers.len(), 1, "{leftovers:?}");
    }
    let mut perms = std::fs::metadata(dir.join("staged-true"))
        .unwrap()
        .permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    std::fs::set_permissions(dir.join("staged-true"), perms).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Java accepts the restore and checks shared collection schemas on the
/// next publishing cycle, even if the collection has no records.
#[test]
fn collection_schema_integrity() {
    fn model(group: &str) -> Vec<Schema> {
        schema::parse_all(&format!(
            "A {{ int id; int alt; }} B {{ int id; int alt; }} {group}"
        ))
        .unwrap()
    }

    fn cycle(p: &mut Producer, id: i32) -> Result<Option<i64>, Error> {
        let a = p.write_state().object_type("A")?;
        p.run_cycle(|c| {
            c.writer().object(&a).set_int(0, id).add()?;
            Ok::<(), crate::write::Error>(())
        })
    }

    for (before, after, check, reject) in [
        ("Group List<A>;", "Group List<B>;", true, true),
        ("Group Set<A>;", "Group Set<B>;", true, true),
        ("Group Map<A,A>;", "Group Map<B,A>;", true, true),
        ("Group Map<A,A>;", "Group Map<A,B>;", true, true),
        ("Group Set<A>;", "Group Set<A> @HashKey(id);", true, true),
        (
            "Group Map<A,B> @HashKey(id);",
            "Group Map<A,B>;",
            true,
            true,
        ),
        (
            "Group Set<A> @HashKey(id,alt);",
            "Group Set<A> @HashKey(alt,id);",
            true,
            true,
        ),
        (
            "Group Map<A,B> @HashKey(id);",
            "Group Map<A,B> @HashKey(alt);",
            true,
            true,
        ),
        (
            "Group Map<A,B> @HashKey(id);",
            "Group Map<A,B> @HashKey(id);",
            true,
            false,
        ),
        ("", "Group List<A>;", true, false),
        ("Group List<A>;", "", true, false),
        ("Group List<A>;", "Group List<B>;", false, false),
    ] {
        let store = InMemoryPublisher::new();
        let mut p = producer(&store).build().unwrap();
        p.initialize_data_model(&model(before)).unwrap();
        assert_eq!(cycle(&mut p, 1).unwrap(), Some(1));
        let original = names(&store);

        let mut q = producer(&store)
            .version_minter(|| 2)
            .integrity_check(check)
            .build()
            .unwrap();
        q.initialize_data_model(&model(after)).unwrap();
        q.restore(1, &store).unwrap();
        let result = cycle(&mut q, 2);
        if reject {
            assert!(
                matches!(&result, Err(Error::IncompatibleCollection { type_name }) if type_name == "Group"),
                "{before} to {after}: {result:?}"
            );
            assert_eq!(q.version(), Some(1));
            assert_eq!(names(&store), original);
        } else {
            assert_eq!(result.unwrap(), Some(2), "{before} to {after}");
        }
    }
}

/// A producer restored under a data model whose type gained a field, then
/// fed the same records with the field set, publishes nothing (no record
/// changed in the fields the published state has, as in Java); with one
/// record changed, its delta carries that record alone, passes the
/// integrity check, and leads a consumer to the snapshot's records.
#[test]
fn a_restore_under_a_grown_model_keeps_the_records() {
    let store = InMemoryPublisher::new();
    let mut p = producer(&store).build().unwrap();
    p.initialize_data_model(&schemas()).unwrap();
    let data = [(1, "a", 10, "x"), (2, "b", 11, "y"), (3, "c", 12, "z")];
    run(&mut p, &data).unwrap();
    let grown = "Movie @PrimaryKey(id) { long id; string title; Actor lead; int rating; }
        Actor @PrimaryKey(id) { long id; string name; }";
    let mut q = Producer::builder(store.clone())
        .blob_stager(InMemoryBlobStager)
        .version_minter(counter())
        .build()
        .unwrap();
    q.initialize_data_model(&schema::parse_all(grown).unwrap())
        .unwrap();
    q.restore(1, &store).unwrap();
    let movie = q.write_state().object_type("Movie").unwrap();
    let actor = q.write_state().object_type("Actor").unwrap();
    let cycle = |q: &mut Producer, data: &[(i64, &str, i64, &str)]| {
        q.run_cycle(|c| {
            let mut w = c.writer();
            for &(id, title, aid, name) in data {
                let lead = w.object(&actor).set_long(0, aid).set_str(1, name).add()?;
                w.object(&movie)
                    .set_long(0, id)
                    .set_str(1, title)
                    .set_ref(2, lead)
                    .set_int(3, 5)
                    .add()?;
            }
            Ok::<(), crate::write::Error>(())
        })
    };
    assert_eq!(cycle(&mut q, &data).unwrap(), Some(1), "nothing to publish");
    let changed = [(1, "a", 10, "x"), (2, "b2", 11, "y"), (3, "c", 12, "z")];
    // The minter's 1 went to the cycle that published nothing.
    assert_eq!(cycle(&mut q, &changed).unwrap(), Some(2));
    let delta = store
        .blobs()
        .into_iter()
        .find(|b| b.to_string() == "delta-1-2")
        .expect("a delta from the restored version");
    let consumer = Consumer::builder(store.clone()).build();
    let before = consumer.refresh_to(1).unwrap().state().clone();
    let after = before.apply_delta(&store.get(&delta).unwrap()[..]).unwrap();
    let movies_of = |s: &ReadState| -> Vec<u32> {
        s.object_type("Movie")
            .unwrap()
            .populated_ordinals()
            .iter()
            .collect()
    };
    // Movie 2 moved to a new ordinal; movies 1 and 3, and every actor, kept
    // theirs.
    assert_eq!(movies_of(&before), [0, 1, 2]);
    assert_eq!(movies_of(&after), [0, 2, 3]);
    assert_eq!(
        after
            .object_type("Actor")
            .unwrap()
            .populated_ordinals()
            .len(),
        3
    );
    assert_eq!(movies(&after)[1], (2, "b2".to_owned(), "y".to_owned()));
}

/// A record a mutation's writer added that the changed record does not
/// reach (added beside it, or after it) belongs to no key: it is not added
/// to the state. Before, it was added, and an incremental producer carried
/// it over every cycle after, even once the record beside it was deleted.
/// Duplicate sub-records and empty collections are added as usual.
#[test]
fn a_mutation_adds_only_what_its_record_reaches() {
    let store = InMemoryPublisher::new();
    let model = "Movie @PrimaryKey(id) { long id; Actor lead; Cast cast; }
        Actor @PrimaryKey(id) { long id; string name; }
        Cast List<Actor>;";
    let mut p = producer(&store).build_incremental().unwrap();
    p.initialize_data_model(&schema::parse_all(model).unwrap())
        .unwrap();
    let movie = p.write_state().object_type("Movie").unwrap();
    let actor = p.write_state().object_type("Actor").unwrap();
    let cast = p.write_state().list_type("Cast").unwrap();
    p.run_cycle(|c| {
        c.changes().add_or_modify_with(|w| {
            let stray = w.object(&actor).set_long(0, 99).set_str(1, "stray").add()?;
            assert_eq!(stray, 0);
            let lead = w.object(&actor).set_long(0, 1).set_str(1, "lead").add()?;
            // The same actor again: the same record in the state.
            let again = w.object(&actor).set_long(0, 1).set_str(1, "lead").add()?;
            let members = w.add_list(&cast, &[lead, again])?;
            let m = w
                .object(&movie)
                .set_long(0, 7)
                .set_ref(1, lead)
                .set_ref(2, members)
                .add()?;
            w.object(&actor).set_long(0, 98).set_str(1, "after").add()?;
            Ok(m)
        })?;
        c.changes().add_or_modify_with(|w| {
            let empty = w.add_list(&cast, &[])?;
            w.object(&movie).set_long(0, 8).set_ref(2, empty).add()
        })
    })
    .unwrap();
    let names = |p: &IncrementalProducer| {
        let state = p.read_state().unwrap();
        let actors = state.object_type("Actor").unwrap();
        let mut names: Vec<String> = actors
            .populated_ordinals()
            .iter()
            .map(|o| actors.read_str(o, 1).unwrap().to_string())
            .collect();
        names.sort();
        names
    };
    assert_eq!(names(&p), ["lead"]);
    let state = p.read_state().unwrap();
    let lists = state.list_type("Cast").unwrap();
    let mut sizes: Vec<usize> = lists
        .populated_ordinals()
        .iter()
        .map(|o| lists.record(o).unwrap().len())
        .collect();
    sizes.sort();
    assert_eq!(sizes, [0, 2]);
    p.run_cycle(|c| c.changes().delete_key("Movie", 7i64))
        .unwrap();
    assert!(names(&p).is_empty());
}
