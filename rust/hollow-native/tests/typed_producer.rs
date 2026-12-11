// SPDX-License-Identifier: Apache-2.0

//! The producer and the incremental producer with a derived data model: the
//! object mapper inside cycles and inside incremental changes, read back
//! through typed handles by a consumer.

use std::collections::{BTreeMap, HashSet};

use hollow_native::consumer::Consumer;
use hollow_native::model::Model;
use hollow_native::producer::{InMemoryPublisher, Producer};

#[path = "../examples/models/movie.rs"]
mod movie;

use movie::{Actor, Movie};

fn movie(id: i64, title: &str, year: i32, cast: &[(i64, &str)]) -> Movie {
    Movie {
        id,
        title: title.into(),
        release_year: year,
        actors: cast
            .iter()
            .map(|&(actor_id, name)| Actor {
                actor_id,
                actor_name: name.into(),
            })
            .collect::<HashSet<_>>(),
    }
}

/// Every movie of the consumer's current version, by id, with its title,
/// year and cast size, read through typed handles.
fn titles(consumer: &Consumer, movies: &Model<Movie>) -> BTreeMap<i64, (String, i32, usize)> {
    let bundle = consumer.current();
    let view = movies.bind(bundle.state());
    view.all()
        .map(|m| {
            (
                m.id().expect("a movie has an id"),
                (
                    m.title().map(String::from).unwrap_or_default(),
                    m.release_year().unwrap_or_default(),
                    m.actors().map_or(0, |cast| cast.iter().count()),
                ),
            )
        })
        .collect()
}

/// A producer whose data model is a derived type adds values through the
/// object mapper, and a later cycle's delta carries the changes.
#[test]
fn a_producer_adds_derived_values() {
    let store = InMemoryPublisher::new();
    let mut producer = Producer::builder(store.clone()).build().unwrap();
    producer.initialize_data_model_for::<Movie>().unwrap();
    let movies = Model::<Movie>::new().unwrap();

    let first = [
        movie(1, "The Matrix", 1999, &[(101, "Keanu Reeves")]),
        movie(2, "Speed", 1994, &[(101, "Keanu Reeves")]),
    ];
    let v1 = producer
        .run_cycle(|cycle| {
            let mut writer = cycle.writer();
            first.iter().try_for_each(|m| writer.add(m).map(drop))
        })
        .unwrap()
        .expect("the first cycle publishes a version");

    let consumer = Consumer::builder(store.clone()).build();
    consumer.refresh_to(v1).unwrap();
    assert_eq!(
        titles(&consumer, &movies),
        BTreeMap::from([
            (1, ("The Matrix".into(), 1999, 1)),
            (2, ("Speed".into(), 1994, 1)),
        ])
    );

    let second = [
        movie(
            1,
            "The Matrix",
            1999,
            &[(101, "Keanu Reeves"), (102, "Carrie-Anne Moss")],
        ),
        movie(3, "Point Break", 1991, &[]),
    ];
    let v2 = producer
        .run_cycle(|cycle| {
            let mut writer = cycle.writer();
            second.iter().try_for_each(|m| writer.add(m).map(drop))
        })
        .unwrap()
        .expect("a changed cycle publishes a version");
    consumer.refresh_to(v2).unwrap();
    assert_eq!(
        titles(&consumer, &movies),
        BTreeMap::from([
            (1, ("The Matrix".into(), 1999, 2)),
            (3, ("Point Break".into(), 1991, 0)),
        ])
    );
}

/// The incremental producer takes derived values as changes: add or modify,
/// add if absent, delete by value and by key; what a change does not name
/// is carried over.
#[test]
fn an_incremental_producer_takes_derived_values_as_changes() {
    let store = InMemoryPublisher::new();
    let mut producer = Producer::builder(store.clone())
        .build_incremental()
        .unwrap();
    producer.initialize_data_model_for::<Movie>().unwrap();
    let movies = Model::<Movie>::new().unwrap();

    let v1 = producer
        .run_cycle(|cycle| {
            let changes = cycle.changes();
            changes.add_or_modify(&movie(1, "The Matrix", 1999, &[(101, "Keanu Reeves")]))?;
            changes.add_or_modify(&movie(2, "Speed", 1994, &[(101, "Keanu Reeves")]))?;
            changes.add_or_modify(&movie(3, "Point Break", 1991, &[]))?;
            changes.add_or_modify(&movie(4, "Constantine", 2005, &[]))
        })
        .unwrap()
        .expect("the first cycle publishes a version");
    let consumer = Consumer::builder(store.clone()).build();
    consumer.refresh_to(v1).unwrap();
    assert_eq!(titles(&consumer, &movies).len(), 4);

    let v2 = producer
        .run_cycle(|cycle| {
            let changes = cycle.changes();
            // Modified: the same key, another title and a larger cast.
            changes.add_or_modify(&movie(
                1,
                "The Matrix Reloaded",
                2003,
                &[(101, "Keanu Reeves"), (102, "Carrie-Anne Moss")],
            ))?;
            // Already there: nothing changes.
            changes.add_if_absent(&movie(2, "Not Speed", 0, &[]))?;
            // Absent: added.
            changes.add_if_absent(&movie(5, "John Wick", 2014, &[]))?;
            // Deleted by value (only the key counts) and by key.
            changes.delete(&movie(3, "", 0, &[]))?;
            changes.delete_key("Movie", 4i64)
        })
        .unwrap()
        .expect("a changed cycle publishes a version");
    consumer.refresh_to(v2).unwrap();
    assert_eq!(
        titles(&consumer, &movies),
        BTreeMap::from([
            (1, ("The Matrix Reloaded".into(), 2003, 2)),
            (2, ("Speed".into(), 1994, 1)),
            (5, ("John Wick".into(), 2014, 0)),
        ])
    );
}

/// A change of a type the data model does not hold is refused: a mutation
/// changes the previous state and cannot add a type.
#[test]
fn a_change_of_an_unregistered_type_is_refused() {
    let store = InMemoryPublisher::new();
    let mut producer = Producer::builder(store).build_incremental().unwrap();
    // The actors only: `Movie` is not part of the data model.
    producer.initialize_data_model_for::<Actor>().unwrap();
    let result = producer.run_cycle(|cycle| {
        cycle
            .changes()
            .add_or_modify(&movie(1, "The Matrix", 1999, &[]))
    });
    let error = result.expect_err("Movie is not registered");
    // Each error of the chain says its own part: the cause is a source.
    let mut text = error.to_string();
    let mut cause = std::error::Error::source(&error);
    while let Some(err) = cause {
        text = format!("{text}: {err}");
        cause = err.source();
    }
    assert!(text.contains("Movie"), "the error names the type: {text}");
}

/// A model hands out its typed indexes as consumer attachments: each
/// version's bundle holds the indexes over its state, updated from the
/// previous version's across the delta.
#[test]
fn typed_indexes_follow_a_consumer_as_attachments() {
    let store = InMemoryPublisher::new();
    let mut producer = Producer::builder(store.clone()).build().unwrap();
    producer.initialize_data_model_for::<Movie>().unwrap();
    let movies = Model::<Movie>::new().unwrap();
    let actors = Model::<Actor>::new().unwrap();
    let consumer = Consumer::builder(store.clone()).build();
    let by_id = consumer.attach(movies.primary_key_index());
    let by_title = consumer.attach(movies.unique_index(["title"]));
    let by_actor = consumer.attach(movies.hash_index(["actors.element.actorId"]));
    let cast_by_year =
        consumer.attach(movies.hash_index_with_select(&actors, "actors.element", ["releaseYear"]));

    let mut cycle = |values: Vec<Movie>| {
        let version = producer
            .run_cycle(|cycle| {
                let mut writer = cycle.writer();
                values.iter().try_for_each(|m| writer.add(m).map(drop))
            })
            .unwrap()
            .expect("a changed cycle publishes a version");
        consumer.refresh_to(version).unwrap();
    };
    let names = |found: Vec<Option<hollow_native::read::HollowStr<'_>>>| -> Vec<String> {
        let mut names: Vec<String> = found.into_iter().flatten().map(String::from).collect();
        names.sort();
        names
    };

    cycle(vec![
        movie(1, "The Matrix", 1999, &[(101, "Keanu Reeves")]),
        movie(
            2,
            "Speed",
            1994,
            &[(101, "Keanu Reeves"), (103, "Sandra Bullock")],
        ),
    ]);
    let bundle = consumer.current();
    let by_id_now = bundle.get(&by_id).unwrap();
    assert_eq!(by_id_now.find(2).and_then(|m| m.release_year()), Some(1994));
    let found = bundle.get(&by_title).unwrap().find("Speed");
    assert_eq!(found.and_then(|m| m.id()), Some(2));
    assert_eq!(
        bundle.get(&by_actor).unwrap().find_matches(101i64).count(),
        2
    );
    let cast = bundle.get(&cast_by_year).unwrap();
    let cast: Vec<_> = cast.find_matches(1994).map(|a| a.actor_name()).collect();
    assert_eq!(names(cast), ["Keanu Reeves", "Sandra Bullock"]);

    cycle(vec![
        movie(2, "Speed", 1994, &[(103, "Sandra Bullock")]),
        movie(3, "Point Break", 1991, &[(101, "Keanu Reeves")]),
    ]);
    let bundle = consumer.current();
    assert!(bundle.get(&by_id).unwrap().find(1).is_none());
    assert_eq!(
        bundle
            .get(&by_id)
            .unwrap()
            .find(3)
            .and_then(|m| m.release_year()),
        Some(1991)
    );
    assert!(bundle.get(&by_title).unwrap().find("The Matrix").is_none());
    let keanu: Vec<i64> = bundle
        .get(&by_actor)
        .unwrap()
        .find_matches(101i64)
        .filter_map(|m| m.id())
        .collect();
    assert_eq!(keanu, [3]);
    let cast = bundle.get(&cast_by_year).unwrap();
    let cast: Vec<_> = cast.find_matches(1994).map(|a| a.actor_name()).collect();
    assert_eq!(names(cast), ["Sandra Bullock"]);
    // The previous version's bundle still answers for its own state.
    assert_eq!(by_id_now.find(1).and_then(|m| m.id()), Some(1));
}
