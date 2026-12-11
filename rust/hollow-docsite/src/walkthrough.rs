// SPDX-License-Identifier: Apache-2.0

//! The samples of `docs/rust/walkthrough.md`: the life of a data set, from
//! a first snapshot to a restored producer.

use std::collections::HashSet;
use std::error::Error;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use hollow_native::consumer::{
    AnnouncementWatcher, Attachment, Consumer, FilesystemAnnouncementWatcher, FilesystemRetriever,
};
use hollow_native::model::{Model, PrimaryKeyIndex, View};
use hollow_native::producer::{
    self, FilesystemAnnouncer, FilesystemPublisher, IncrementalProducer, Producer,
};
use hollow_native::write;

use crate::movie::{Actor, Movie};
use crate::movie_api;

/// The first data set.
fn movies() -> Vec<Movie> {
    vec![
        Movie {
            id: 1,
            title: "The Matrix".into(),
            release_year: 1999,
            actors: HashSet::new(),
        },
        Movie {
            id: 2,
            title: "Beasts of No Nation".into(),
            release_year: 2015,
            actors: HashSet::new(),
        },
        Movie {
            id: 3,
            title: "Pulp Fiction".into(),
            release_year: 1994,
            actors: HashSet::new(),
        },
    ]
}

/// The data set later: movie 3 is gone, movies 4 and 5 are new.
fn updated_movies() -> Vec<Movie> {
    vec![
        Movie {
            id: 1,
            title: "The Matrix".into(),
            release_year: 1999,
            actors: HashSet::new(),
        },
        Movie {
            id: 2,
            title: "Beasts of No Nation".into(),
            release_year: 2015,
            actors: HashSet::new(),
        },
        Movie {
            id: 4,
            title: "Goodfellas".into(),
            release_year: 1990,
            actors: HashSet::new(),
        },
        Movie {
            id: 5,
            title: "Inception".into(),
            release_year: 2010,
            actors: HashSet::new(),
        },
    ]
}

/// Movies that reference their actors.
fn movies_with_actors() -> Vec<Movie> {
    let actor = |actor_id, name: &str| Actor {
        actor_id,
        actor_name: name.into(),
    };
    vec![
        Movie {
            id: 1,
            title: "The Matrix".into(),
            release_year: 1999,
            actors: HashSet::from([
                actor(101, "Keanu Reeves"),
                actor(102, "Laurence Fishburne"),
                actor(103, "Carrie-Anne Moss"),
                actor(104, "Hugo Weaving"),
            ]),
        },
        Movie {
            id: 6,
            title: "Event Horizon".into(),
            release_year: 1997,
            actors: HashSet::from([actor(102, "Laurence Fishburne"), actor(105, "Sam Neill")]),
        },
    ]
}

fn new_producer(publish_dir: &Path) -> Result<Producer, producer::Error> {
    Producer::builder(FilesystemPublisher::new(publish_dir))
        .announcer(FilesystemAnnouncer::new(publish_dir))
        .build()
}

fn publish_movies(
    producer: &mut Producer,
    movies: &[Movie],
) -> Result<Option<i64>, producer::Error> {
    producer.run_cycle(|cycle| {
        let mut writer = cycle.writer();
        for movie in movies {
            writer.add(movie)?;
        }
        Ok::<(), write::Error>(())
    })
}

fn write_schema_file(path: &Path) -> Result<(), Box<dyn Error>> {
    let model = Model::<Movie>::new()?;
    let schemas: Vec<String> = model.schemas().iter().map(|s| s.to_string()).collect();
    std::fs::write(path, schemas.join("\n\n") + "\n")?;
    Ok(())
}

/// A consumer of the movie data set, and the values attached to it: every
/// version the consumer publishes carries a typed view bound to its state
/// and two primary key indexes built for it.
struct Movies {
    consumer: Arc<Consumer>,
    view: Attachment<View<movie_api::Movie>>,
    by_id: Attachment<PrimaryKeyIndex<movie_api::Movie>>,
    actors_by_id: Attachment<PrimaryKeyIndex<movie_api::Actor>>,
}

fn new_consumer(publish_dir: &Path) -> Result<Movies, Box<dyn Error>> {
    let consumer = Arc::new(
        Consumer::builder(FilesystemRetriever::new(publish_dir))
            .announcement_watcher(FilesystemAnnouncementWatcher::new(publish_dir))
            .build(),
    );
    // Described once, and checked against Java's mapping rules.
    let movies = Model::<movie_api::Movie>::new()?;
    let actors = Model::<movie_api::Actor>::new()?;
    // Attach before the first refresh, so that every version carries them.
    let view = consumer.attach(movies.clone());
    let by_id = consumer.attach_index(move |state| PrimaryKeyIndex::new(&movies, state));
    let actors_by_id = consumer.attach_index(move |state| PrimaryKeyIndex::new(&actors, state));

    consumer.refresh()?;
    Ok(Movies {
        consumer,
        view,
        by_id,
        actors_by_id,
    })
}

fn print_movies(out: &mut impl Write, movies: &Movies) -> Result<(), Box<dyn Error>> {
    let bundle = movies.consumer.current();
    for movie in bundle.get(&movies.view)?.all() {
        let id = movie.id().unwrap_or_default();
        let title = movie.title().map(|t| t.to_string()).unwrap_or_default();
        let year = movie.release_year().unwrap_or_default();
        writeln!(out, "{id}, {title}, {year}")?;
    }
    Ok(())
}

fn publish_changes(
    producer: &mut IncrementalProducer,
    changed: &[Movie],
    removed_ids: &[i64],
) -> Result<Option<i64>, producer::Error> {
    producer.run_cycle(|cycle| {
        let changes = cycle.changes();
        for movie in changed {
            changes.add_or_modify(movie)?;
        }
        for &id in removed_ids {
            changes.delete_key("Movie", id)?;
        }
        Ok::<(), write::Error>(())
    })
}

fn find_movie(out: &mut impl Write, movies: &Movies) -> Result<(), Box<dyn Error>> {
    let bundle = movies.consumer.current();
    let by_id = bundle.get(&movies.by_id)?;
    if let Some(title) = by_id.find(2).and_then(|movie| movie.title()) {
        writeln!(out, "Found movie: {title}")?;
    }
    Ok(())
}

fn find_actor(out: &mut impl Write, movies: &Movies) -> Result<(), Box<dyn Error>> {
    let bundle = movies.consumer.current();
    let actors = bundle.get(&movies.actors_by_id)?;
    if let Some(name) = actors.find(102).and_then(|actor| actor.actor_name()) {
        writeln!(out, "Found actor: {name}")?;
    }
    writeln!(out, "Actor records: {}", actors.view().len())?;
    Ok(())
}

fn start_producer(publish_dir: &Path) -> Result<Producer, Box<dyn Error>> {
    let mut producer = new_producer(publish_dir)?;
    producer.initialize_data_model_for::<Movie>()?;
    // Restore loads the announced state the way a consumer does: from the
    // nearest snapshot, following deltas if that version has no snapshot of
    // its own.
    let watcher = FilesystemAnnouncementWatcher::new(publish_dir);
    if let Some(announced) = watcher.latest()? {
        producer.restore(announced.version, &FilesystemRetriever::new(publish_dir))?;
    }
    // Otherwise nothing was published yet: the first cycle starts a delta chain.
    Ok(producer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{TempDir, check_output};

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .map(|name| name.split('-').next().unwrap().to_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn walkthrough() {
        let dir = TempDir::new("walkthrough");
        let mut out = Vec::new();

        let mut producer = new_producer(dir.path()).unwrap();
        let first = publish_movies(&mut producer, &movies()).unwrap();
        assert!(first.is_some());
        assert_eq!(
            files(dir.path()),
            ["announced.version", "header", "snapshot"]
        );

        let movies_consumer = new_consumer(dir.path()).unwrap();
        print_movies(&mut out, &movies_consumer).unwrap();

        publish_movies(&mut producer, &updated_movies()).unwrap();
        movies_consumer.consumer.refresh().unwrap();
        print_movies(&mut out, &movies_consumer).unwrap();
        find_movie(&mut out, &movies_consumer).unwrap();

        publish_movies(&mut producer, &movies_with_actors()).unwrap();
        movies_consumer.consumer.refresh().unwrap();
        find_actor(&mut out, &movies_consumer).unwrap();

        check_output("walkthrough", &String::from_utf8(out).unwrap());
    }

    /// The incremental producer publishes the same state as the full cycle.
    #[test]
    fn incremental() {
        let dir = TempDir::new("walkthrough-incremental");
        let mut producer = Producer::builder(FilesystemPublisher::new(dir.path()))
            .announcer(FilesystemAnnouncer::new(dir.path()))
            .build_incremental()
            .unwrap();
        producer.initialize_data_model_for::<Movie>().unwrap();
        publish_changes(&mut producer, &movies(), &[]).unwrap();
        let new = &updated_movies()[2..];
        publish_changes(&mut producer, new, &[3]).unwrap();

        let movies = new_consumer(dir.path()).unwrap();
        let mut out = Vec::new();
        print_movies(&mut out, &movies).unwrap();
        let mut lines: Vec<_> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(String::from)
            .collect();
        lines.sort();
        assert_eq!(
            lines,
            [
                "1, The Matrix, 1999",
                "2, Beasts of No Nation, 2015",
                "4, Goodfellas, 1990",
                "5, Inception, 2010"
            ]
        );
    }

    /// A restarted producer continues the delta chain.
    #[test]
    fn restore() {
        let dir = TempDir::new("walkthrough-restore");
        let mut first = start_producer(dir.path()).unwrap();
        let v1 = publish_movies(&mut first, &movies()).unwrap().unwrap();
        drop(first);
        let mut second = start_producer(dir.path()).unwrap();
        assert_eq!(second.version(), Some(v1));
        let v2 = publish_movies(&mut second, &updated_movies())
            .unwrap()
            .unwrap();
        assert!(dir.path().join(format!("delta-{v1}-{v2}")).exists());
    }

    /// `movie.hollow` is the schema of `Movie`, which the build script
    /// generates `movie_api` from.
    #[test]
    fn schema_file() {
        let dir = TempDir::new("walkthrough-schema");
        let path = dir.path().join("movie.hollow");
        write_schema_file(&path).unwrap();
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("movie.hollow");
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            std::fs::read_to_string(file).unwrap(),
            "movie.hollow is not the schema of Movie"
        );
    }
}
