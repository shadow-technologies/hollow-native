// SPDX-License-Identifier: Apache-2.0

//! The samples of `docs/rust/read-data.md`: typed handles, owned values,
//! and the generic read API.

use std::error::Error;
use std::io::Write;

use hollow_native::model::{PrimaryKeyIndex, View};
use hollow_native::read::{Column, Ordinal, ReadState};

use crate::movie::{Movie, MovieRef};

fn print_cast(out: &mut impl Write, movie: MovieRef<'_>) -> std::io::Result<()> {
    let title = movie.title().map(|t| t.to_string()).unwrap_or_default();
    let Some(actors) = movie.actors() else {
        return writeln!(out, "{title} has no cast");
    };
    writeln!(out, "{title} ({} actors):", actors.len())?;
    for actor in actors.iter() {
        if let Some(name) = actor.actor_name() {
            writeln!(out, "- {name}")?;
        }
    }
    Ok(())
}

/// A movie found by its key. An index hands out a handle holding the
/// record's ordinal: `located` finds the record once for the fields read.
fn print_movie(
    out: &mut impl Write,
    by_id: &PrimaryKeyIndex<Movie>,
    id: i64,
) -> std::io::Result<()> {
    let Some(movie) = by_id.find(id).map(MovieRef::located) else {
        return writeln!(out, "no movie {id}");
    };
    let title = movie.title().map(|t| t.to_string()).unwrap_or_default();
    let year = movie.release_year().unwrap_or_default();
    writeln!(out, "{title} ({year})")
}

pub(crate) fn count_movies_from(view: &View<Movie>, year: i32) -> usize {
    view.all()
        .filter(|movie| movie.release_year() == Some(year))
        .count()
}

fn movies_from(view: &View<Movie>, year: i32) -> Result<Vec<Movie>, Box<dyn Error>> {
    let mut movies = Vec::new();
    for movie in view.all().filter(|m| m.release_year() == Some(year)) {
        movies.push(movie.read_owned()?);
    }
    Ok(movies)
}

fn print_cast_generic(
    out: &mut impl Write,
    state: &ReadState,
    movie: Ordinal,
) -> Result<(), Box<dyn Error>> {
    let movies = state.object_type("Movie").ok_or("no Movie type")?;
    let sets = state.set_type("SetOfActor").ok_or("no SetOfActor type")?;
    let actors = state.object_type("Actor").ok_or("no Actor type")?;
    let title = movies.field_index("title").ok_or("no title field")?;
    let cast = movies.field_index("actors").ok_or("no actors field")?;
    let actor_name = actors
        .field_index("actorName")
        .ok_or("no actorName field")?;

    let title = movies.read_str(movie, title).ok_or("no title")?;
    let Some(set) = movies.read_ref(movie, cast).and_then(|s| sets.record(s)) else {
        return Ok(()); // null: no cast
    };
    for actor in set.iter() {
        if let Some(name) = actors.read_str(actor, actor_name) {
            writeln!(out, "{title} stars {name}")?;
        }
    }
    Ok(())
}

fn sum_release_years(state: &ReadState) -> Result<i64, Box<dyn Error>> {
    let movies = state.object_type("Movie").ok_or("no Movie type")?;
    let year: Column<i32> = Column::new(movies, "releaseYear")?;
    let mut sum = 0;
    for ordinal in movies.populated_ordinals() {
        if let Some(y) = year.get(ordinal) {
            sum += i64::from(y);
        }
    }
    Ok(sum)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::Path;

    use hollow_native::model::Model;
    use hollow_native::write::WriteState;
    use hollow_native::{codegen, schema};

    use super::*;
    use crate::movie::Actor;
    use crate::testing::check_output;

    fn state() -> ReadState {
        let actor = |actor_id, name: &str| Actor {
            actor_id,
            actor_name: name.into(),
        };
        let movies = [
            Movie {
                id: 1,
                title: "The Matrix".into(),
                release_year: 1999,
                actors: HashSet::from([
                    actor(101, "Keanu Reeves"),
                    actor(102, "Laurence Fishburne"),
                ]),
            },
            Movie {
                id: 6,
                title: "Event Horizon".into(),
                release_year: 1997,
                actors: HashSet::from([actor(102, "Laurence Fishburne"), actor(105, "Sam Neill")]),
            },
        ];
        let mut state = WriteState::new();
        {
            let mut writer = state.writer();
            for movie in &movies {
                writer.add(movie).unwrap();
            }
        }
        let mut snapshot = Vec::new();
        state.write_snapshot(&mut snapshot).unwrap();
        ReadState::read_snapshot(&snapshot[..]).unwrap()
    }

    #[test]
    fn read_data() {
        let state = state();
        let view = Model::<Movie>::new().unwrap().bind(&state);
        let mut out = Vec::new();
        let event_horizon = view.all().find(|m| m.id() == Some(6)).unwrap();
        print_cast(&mut out, event_horizon).unwrap();
        writeln!(out, "---").unwrap();
        print_cast_generic(&mut out, &state, event_horizon.ordinal()).unwrap();
        writeln!(out, "---").unwrap();
        let by_id = PrimaryKeyIndex::new(&Model::<Movie>::new().unwrap(), &state).unwrap();
        print_movie(&mut out, &by_id, 6).unwrap();
        check_output("read-data", &String::from_utf8(out).unwrap());

        assert_eq!(count_movies_from(&view, 1999), 1);
        let owned = movies_from(&view, 1997).unwrap();
        assert_eq!(owned[0].title, "Event Horizon");
        assert_eq!(owned[0].actors.len(), 2);
        assert_eq!(sum_release_years(&state).unwrap(), 1999 + 1997);
    }

    /// What the build script generates from movie.hollow, recorded for the
    /// page that shows it.
    #[test]
    fn generated_structs() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("movie.hollow");
        let schemas = schema::parse_all(&std::fs::read_to_string(file).unwrap()).unwrap();
        let source = codegen::generate(&schemas, &codegen::Config::new()).unwrap();
        check_output("movie-api", &source);
    }
}
