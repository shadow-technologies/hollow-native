// SPDX-License-Identifier: Apache-2.0

//! A consumer following a filesystem blob store, with a primary key index,
//! a hash index and a typed view attached, serving lookups from several
//! threads while a follower refreshes it in the background.
//!
//! ```text
//! cargo run --example follow -- /data/movies
//! ```
//!
//! The data model is the documentation's:
//!
//! ```text
//! Actor @PrimaryKey(actorId) { long actorId; string actorName; }
//! SetOfActor Set<Actor> @HashKey(actorId);
//! Movie @PrimaryKey(id) { long id; string title; int releaseYear; SetOfActor actors; }
//! ```

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use hollow_native::consumer::{
    self, Attach, Attachment, Consumer, FilesystemAnnouncementWatcher, FilesystemRetriever,
    Follower, RefreshListener,
};
use hollow_native::index::{HashIndex, UniqueKeyIndex};
use hollow_native::read::{Column, ObjectState, Ordinal, ReadState, SetState, TypeState};

/// The types and columns requests read: a typed view of one version, the
/// kind of value a derive macro generates.
#[derive(Clone)]
struct MovieView {
    movies: Arc<ObjectState>,
    actors: Arc<ObjectState>,
    casts: Arc<SetState>,
    title: Column<str>,
    release_year: Column<i32>,
    cast: Column<Ordinal>,
    actor_name: Column<str>,
}

impl MovieView {
    /// The names of the actors of the movie at `movie`.
    fn cast_names(&self, movie: Ordinal) -> Vec<String> {
        let Some(cast) = self.cast.get(movie).and_then(|set| self.casts.record(set)) else {
            return Vec::new(); // a null set of actors
        };
        cast.iter()
            .filter_map(|actor| self.actor_name.get(actor).map(String::from))
            .collect()
    }
}

/// Builds a [`MovieView`] for each version, and keeps the previous one's
/// columns when none of its types changed.
struct MovieViews;

type BoxError = Box<dyn Error + Send + Sync>;

impl Attach for MovieViews {
    type Value = MovieView;
    type Error = BoxError;

    fn build(&self, state: &ReadState) -> Result<MovieView, BoxError> {
        let movies = state
            .type_state("Movie")
            .and_then(TypeState::as_object)
            .ok_or("no Movie type")?;
        let actors = state
            .type_state("Actor")
            .and_then(TypeState::as_object)
            .ok_or("no Actor type")?;
        let casts = state
            .type_state("SetOfActor")
            .and_then(TypeState::as_set)
            .ok_or("no SetOfActor type")?;
        Ok(MovieView {
            title: Column::new(movies, "title")?,
            release_year: Column::new(movies, "releaseYear")?,
            cast: Column::new(movies, "actors")?,
            actor_name: Column::new(actors, "actorName")?,
            movies: Arc::clone(movies),
            actors: Arc::clone(actors),
            casts: Arc::clone(casts),
        })
    }

    fn update(
        &self,
        previous: &MovieView,
        _: &ReadState,
        state: &ReadState,
    ) -> Result<MovieView, BoxError> {
        let movies = state.type_state("Movie").and_then(TypeState::as_object);
        let actors = state.type_state("Actor").and_then(TypeState::as_object);
        let casts = state.type_state("SetOfActor").and_then(TypeState::as_set);
        if movies.is_some_and(|m| Arc::ptr_eq(m, &previous.movies))
            && actors.is_some_and(|a| Arc::ptr_eq(a, &previous.actors))
            && casts.is_some_and(|c| Arc::ptr_eq(c, &previous.casts))
        {
            // The same type states: the previous view reads this version too.
            Ok(previous.clone())
        } else {
            self.build(state)
        }
    }
}

/// What requests need: the consumer and the handles of its attachments.
struct Catalog {
    consumer: Arc<Consumer>,
    by_id: Attachment<UniqueKeyIndex>,
    by_actor: Attachment<HashIndex>,
    view: Attachment<MovieView>,
}

impl Catalog {
    /// Answers one request from one consistent version: the bundle is
    /// taken once, and the indexes and the view read that version, however
    /// the follower moves the consumer meanwhile.
    fn describe(&self, movie_id: i64) -> Result<String, consumer::Error> {
        let bundle = self.consumer.current();
        let view = bundle.get(&self.view)?;
        let Some(movie) = bundle.get(&self.by_id)?.find(movie_id) else {
            return Ok(format!(
                "no movie {movie_id} in version {:?}",
                bundle.version()
            ));
        };
        let title = view.title.get(movie).map(|t| t.to_string_lossy());
        let year = view.release_year.get(movie);
        let cast = view.cast_names(movie);
        Ok(format!("{movie_id}: {title:?} ({year:?}) with {cast:?}"))
    }

    /// The titles of the movies an actor is in, from one version.
    fn filmography(&self, actor_id: i64) -> Result<Vec<String>, consumer::Error> {
        let bundle = self.consumer.current();
        let view = bundle.get(&self.view)?;
        let movies = bundle.get(&self.by_actor)?.find_matches(actor_id);
        Ok(movies
            .iter()
            .filter_map(|movie| view.title.get(movie).map(String::from))
            .collect())
    }
}

/// Logs refreshes as they happen; it runs on the refreshing thread.
struct RefreshLog;

impl RefreshListener for RefreshLog {
    fn refresh_successful(&self, before: Option<i64>, after: Option<i64>, _requested: i64) {
        eprintln!("refreshed from {before:?} to {after:?}");
    }

    fn refresh_failed(
        &self,
        before: Option<i64>,
        after: Option<i64>,
        requested: i64,
        error: &consumer::Error,
    ) {
        eprintln!("refresh from {before:?} to {requested} failed at {after:?}: {error}");
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let dir = std::env::args().nth(1).ok_or("usage: follow DIR")?;
    let consumer = Arc::new(
        Consumer::builder(FilesystemRetriever::new(&dir))
            .announcement_watcher(FilesystemAnnouncementWatcher::new(&dir))
            .listener(RefreshLog)
            .build(),
    );

    // Attach before the first refresh, so that the first version published
    // already carries everything.
    let catalog = Catalog {
        by_id: consumer.attach_index(|state| UniqueKeyIndex::primary_key(state, "Movie")),
        by_actor: consumer
            .attach_index(|state| HashIndex::new(state, "Movie", "", ["actors.element.actorId"])),
        view: consumer.attach(MovieViews),
        consumer: Arc::clone(&consumer),
    };

    consumer.refresh()?;
    let follower = Follower::spawn(Arc::clone(&consumer), Duration::from_secs(1))?;

    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        for worker in 0..4_i64 {
            let (catalog, stop) = (&catalog, &stop);
            scope.spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    match catalog.describe(worker + 1) {
                        Ok(line) => println!("{line}"),
                        // An attachment that failed to build for this
                        // version fails these requests only; the consumer
                        // and the other attachments go on.
                        Err(err) => eprintln!("lookup failed: {err}"),
                    }
                    if let Ok(titles) = catalog.filmography(100 + worker) {
                        println!("actor {}: {titles:?}", 100 + worker);
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            });
        }
        thread::sleep(Duration::from_secs(10));
        stop.store(true, Ordering::Relaxed);
    });

    follower.stop();
    Ok(())
}
