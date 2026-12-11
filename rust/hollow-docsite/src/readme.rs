// SPDX-License-Identifier: Apache-2.0

//! The example of the crate's README (`rust/hollow-native/README.md`) and of
//! the repository's: a producer and a consumer of a directory, with the
//! derive.

use std::error::Error;
use std::path::Path;

use hollow_native::Hollow;
use hollow_native::consumer::{Consumer, FilesystemAnnouncementWatcher, FilesystemRetriever};
use hollow_native::model::{Model, PrimaryKeyIndex};
use hollow_native::producer::{FilesystemAnnouncer, FilesystemPublisher, Producer};
use hollow_native::write;

#[derive(Hollow)]
struct Movie {
    #[hollow(key)]
    id: i64,
    #[hollow(inline)]
    title: String,
    release_year: i32,
}

fn publish_and_read(dir: &Path) -> Result<(), Box<dyn Error>> {
    // A producer publishes each version of the data set to a blob store,
    // here a directory, and announces it.
    let mut producer = Producer::builder(FilesystemPublisher::new(dir))
        .announcer(FilesystemAnnouncer::new(dir))
        .build()?;
    producer.run_cycle(|cycle| {
        let mut writer = cycle.writer();
        writer.add(&Movie {
            id: 1,
            title: "The Matrix".into(),
            release_year: 1999,
        })?;
        writer.add(&Movie {
            id: 2,
            title: "Inception".into(),
            release_year: 2010,
        })?;
        Ok::<(), write::Error>(())
    })?;

    // A consumer loads the announced version, with a typed primary key
    // index attached: every version it loads carries the index built for it.
    let consumer = Consumer::builder(FilesystemRetriever::new(dir))
        .announcement_watcher(FilesystemAnnouncementWatcher::new(dir))
        .build();
    let movies = Model::<Movie>::new()?;
    let by_id = consumer.attach_index(move |state| PrimaryKeyIndex::new(&movies, state));
    consumer.refresh()?;

    // Per request: one consistent version, read in place.
    let bundle = consumer.current();
    if let Some(movie) = bundle.get(&by_id)?.find(2) {
        if let (Some(title), Some(year)) = (movie.title(), movie.release_year()) {
            println!("{title} ({year})"); // Inception (2010)
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::testing::TempDir;

    #[test]
    fn readme() {
        let dir = TempDir::new("readme");
        super::publish_and_read(dir.path()).unwrap();
    }
}
