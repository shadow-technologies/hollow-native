// SPDX-License-Identifier: Apache-2.0

//! The samples of `docs/rust/index-and-query.md`: typed indexes attached to
//! a consumer, hash key lookups, scans, and the generic indexes.

use std::error::Error;
use std::io::Write;

use hollow_native::Hollow;
use hollow_native::consumer::{Attachment, Bundle, Consumer};
use hollow_native::index::{HashIndex, UniqueKeyIndex};
use hollow_native::model::{self, Model, PrimaryKeyIndex, UniqueIndex, View};
use hollow_native::read::{FieldValue, ReadState};

use crate::movie::{Actor, Movie, MovieRef};

/// The indexes a service attaches to its consumer once, at startup, and
/// reads from each request's bundle.
struct MovieIndexes {
    by_id: Attachment<PrimaryKeyIndex<Movie>>,
    by_title: Attachment<UniqueIndex<Movie>>,
    by_title_and_year: Attachment<UniqueIndex<Movie>>,
    by_actor_name: Attachment<model::HashIndex<Movie>>,
}

fn attach_indexes(consumer: &Consumer) -> Result<MovieIndexes, model::Error> {
    let movies = Model::<Movie>::new()?;
    Ok(MovieIndexes {
        by_id: consumer.attach(movies.primary_key_index()),
        by_title: consumer.attach(movies.unique_index(["title"])),
        by_title_and_year: consumer.attach(movies.unique_index(["title", "releaseYear"])),
        by_actor_name: consumer.attach(movies.hash_index(["actors.element.actorName"])),
    })
}

fn lookups(
    out: &mut impl Write,
    consumer: &Consumer,
    indexes: &MovieIndexes,
) -> Result<(), Box<dyn Error>> {
    let bundle = consumer.current();
    let by_id = bundle.get(&indexes.by_id)?;
    let by_title = bundle.get(&indexes.by_title)?;
    let by_title_and_year = bundle.get(&indexes.by_title_and_year)?;
    let by_actor_name = bundle.get(&indexes.by_actor_name)?;

    if let Some(title) = by_id.find(6).and_then(|m| m.title()) {
        writeln!(out, "id 6: {title}")?;
    }
    if let Some(id) = by_title.find("John Wick").and_then(|m| m.id()) {
        writeln!(out, "John Wick: id {id}")?;
    }
    if let Some(id) = by_title_and_year
        .find(("The Matrix", 1999))
        .and_then(|m| m.id())
    {
        writeln!(out, "The Matrix (1999): id {id}")?;
    }
    for movie in by_actor_name.find_matches("Keanu Reeves") {
        if let Some(title) = movie.title() {
            writeln!(out, "Keanu Reeves starred in {title}")?;
        }
    }
    Ok(())
}

fn actors_of(out: &mut impl Write, state: &ReadState, title: &str) -> Result<(), Box<dyn Error>> {
    let (movies, actors) = (Model::<Movie>::new()?, Model::<Actor>::new()?);
    let actors_by_title =
        model::HashIndex::with_select(&movies, &actors, state, "actors.element", ["title"])?;
    for actor in actors_by_title.find_matches(title) {
        if let Some(name) = actor.actor_name() {
            writeln!(out, "{title} stars {name}")?;
        }
    }
    Ok(())
}

/// `Movie` as a consumer that finds movies by title models it: its key is
/// the title, where the producer's model keys `Movie` by `id`.
#[derive(Hollow)]
#[hollow(name = "Movie")]
struct MovieByTitle {
    #[hollow(key, inline)]
    title: String,
    release_year: i32,
}

/// `Movie` as a consumer models it that expects a key field the data's
/// `Movie` does not have.
#[derive(Hollow)]
#[hollow(name = "Movie")]
struct MovieByImdbId {
    #[hollow(key, inline)]
    imdb_id: String,
}

fn model_keys(out: &mut impl Write, state: &ReadState) -> Result<(), Box<dyn Error>> {
    // Indexed by the model's key, the title, whatever key the data declares.
    let by_title = PrimaryKeyIndex::new(&Model::<MovieByTitle>::new()?, state)?;
    if let Some(year) = by_title.find("John Wick").and_then(|m| m.release_year()) {
        writeln!(out, "John Wick: {year}")?;
    }
    // A key field the state's type does not hold: no index for this state.
    if let Err(err) = PrimaryKeyIndex::new(&Model::<MovieByImdbId>::new()?, state) {
        writeln!(out, "{err}")?;
    }
    Ok(())
}

/// A generic index (or an index of your own that implements `Updatable`),
/// attached with a closure that builds it for a state.
fn attach_generic(consumer: &Consumer) -> Attachment<HashIndex> {
    consumer.attach_index(|state| HashIndex::new(state, "Movie", ["actors.element.actorId"]))
}

/// The movies an actor played in, by the generic index of the request's
/// bundle: its ordinals are ordinals of the bundle's state.
fn movies_of_actor(bundle: &Bundle, by_actor: &Attachment<HashIndex>, actor_id: i64) -> usize {
    bundle
        .get(by_actor)
        .map_or(0, |index| index.find_matches(actor_id).len())
}

fn find_in_set(out: &mut impl Write, movie: MovieRef<'_>, actor_id: i64) -> std::io::Result<()> {
    let Some(actors) = movie.actors() else {
        return Ok(()); // the movie has no set of actors
    };
    if let Some(name) = actors.find(actor_id).and_then(|a| a.actor_name()) {
        writeln!(out, "found in the cast: {name}")?;
    }
    Ok(())
}

/// Every record, of any object type, whose string field `field` is `value`.
fn scan(out: &mut impl Write, state: &ReadState, field: &str, value: &str) -> std::io::Result<()> {
    for type_state in state.types() {
        let Some(objects) = type_state.as_object() else {
            continue;
        };
        let Some(position) = objects.field_index(field) else {
            continue;
        };
        for record in objects.records() {
            if let Some(FieldValue::String(s)) = record.read_value(position) {
                if s == value {
                    writeln!(out, "match: {} {}", type_state.name(), record.ordinal())?;
                }
            }
        }
    }
    Ok(())
}

fn find_by_primary_key(out: &mut impl Write, state: &ReadState) -> Result<(), Box<dyn Error>> {
    let by_id = UniqueKeyIndex::primary_key(state, "Movie")?;
    let view: View<Movie> = Model::new()?.bind(state);
    if let Some(ordinal) = by_id.find(2) {
        if let Some(title) = view.get(ordinal).and_then(|m| m.title()) {
            writeln!(out, "Found movie: {title}")?;
        }
    }
    Ok(())
}

fn find_by_compound_key(out: &mut impl Write, state: &ReadState) -> Result<(), Box<dyn Error>> {
    let index = UniqueKeyIndex::new(state, "Movie", ["title", "releaseYear"])?;
    if index.contains_duplicates() {
        for duplicate in index.duplicate_keys().take(10) {
            writeln!(out, "duplicate key: {duplicate:?}")?;
        }
    }
    if let Some(ordinal) = index.find(("Event Horizon", 1997)) {
        writeln!(out, "Event Horizon (1997) is ordinal {ordinal}")?;
    }
    Ok(())
}

fn find_by_actor(out: &mut impl Write, state: &ReadState) -> Result<(), Box<dyn Error>> {
    let index = HashIndex::new(state, "Movie", ["actors.element.actorId"])?;
    let view: View<Movie> = Model::new()?.bind(state);
    let matches = index.find_matches(102);
    writeln!(out, "Matches: {}", matches.len())?;
    for ordinal in matches.iter() {
        if let Some(title) = view.get(ordinal).and_then(|m| m.title()) {
            writeln!(out, "Starred in: {title}")?;
        }
    }
    Ok(())
}

fn check(out: &mut impl Write, state: &ReadState) -> Result<(), Box<dyn Error>> {
    let by_id = UniqueKeyIndex::primary_key(state, "Movie")?;
    // A string for a long field, and two values for a key of one field:
    // Java throws; these find nothing, and check_key says why.
    for result in [by_id.check_key("six"), by_id.check_key((6, 7))] {
        if let Err(err) = result {
            writeln!(out, "{err}")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use hollow_native::producer::{InMemoryPublisher, Producer};
    use hollow_native::write;

    use super::*;
    use crate::testing::check_output;

    fn movie(id: i64, title: &str, year: i32, actors: &[(i64, &str)]) -> Movie {
        Movie {
            id,
            title: title.into(),
            release_year: year,
            actors: actors
                .iter()
                .map(|&(actor_id, name)| Actor {
                    actor_id,
                    actor_name: name.into(),
                })
                .collect::<HashSet<_>>(),
        }
    }

    fn movies() -> Vec<Movie> {
        vec![
            movie(
                1,
                "The Matrix",
                1999,
                &[
                    (101, "Keanu Reeves"),
                    (102, "Laurence Fishburne"),
                    (103, "Carrie-Anne Moss"),
                ],
            ),
            movie(
                6,
                "Event Horizon",
                1997,
                &[(102, "Laurence Fishburne"), (105, "Sam Neill")],
            ),
            movie(
                7,
                "John Wick",
                2014,
                &[(101, "Keanu Reeves"), (106, "Ian McShane")],
            ),
        ]
    }

    #[test]
    fn index_and_query() {
        let store = InMemoryPublisher::new();
        let mut producer = Producer::builder(store.clone()).build().unwrap();
        producer
            .run_cycle(|cycle| {
                let mut writer = cycle.writer();
                for m in &movies() {
                    writer.add(m)?;
                }
                Ok::<(), write::Error>(())
            })
            .unwrap();
        let consumer = Consumer::builder(store).build();
        let indexes = attach_indexes(&consumer).unwrap();
        consumer.refresh().unwrap();

        let mut out = Vec::new();
        lookups(&mut out, &consumer, &indexes).unwrap();
        writeln!(out, "---").unwrap();
        let bundle = consumer.current();
        let state = bundle.state();
        actors_of(&mut out, state, "Event Horizon").unwrap();
        writeln!(out, "---").unwrap();
        let matrix = bundle.get(&indexes.by_id).unwrap().find(1).unwrap();
        find_in_set(&mut out, matrix, 103).unwrap();
        writeln!(out, "---").unwrap();
        scan(&mut out, state, "actorName", "Ian McShane").unwrap();
        writeln!(out, "---").unwrap();
        check(&mut out, state).unwrap();
        writeln!(out, "---").unwrap();
        find_by_compound_key(&mut out, state).unwrap();
        writeln!(out, "---").unwrap();
        find_by_actor(&mut out, state).unwrap();
        writeln!(out, "---").unwrap();
        model_keys(&mut out, state).unwrap();
        check_output("index-and-query", &String::from_utf8(out).unwrap());

        let by_actor = attach_generic(&consumer);
        assert_eq!(movies_of_actor(&consumer.current(), &by_actor, 102), 2);
    }

    #[test]
    fn generic_primary_key() {
        let mut state = write::WriteState::new();
        {
            let mut writer = state.writer();
            for m in [
                movie(1, "The Matrix", 1999, &[]),
                movie(2, "Beasts of No Nation", 2015, &[]),
            ] {
                writer.add(&m).unwrap();
            }
        }
        let mut snapshot = Vec::new();
        state.write_snapshot(&mut snapshot).unwrap();
        let state = ReadState::read_snapshot(&snapshot[..]).unwrap();
        let mut out = Vec::new();
        find_by_primary_key(&mut out, &state).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "Found movie: Beasts of No Nation\n"
        );
    }
}
