// SPDX-License-Identifier: Apache-2.0

//! Attachments: built for a bundle's state before it is published, updated
//! from the previous value, failing alone, detached when their handles
//! are dropped, and never confused after a detach.

use super::*;

/// Counts how an attachment was built.
#[derive(Default)]
struct Counts {
    builds: AtomicUsize,
    updates: AtomicUsize,
}

/// An attachment whose value is the version its state's header names. It
/// fails for the versions in `fail_at`.
struct VersionTag {
    counts: Arc<Counts>,
    fail_at: Vec<&'static str>,
}

impl VersionTag {
    fn tag(&self, state: &ReadState) -> Result<String, String> {
        let tag = state
            .header_tags()
            .get("hollow.blob.to.version")
            .cloned()
            .unwrap_or_default();
        if self.fail_at.contains(&tag.as_str()) {
            return Err(format!("no value for version {tag}"));
        }
        Ok(tag)
    }
}

impl Attach for VersionTag {
    type Value = String;
    type Error = String;

    fn build(&self, state: &ReadState) -> Result<String, String> {
        self.counts.builds.fetch_add(1, Ordering::Relaxed);
        self.tag(state)
    }

    fn update(
        &self,
        previous: &String,
        previous_state: &ReadState,
        state: &ReadState,
    ) -> Result<String, String> {
        self.counts.updates.fetch_add(1, Ordering::Relaxed);
        // The previous value is the previous state's.
        assert_eq!(Ok(previous.clone()), self.tag(previous_state));
        self.tag(state)
    }
}

fn version_tag(fail_at: &[&'static str]) -> (VersionTag, Arc<Counts>) {
    let counts = Arc::new(Counts::default());
    let attach = VersionTag {
        counts: Arc::clone(&counts),
        fail_at: fail_at.to_vec(),
    };
    (attach, counts)
}

/// A bundle carries values built for its state; one refresh builds them
/// once, however many deltas it applies; later versions update the
/// previous value.
#[test]
fn values_are_built_for_the_bundles_state() {
    let consumer = Consumer::builder(RESHARD.store()).build();
    let (attach, counts) = version_tag(&[]);
    let tag = consumer.attach(attach);
    assert!(matches!(
        consumer.current().get(&tag),
        Err(Error::NotAttached)
    ));
    assert_eq!(
        counts.builds.load(Ordering::Relaxed),
        0,
        "nothing to build for"
    );

    let bundle = consumer.refresh_to(1).unwrap();
    assert_eq!(bundle.get(&tag).unwrap(), "1");
    let bundle = consumer.refresh_to(4).unwrap();
    assert_eq!(bundle.get(&tag).unwrap(), "4");
    let bundle = consumer.refresh_to(2).unwrap();
    assert_eq!(bundle.get(&tag).unwrap(), "2");
    assert_eq!(counts.builds.load(Ordering::Relaxed), 1);
    assert_eq!(counts.updates.load(Ordering::Relaxed), 2);
}

/// A failed build does not stop the consumer: that version is published,
/// with the error for that attachment alone, and the next version builds
/// from scratch.
#[test]
fn a_failed_build_fails_that_attachment_for_that_version() {
    let consumer = Consumer::builder(RESHARD.store()).build();
    let (failing, counts) = version_tag(&["2"]);
    let failing = consumer.attach(failing);
    let (other, _) = version_tag(&[]);
    let other = consumer.attach(other);
    consumer.refresh_to(1).unwrap();
    let bundle = consumer.refresh_to(2).unwrap();
    assert_eq!(bundle.version(), Some(2));
    match bundle.get(&failing) {
        Err(Error::AttachmentFailed { version, source }) => {
            assert_eq!(version, Some(2));
            assert_eq!(source.to_string(), "no value for version 2");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(bundle.get(&other).unwrap(), "2");
    let bundle = consumer.refresh_to(3).unwrap();
    assert_eq!(bundle.get(&failing).unwrap(), "3");
    assert_eq!(
        counts.builds.load(Ordering::Relaxed),
        2,
        "rebuilt after the failure"
    );
    assert_eq!(counts.updates.load(Ordering::Relaxed), 1);
}

/// An attachment registered on a consumer that has a version is built at
/// once and published in a new bundle of the same version; earlier bundles
/// do not carry it.
#[test]
fn attaching_to_a_loaded_consumer_publishes_a_bundle_of_the_same_version() {
    let consumer = Consumer::builder(RESHARD.store()).build();
    let (first, _) = version_tag(&[]);
    let first = consumer.attach(first);
    let before = consumer.refresh_to(3).unwrap();
    let (second, counts) = version_tag(&[]);
    let second = consumer.attach(second);
    let after = consumer.current();
    assert!(!Arc::ptr_eq(&before, &after));
    assert_eq!(after.version(), Some(3));
    assert_eq!(after.get(&second).unwrap(), "3");
    assert_eq!(counts.builds.load(Ordering::Relaxed), 1);
    assert!(matches!(before.get(&second), Err(Error::NotAttached)));
    // The other attachments' values are carried over, not rebuilt.
    assert!(std::ptr::eq(
        before.get(&first).unwrap(),
        after.get(&first).unwrap()
    ));
}

/// Dropping every handle detaches the value; a later registration may take
/// its slot, and is never read from an older bundle's value.
#[test]
fn detached_values_are_not_built_and_slots_are_never_confused() {
    let consumer = Consumer::builder(RESHARD.store()).build();
    let (attach, counts) = version_tag(&[]);
    let first = consumer.attach(attach);
    let clone = first.clone();
    let old = consumer.refresh_to(1).unwrap();
    drop(first);
    consumer.refresh_to(2).unwrap();
    assert_eq!(
        counts.updates.load(Ordering::Relaxed),
        1,
        "a clone keeps it attached"
    );
    drop(clone);
    consumer.refresh_to(3).unwrap();
    assert_eq!(counts.updates.load(Ordering::Relaxed), 1, "detached");
    assert_eq!(counts.builds.load(Ordering::Relaxed), 1);

    // The new registration takes the freed slot.
    let second = consumer.attach(|_: &ReadState| Ok::<_, String>(7_u32));
    assert_eq!(*consumer.current().get(&second).unwrap(), 7);
    assert!(matches!(old.get(&second), Err(Error::NotAttached)));

    // A handle of another consumer reads nothing here.
    let other = Consumer::builder(RESHARD.store()).build();
    let foreign = other.attach(|_: &ReadState| Ok::<_, String>(7_u32));
    assert!(matches!(
        consumer.current().get(&foreign),
        Err(Error::NotAttached)
    ));
}

/// Several attachments are built in parallel, each from its own previous
/// value.
#[test]
fn several_attachments_are_built_independently() {
    let consumer = Consumer::builder(RESHARD.store())
        .read_options(ReadOptions::new().max_threads(4))
        .build();
    let tags: Vec<_> = (0..6)
        .map(|_| {
            let (attach, counts) = version_tag(&[]);
            (consumer.attach(attach), counts)
        })
        .collect();
    for version in [1, 4, 2] {
        let bundle = consumer.refresh_to(version).unwrap();
        for (tag, _) in &tags {
            assert_eq!(*bundle.get(tag).unwrap(), version.to_string());
        }
    }
    for (_, counts) in &tags {
        assert_eq!(counts.builds.load(Ordering::Relaxed), 1);
        assert_eq!(counts.updates.load(Ordering::Relaxed), 2);
    }
}

/// An index attached with `attach_index` answers as an index built for the
/// bundle's state, version after version, through reverse deltas and
/// double snapshots.
#[test]
fn attached_indexes_follow_the_consumer() {
    let consumer = Consumer::builder(RESHARD.store()).build();
    let by_id = consumer.attach_index(|state| UniqueKeyIndex::primary_key(state, "Movie"));
    let by_year =
        consumer.attach_index(|state| UniqueKeyIndex::new(state, "Movie", ["year", "id"]));
    for version in [1, 2, 5, 3, 6, 1] {
        if version == 6 {
            consumer.force_double_snapshot_next_update();
        }
        let bundle = consumer.refresh_to(version).unwrap();
        let state = bundle.state();
        let fresh = UniqueKeyIndex::primary_key(state, "Movie").unwrap();
        let movies = state.object_type("Movie").unwrap();
        let index = bundle.get(&by_id).unwrap();
        assert_eq!(index.state().randomized_tag(), state.randomized_tag());
        for ordinal in movies.populated_ordinals() {
            let id = movies.read_long(ordinal, 0).unwrap();
            assert_eq!(index.find(id), fresh.find(id), "version {version}, id {id}");
            assert_eq!(index.find(id), Some(ordinal));
        }
        let year = movies.field_index("year").unwrap();
        for ordinal in movies.populated_ordinals() {
            let key = (
                movies.read_int(ordinal, year).unwrap_or(i32::MIN),
                movies.read_long(ordinal, 0).unwrap(),
            );
            assert_eq!(bundle.get(&by_year).unwrap().find(key), Some(ordinal));
        }
    }
}

/// An index that cannot be built for a version (its type is gone) fails
/// for that version; the consumer goes on.
#[test]
fn an_index_that_cannot_be_built_fails_alone() {
    let consumer = Consumer::builder(RESHARD.store())
        .read_options(ReadOptions::new().filter(TypeFilter::new().exclude("Country")))
        .build();
    let by_code = consumer.attach_index(|state| UniqueKeyIndex::new(state, "Country", ["code"]));
    let by_id = consumer.attach_index(|state| UniqueKeyIndex::primary_key(state, "Movie"));
    let bundle = consumer.refresh_to(2).unwrap();
    assert!(matches!(
        bundle.get(&by_code),
        Err(Error::AttachmentFailed {
            version: Some(2),
            ..
        })
    ));
    assert!(bundle.get(&by_id).is_ok());
}
