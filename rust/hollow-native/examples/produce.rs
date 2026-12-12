// SPDX-License-Identifier: Apache-2.0

//! A producer of the documentation's movie model, publishing to a blob
//! store on the filesystem: restored at startup, validated, listened to,
//! and populated from four threads.
//!
//! ```text
//! cargo run --example produce -- /data/movies
//! ```
//!
//! The model and its `#[derive(Hollow)]` expansion are `models/movie.rs`.

use std::collections::HashSet;
use std::error::Error;
use std::thread;

use hollow_native::consumer::{
    AnnouncementWatcher, FilesystemAnnouncementWatcher, FilesystemRetriever,
};
use hollow_native::model::Model;
use hollow_native::producer::validation::{
    DuplicateDataDetectionValidator, Outcome, RecordCountVarianceValidator, ValidationResult,
    Validator,
};
use hollow_native::producer::{
    self, Cycle, FilesystemAnnouncer, FilesystemBlobStager, FilesystemPublisher, Listener,
    ProducedState, Producer, Status,
};
use hollow_native::write;

#[path = "models/movie.rs"]
mod movie;

use movie::{Actor, Movie};

/// Fails a cycle in which a movie has no title, reading the produced state
/// through the model's typed handles.
struct TitleValidator {
    movies: Model<Movie>,
}

impl Validator for TitleValidator {
    fn name(&self) -> &str {
        "TitleValidator"
    }

    fn validate(&self, produced: &ProducedState<'_>) -> ValidationResult {
        let view = self.movies.bind(produced.state);
        let untitled: Vec<i64> = view
            .all()
            .filter(|movie| movie.title().is_none_or(|t| t.is_empty()))
            .filter_map(|movie| movie.id())
            .collect();
        let result = ValidationResult::builder(self.name());
        if untitled.is_empty() {
            result.passed()
        } else {
            result
                .detail("ids", format!("{untitled:?}"))
                .failed("movies without a title")
        }
    }
}

/// Logs cycles, and new delta chains, which mean consumers that hold a
/// state will load a double snapshot.
struct CycleLog;

impl Listener for CycleLog {
    fn new_delta_chain(&self, version: i64) {
        eprintln!("hollow: version {version} starts a new delta chain");
    }

    fn no_delta(&self, version: i64) {
        eprintln!("hollow: nothing changed in cycle {version}");
    }

    fn cycle_completed(&self, status: &Status<'_>, state: Option<&ProducedState<'_>>) {
        match status.error {
            None => eprintln!(
                "hollow: cycle {} done in {:?}, consumers on {:?}",
                status.version,
                status.elapsed,
                state.map(|s| s.version)
            ),
            Some(err) => eprintln!("hollow: cycle {} failed: {err}", status.version),
        }
    }
}

/// Adds the complete data set from four threads, each with a writer of its
/// own. The cycle is `Sync`, and scoped threads end before the closure
/// returns, so no add can overlap the cycle's publishing.
fn populate(cycle: &Cycle<'_>, movies: &[Movie]) -> Result<(), write::Error> {
    thread::scope(|scope| {
        let workers: Vec<_> = movies
            .chunks(movies.len().div_ceil(4).max(1))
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

/// The source of truth.
fn load_movies() -> Vec<Movie> {
    let keanu = Actor {
        actor_id: 101,
        actor_name: "Keanu Reeves".into(),
    };
    let carrie_anne = Actor {
        actor_id: 102,
        actor_name: "Carrie-Anne Moss".into(),
    };
    vec![
        Movie {
            id: 1,
            title: "The Matrix".into(),
            release_year: 1999,
            actors: HashSet::from([keanu.clone(), carrie_anne]),
        },
        Movie {
            id: 2,
            title: "John Wick".into(),
            release_year: 2014,
            actors: HashSet::from([keanu]),
        },
    ]
}

fn main() -> Result<(), Box<dyn Error>> {
    let dir = std::env::args().nth(1).ok_or("usage: produce DIR")?;
    let staging = std::env::temp_dir().join("movies-staging");

    let mut producer = Producer::builder(FilesystemPublisher::new(&dir))
        .announcer(FilesystemAnnouncer::new(&dir))
        .blob_stager(FilesystemBlobStager::new(staging))
        .num_states_between_snapshots(4)
        .listener(CycleLog)
        .validator(DuplicateDataDetectionValidator::new("Movie"))
        .validator(RecordCountVarianceValidator::new("Movie", 50.0)?)
        .validator(TitleValidator {
            movies: Model::new()?,
        })
        .build()?;
    producer.initialize_data_model_for::<Movie>()?;

    // Continue the delta chain of the announced version, if there is one,
    // so that consumers keep applying deltas.
    if let Some(announced) = FilesystemAnnouncementWatcher::new(&dir).latest()? {
        producer.restore(announced.version, &FilesystemRetriever::new(&dir))?;
    }

    let movies = load_movies();
    match producer.run_cycle(|cycle| populate(cycle, &movies)) {
        Ok(version) => println!("consumers are on {version:?}"),
        Err(producer::Error::Validation(status)) => {
            for result in status.results() {
                if result.outcome() != Outcome::Passed {
                    eprintln!(
                        "{} {}: {:?}",
                        result.outcome(),
                        result.name(),
                        result.message()
                    );
                }
            }
            return Err("the new state failed validation; consumers stay where they were".into());
        }
        Err(err) => return Err(err.into()),
    }
    println!("{:?}", producer.metrics());
    Ok(())
}
