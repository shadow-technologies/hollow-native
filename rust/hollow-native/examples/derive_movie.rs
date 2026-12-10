// SPDX-License-Identifier: Apache-2.0

//! The typed layer on the documentation's movie model: what
//! `#[derive(Hollow)]` gives an application, used end to end. The
//! expansion itself, written out by hand, is `models/movie.rs`.
//!
//! ```text
//! cargo run --example derive_movie -- /data/movies
//! ```
//!
//! 1. The model's schemas, from the Rust types alone.
//! 2. The object mapper: a write state fed with `Movie` values, written as
//!    a snapshot to the blob store.
//! 3. A consumer of the store with the model attached (a typed view of
//!    every version), a typed primary key index and a typed hash index.
//! 4. A request handler reading through handles, and a deserialising read.

use std::collections::HashSet;
use std::error::Error;
use std::sync::Arc;

use hollow_native::blob::Blob;
use hollow_native::consumer::{self, Attachment, Consumer, FilesystemRetriever};
use hollow_native::model::{self, Model, PrimaryKeyIndex, View};
use hollow_native::write::WriteState;

#[path = "models/movie.rs"]
mod movie;

use movie::{Actor, Movie, MovieRef};

/// What requests need: the consumer and its typed attachments.
struct Catalog {
    consumer: Arc<Consumer>,
    view: Attachment<View<Movie>>,
    by_id: Attachment<PrimaryKeyIndex<Movie>>,
    by_actor: Attachment<model::HashIndex<Movie>>,
}

impl Catalog {
    fn new(consumer: Arc<Consumer>) -> Result<Catalog, model::Error> {
        // Described and checked once; cheap to clone.
        let movies = Model::<Movie>::new()?;
        Ok(Catalog {
            // The model is an attachment: every bundle carries a view bound
            // to its state, updated from the previous one.
            view: consumer.attach(movies.clone()),
            by_id: consumer.attach_index({
                let movies = movies.clone();
                move |state| PrimaryKeyIndex::new(&movies, state)
            }),
            by_actor: consumer.attach_index(move |state| {
                model::HashIndex::new(&movies, &movies, state, "", ["actors.element.actorId"])
            }),
            consumer,
        })
    }

    /// One request, from one consistent version: the index and the view
    /// read the same state, and every read is a handle's.
    fn describe(&self, movie_id: i64) -> Result<String, consumer::Error> {
        let bundle = self.consumer.current();
        // The key's type is checked at compile time: `Movie`'s key is
        // `#[hollow(key)] id: i64`.
        let Some(movie) = bundle.get(&self.by_id)?.find(movie_id) else {
            return Ok(format!("no movie {movie_id}"));
        };
        Ok(describe_movie(movie))
    }

    /// The titles of the movies an actor plays in.
    fn filmography(&self, actor_id: i64) -> Result<Vec<String>, consumer::Error> {
        let bundle = self.consumer.current();
        let movies = bundle.get(&self.by_actor)?.find_matches(actor_id);
        Ok(movies
            .filter_map(|movie| movie.title().map(String::from))
            .collect())
    }

    /// Every movie released in `year`, deserialised: an explicit,
    /// allocating read, for code that wants owned values.
    fn released_in(&self, year: i32) -> Result<Vec<Movie>, Box<dyn Error>> {
        let bundle = self.consumer.current();
        let view = bundle.get(&self.view)?;
        let mut movies = Vec::new();
        for movie in view.all().filter(|m| m.release_year() == Some(year)) {
            movies.push(movie.read_owned()?);
        }
        Ok(movies)
    }
}

/// Reads a movie through its handle: positions were resolved when the view
/// was bound, so each getter is a column read, and `actors()` returns the
/// set's handle without a lookup.
fn describe_movie(movie: MovieRef<'_>) -> String {
    let title = movie.title().map(|t| t.to_string_lossy().into_owned());
    let year = movie.release_year();
    let mut cast = Vec::new();
    if let Some(actors) = movie.actors() {
        for actor in actors.iter() {
            if let Some(name) = actor.actor_name() {
                cast.push(name.to_string());
            }
        }
        // The set is hashed by `Actor`'s primary key: found without a scan.
        if let Some(keanu) = actors.find(101i64) {
            cast.push(format!("(and {:?})", keanu.actor_name()));
        }
    }
    format!("{title:?} ({year:?}) with {cast:?}")
}

/// Writes version 1 of the store: the object mapper adds each movie and the
/// actors it references, depth first, and the write state writes the
/// snapshot.
fn publish_snapshot(dir: &std::path::Path) -> Result<(), Box<dyn Error>> {
    let keanu = Actor {
        actor_id: 101,
        actor_name: "Keanu Reeves".into(),
    };
    let movies = [Movie {
        id: 1,
        title: "The Matrix".into(),
        release_year: 1999,
        actors: HashSet::from([keanu.clone()]),
    }];
    let mut state = WriteState::new();
    state.register::<Movie>()?; // optional: the first add registers it
    {
        let mut writer = state.writer();
        for movie in &movies {
            writer.add(movie)?;
        }
    } // writes take `&mut`: no writer may still be adding
    let mut out = std::fs::File::create(Blob::Snapshot { version: 1 }.local_path(dir))?;
    state.write_snapshot(&mut out)?;
    hollow_native::blob::write_announcement(dir, 1)?;
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let dir = std::env::args().nth(1).ok_or("usage: derive_movie DIR")?;
    let dir = std::path::Path::new(&dir);

    for schema in Model::<Movie>::new()?.schemas() {
        println!("{schema}");
    }

    publish_snapshot(dir)?;

    let consumer = Arc::new(Consumer::builder(FilesystemRetriever::new(dir)).build());
    let catalog = Catalog::new(Arc::clone(&consumer))?;
    consumer.refresh()?;

    println!("{}", catalog.describe(1)?);
    println!("{:?}", catalog.filmography(101)?);
    println!("{:?}", catalog.released_in(1999)?);
    Ok(())
}
