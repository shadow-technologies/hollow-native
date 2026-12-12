// SPDX-License-Identifier: Apache-2.0

//! An incremental producer: each cycle records changes keyed by primary key
//! (add or modify, add if absent, delete) instead of adding the whole data
//! set, from several threads, with mapped values and with records built at
//! run time. This is the parity driver's `produce --incremental true`.
//!
//! ```text
//! cargo run --example produce_incremental -- /data/movies
//! ```

use std::collections::HashSet;
use std::error::Error;
use std::thread;

use hollow_native::consumer::{
    AnnouncementWatcher, FilesystemAnnouncementWatcher, FilesystemRetriever,
};
use hollow_native::producer::{
    FilesystemAnnouncer, FilesystemPublisher, IncrementalCycle, Producer,
};
use hollow_native::read::KeyValue;
use hollow_native::write;

#[path = "models/movie.rs"]
mod movie;

use movie::{Actor, Movie};

/// A change from the source of truth.
enum Change {
    Upsert(Movie),
    Insert(Movie),
    Remove(i64),
    /// A record known only by its schema: the driver's JSON records.
    UpsertDynamic {
        id: i64,
        title: String,
    },
}

/// Records the changes of one cycle, from two threads: the cycle is `Sync`
/// and its changes take `&self`.
fn record(cycle: &IncrementalCycle<'_>, changes: &[Change]) -> Result<(), write::Error> {
    // Type handles and positions, resolved once for the cycle.
    let movie_type = cycle.state().object_type("Movie")?;
    let (id, title) = (
        movie_type.field_index("id").expect("Movie has an id"),
        movie_type.field_index("title").expect("Movie has a title"),
    );
    thread::scope(|scope| {
        let workers: Vec<_> = changes
            .chunks(changes.len().div_ceil(2).max(1))
            .map(|chunk| {
                let movie_type = &movie_type;
                scope.spawn(move || -> Result<(), write::Error> {
                    let changes = cycle.changes();
                    for change in chunk {
                        match change {
                            Change::Upsert(movie) => changes.add_or_modify(movie)?,
                            Change::Insert(movie) => changes.add_if_absent(movie)?,
                            Change::Remove(movie_id) => changes.delete_key("Movie", *movie_id)?,
                            Change::UpsertDynamic {
                                id: movie_id,
                                title: name,
                            } => {
                                changes.add_or_modify_with(|w| {
                                    w.object(movie_type)
                                        .set_long(id, *movie_id)
                                        .set_str(title, name)
                                        .add()
                                })?;
                            }
                        }
                    }
                    Ok(())
                })
            })
            .collect();
        workers
            .into_iter()
            .try_for_each(|worker| worker.join().expect("a recording thread panicked"))
    })
}

fn main() -> Result<(), Box<dyn Error>> {
    let dir = std::env::args()
        .nth(1)
        .ok_or("usage: produce_incremental DIR")?;
    let mut producer = Producer::builder(FilesystemPublisher::new(&dir))
        .announcer(FilesystemAnnouncer::new(&dir))
        .build_incremental()?;
    producer.initialize_data_model_for::<Movie>()?;
    if let Some(announced) = FilesystemAnnouncementWatcher::new(&dir).latest()? {
        // The next cycle carries the restored state over.
        producer.restore(announced.version, &FilesystemRetriever::new(&dir))?;
    }

    let keanu = Actor {
        actor_id: 101,
        actor_name: "Keanu Reeves".into(),
    };
    let changes = vec![
        Change::Upsert(Movie {
            id: 1,
            title: "The Matrix".into(),
            release_year: 1999,
            actors: HashSet::from([keanu]),
        }),
        Change::Insert(Movie {
            id: 2,
            title: "Speed".into(),
            release_year: 1994,
            actors: HashSet::new(),
        }),
        Change::Remove(3),
        Change::UpsertDynamic {
            id: 4,
            title: "Point Break".into(),
        },
    ];
    let version = producer.run_cycle(|cycle| record(cycle, &changes))?;
    println!("consumers are on {version:?}");

    // A key built at run time, as a slice of values.
    let version = producer.run_cycle(|cycle| {
        cycle
            .changes()
            .delete_key("Movie", &[KeyValue::Long(4)][..])
    })?;
    println!("consumers are on {version:?}");
    Ok(())
}
