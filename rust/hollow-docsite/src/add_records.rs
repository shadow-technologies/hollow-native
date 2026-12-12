// SPDX-License-Identifier: Apache-2.0

//! The samples of `docs/rust/add-records.md`: the ways records get into a
//! state.

use std::collections::HashSet;
use std::error::Error;
use std::thread;

use hollow_native::producer::{self, Cycle, IncrementalProducer, Producer};
use hollow_native::read::{Ordinal, ReadState};
use hollow_native::schema;
use hollow_native::write::{self, WriteState};

use crate::movie::{Actor, Movie};

/// Adds the complete data set from `threads` threads, each with a writer of
/// its own. The cycle is `Sync`, and scoped threads end before the closure
/// returns, so no add can overlap the cycle's publishing.
fn populate(cycle: &Cycle<'_>, movies: &[Movie], threads: usize) -> Result<(), write::Error> {
    thread::scope(|scope| {
        let workers: Vec<_> = movies
            .chunks(movies.len().div_ceil(threads).max(1))
            .map(|chunk| {
                scope.spawn(move || -> Result<(), write::Error> {
                    let mut writer = cycle.writer();
                    for movie in chunk {
                        writer.add(movie)?;
                    }
                    Ok(())
                })
            })
            .collect();
        workers
            .into_iter()
            .try_for_each(|worker| worker.join().expect("a populating thread panicked"))
    })
}

fn publish_concurrently(
    producer: &mut Producer,
    movies: &[Movie],
) -> Result<Option<i64>, producer::Error> {
    producer.run_cycle(|cycle| populate(cycle, movies, 4))
}

/// Movies as lines of tab-separated values: id, title, year.
const MOVIES_TSV: &str = "\
1\tThe Matrix\t1999
2\tBeasts of No Nation\t2015
";

fn parse_movies(text: &str) -> Result<Vec<Movie>, Box<dyn Error + Send + Sync>> {
    let mut movies = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [id, title, year] = fields[..] else {
            return Err(format!("not three fields: {line:?}").into());
        };
        movies.push(Movie {
            id: id.parse()?,
            title: title.to_owned(),
            release_year: year.parse()?,
            actors: HashSet::new(),
        });
    }
    Ok(movies)
}

fn publish_tsv(producer: &mut Producer, text: &str) -> Result<Option<i64>, producer::Error> {
    producer.run_cycle(|cycle| {
        let movies = parse_movies(text)?;
        let mut writer = cycle.writer();
        for movie in &movies {
            writer.add(movie)?;
        }
        Ok::<(), Box<dyn Error + Send + Sync>>(())
    })
}

fn add_movie_by_field(
    producer: &mut IncrementalProducer,
    id: i64,
    title: &str,
    year: i32,
) -> Result<Option<i64>, producer::Error> {
    producer.run_cycle(|cycle| {
        let movie = cycle.state().object_type("Movie")?;
        let field = |name| movie.field_index(name).ok_or("no such field");
        let (id_field, title_field, year_field) =
            (field("id")?, field("title")?, field("releaseYear")?);
        cycle.changes().add_or_modify_with(|writer| {
            writer
                .object(&movie)
                .set_long(id_field, id)
                .set_str(title_field, title)
                .set_int(year_field, year)
                .add()
        })?;
        Ok::<(), Box<dyn Error + Send + Sync>>(())
    })
}

const CAST_SCHEMA_TEXT: &str = "
Actor @PrimaryKey(actorId) {
    long actorId;
    string actorName;
}

CastByName Set<Actor> @HashKey(actorName);
";

fn new_cast_state() -> Result<WriteState, Box<dyn Error>> {
    let state = WriteState::new();
    for schema in schema::parse_all(CAST_SCHEMA_TEXT)? {
        state.add_type(schema)?;
    }
    Ok(state)
}

fn add_cast(state: &WriteState, actors: &[Actor]) -> Result<Ordinal, write::Error> {
    let actor = state.object_type("Actor")?;
    let cast_by_name = state.set_type("CastByName")?;
    let actor_id = actor.field_index("actorId").expect("a field of Actor");
    let actor_name = actor.field_index("actorName").expect("a field of Actor");

    let mut writer = state.writer();
    let mut elements = Vec::with_capacity(actors.len());
    for a in actors {
        let ordinal = writer
            .object(&actor)
            .set_long(actor_id, a.actor_id)
            .set_str(actor_name, &a.actor_name)
            .add()?;
        elements.push(ordinal);
    }
    writer.add_set(&cast_by_name, &elements)
}

fn find_actor_id(state: &ReadState, cast: Ordinal, name: &str) -> Option<i64> {
    let sets = state.set_type("CastByName")?;
    let actors = state.object_type("Actor")?;
    let actor = sets.record(cast)?.find(name)?;
    actors.read_long(actor, actors.field_index("actorId")?)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use hollow_native::model::{Model, View};
    use hollow_native::producer::InMemoryPublisher;

    use super::*;
    use crate::testing::check_output;

    fn movies(n: i64) -> Vec<Movie> {
        (1..=n)
            .map(|id| Movie {
                id,
                title: format!("Movie {id}"),
                release_year: 2000 + (id % 20) as i32,
                actors: HashSet::from([Actor {
                    actor_id: id % 7,
                    actor_name: format!("Actor {}", id % 7),
                }]),
            })
            .collect()
    }

    fn titles(state: &ReadState) -> Vec<String> {
        let view: View<Movie> = Model::new().unwrap().bind(state);
        let mut titles: Vec<String> = view
            .all()
            .map(|movie| movie.title().unwrap().to_string())
            .collect();
        titles.sort();
        titles
    }

    /// Four threads publish the state one thread publishes.
    #[test]
    fn concurrently() {
        let mut one = Producer::builder(InMemoryPublisher::new()).build().unwrap();
        let mut four = Producer::builder(InMemoryPublisher::new()).build().unwrap();
        one.run_cycle(|cycle| populate(cycle, &movies(1000), 1))
            .unwrap();
        publish_concurrently(&mut four, &movies(1000)).unwrap();
        let (a, b) = (one.read_state().unwrap(), four.read_state().unwrap());
        assert_eq!(titles(a), titles(b));
    }

    #[test]
    fn tsv() {
        let mut producer = Producer::builder(InMemoryPublisher::new()).build().unwrap();
        publish_tsv(&mut producer, MOVIES_TSV).unwrap();
        assert_eq!(
            titles(producer.read_state().unwrap()),
            ["Beasts of No Nation", "The Matrix"]
        );
        assert!(publish_tsv(&mut producer, "1\tno year").is_err());
    }

    #[test]
    fn by_field() {
        let mut producer = Producer::builder(InMemoryPublisher::new())
            .build_incremental()
            .unwrap();
        producer.initialize_data_model_for::<Movie>().unwrap();
        add_movie_by_field(&mut producer, 6, "Inception", 2010).unwrap();
        assert_eq!(titles(producer.read_state().unwrap()), ["Inception"]);
    }

    #[test]
    fn low_level() {
        let mut state = new_cast_state().unwrap();
        let actor = |actor_id, name: &str| Actor {
            actor_id,
            actor_name: name.into(),
        };
        let cast = add_cast(
            &state,
            &[actor(101, "Keanu Reeves"), actor(104, "Hugo Weaving")],
        )
        .unwrap();
        let mut snapshot = Vec::new();
        state.write_snapshot(&mut snapshot).unwrap();
        let read = ReadState::read_snapshot(&snapshot[..]).unwrap();
        let mut out = Vec::new();
        let id = find_actor_id(&read, cast, "Hugo Weaving").unwrap();
        writeln!(out, "Hugo Weaving has id {id}").unwrap();
        check_output("add-records", &String::from_utf8(out).unwrap());
    }
}
