// SPDX-License-Identifier: Apache-2.0

//! The program of the first-run page (`docs/rust/get-started.md`): a
//! producer that publishes a small data set to a directory and changes it
//! every cycle, and a consumer that follows it, in one process.
//!
//! ```text
//! cargo run -p hollow-docsite --bin quickstart
//! ```

use std::error::Error;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use hollow_native::Hollow;
use hollow_native::consumer::{
    Consumer, FilesystemAnnouncementWatcher, FilesystemRetriever, Follower, RefreshListener,
};
use hollow_native::producer::{FilesystemAnnouncer, FilesystemPublisher, Producer};
use hollow_native::read::ReadState;
use hollow_native::write;

/// A movie, the data model of the first run.
#[derive(Hollow, Clone)]
pub struct Movie {
    /// The primary key.
    #[hollow(key)]
    pub id: i64,
    /// Stored in the record.
    #[hollow(inline)]
    pub title: String,
    /// The year of release.
    pub release_year: i32,
}

/// Publishes `cycles` states to `dir`, one every `interval`, and follows
/// them with a consumer, printing what both sides do to `out`.
///
/// # Errors
///
/// When a cycle or a refresh fails, or `out` cannot be written.
pub fn run(
    dir: &Path,
    cycles: i64,
    interval: Duration,
    out: &mut impl Write,
) -> Result<(), Box<dyn Error>> {
    // The producer writes blobs and the announcement to dir.
    let mut producer = Producer::builder(FilesystemPublisher::new(dir))
        .announcer(FilesystemAnnouncer::new(dir))
        .build()?;

    // The consumer reads blobs from dir. Its follower checks the
    // announcement every interval and refreshes the consumer when it
    // changes; the listener sends each update it makes to `updates`.
    let (sender, updates) = mpsc::channel();
    let consumer = Arc::new(
        Consumer::builder(FilesystemRetriever::new(dir))
            .announcement_watcher(FilesystemAnnouncementWatcher::new(dir))
            .listener(Printer { updates: sender })
            .build(),
    );
    let follower = Follower::spawn(Arc::clone(&consumer), interval)?;

    let mut movies = vec![
        Movie {
            id: 1,
            title: "The Matrix".into(),
            release_year: 1999,
        },
        Movie {
            id: 2,
            title: "Beasts of No Nation".into(),
            release_year: 2015,
        },
        Movie {
            id: 3,
            title: "Pulp Fiction".into(),
            release_year: 1994,
        },
    ];
    for cycle in 1..=cycles {
        if cycle > 1 {
            movies = change(movies, cycle);
        }
        let version = producer.run_cycle(|cycle| {
            let mut writer = cycle.writer();
            for movie in &movies {
                writer.add(movie)?;
            }
            Ok::<(), write::Error>(())
        })?;
        writeln!(
            out,
            "producer: cycle {cycle} published {} movies",
            movies.len()
        )?;
        // Wait until the consumer has followed the announcement.
        for (reached, line) in &updates {
            writeln!(out, "{line}")?;
            if Some(reached) == version {
                break;
            }
        }
    }
    follower.stop();
    Ok(())
}

/// The next cycle's data set: one movie added, and from the third cycle on
/// the oldest one removed.
fn change(mut movies: Vec<Movie>, cycle: i64) -> Vec<Movie> {
    movies.push(Movie {
        id: cycle + 2,
        title: format!("Sequel {cycle}"),
        release_year: 2024,
    });
    if cycle >= 3 {
        movies.remove(0);
    }
    movies
}

/// A refresh listener that reports every update the consumer makes. It runs
/// on the follower's thread.
struct Printer {
    updates: mpsc::Sender<(i64, String)>,
}

impl RefreshListener for Printer {
    fn snapshot_update_occurred(&self, version: i64, state: &ReadState) {
        let line = format!(
            "consumer: loaded a snapshot, {} movies",
            count_movies(state)
        );
        let _ = self.updates.send((version, line));
    }

    fn delta_update_occurred(&self, version: i64, state: &ReadState) {
        let line = format!("consumer: applied a delta, {} movies", count_movies(state));
        let _ = self.updates.send((version, line));
    }
}

fn count_movies(state: &ReadState) -> usize {
    state
        .type_state("Movie")
        .map_or(0, |movies| movies.populated_ordinals().len())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::testing::{TempDir, check_output};

    /// Runs the first-run program and compares what it prints with the
    /// output the page quotes.
    #[test]
    fn quickstart() {
        let dir = TempDir::new("quickstart");
        let mut out = Vec::new();
        super::run(dir.path(), 3, Duration::from_millis(10), &mut out).unwrap();
        check_output("quickstart", &String::from_utf8(out).unwrap());
    }
}
