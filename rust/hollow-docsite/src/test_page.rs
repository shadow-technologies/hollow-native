// SPDX-License-Identifier: Apache-2.0

//! The samples of `docs/rust/testing.md`: states built from values in unit
//! tests, a producer and a consumer in a test, and replaying a delta chain.

use std::error::Error;
use std::path::Path;

use hollow_native::blob::{Blob, BlobKind};
use hollow_native::consumer::{
    BlobRetriever, Consumer, DoubleSnapshotConfig, FilesystemRetriever, LATEST_VERSION,
};
use hollow_native::model::HollowType;
use hollow_native::read::ReadState;
use hollow_native::write::WriteState;

/// A read state holding `values` and what they reference: they are added
/// to a write state, written as a snapshot in memory and read back, through
/// the encoding a consumer reads.
fn read_state_of<T: HollowType>(values: &[T]) -> Result<ReadState, Box<dyn Error>> {
    let mut state = WriteState::new();
    {
        let mut writer = state.writer();
        for value in values {
            writer.add(value)?;
        }
    }
    let mut snapshot = Vec::new();
    state.write_snapshot(&mut snapshot)?;
    Ok(ReadState::read_snapshot(&snapshot[..])?)
}

/// Loads the oldest snapshot in `dir` and follows its deltas to the end of
/// the chain, never loading a second snapshot, and calls `visit` at every
/// version.
fn follow_chain(
    dir: &Path,
    mut visit: impl FnMut(i64, &ReadState) -> Result<(), Box<dyn Error>>,
) -> Result<(), Box<dyn Error>> {
    let mut double_snapshot = DoubleSnapshotConfig::default();
    double_snapshot.allow_double_snapshot = false;
    double_snapshot.max_deltas_before_double_snapshot = usize::MAX;
    let consumer = Consumer::builder(FilesystemRetriever::new(dir))
        .double_snapshot(double_snapshot)
        .build();

    let mut versions = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let name = entry?.file_name();
        if let Some(blob) = name.to_str().and_then(Blob::from_local_name) {
            if blob.kind() == BlobKind::Snapshot {
                versions.push(blob.to_version());
            }
        }
    }
    let mut next = versions.into_iter().min().ok_or("no snapshot")?;
    let retriever = FilesystemRetriever::new(dir);
    loop {
        let bundle = consumer.refresh_to(next)?;
        let version = bundle.version().ok_or("no version")?;
        visit(version, bundle.state())?;
        match retriever.delta(version, LATEST_VERSION)? {
            Some(delta) => next = delta.to_version(),
            None => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use hollow_native::index::UniqueKeyIndex;
    use hollow_native::model::{Model, PrimaryKeyIndex};
    use hollow_native::producer::{
        FilesystemAnnouncer, FilesystemPublisher, InMemoryBlobStager, InMemoryPublisher, Producer,
    };
    use hollow_native::write;

    use super::*;
    use crate::movie::Movie;
    use crate::read_data::count_movies_from;
    use crate::testing::TempDir;

    fn movie(id: i64, title: &str, release_year: i32) -> Movie {
        Movie {
            id,
            title: title.into(),
            release_year,
            actors: HashSet::new(),
        }
    }

    #[test]
    fn counts_movies_from_a_year() -> Result<(), Box<dyn Error>> {
        let state = read_state_of(&[
            movie(1, "The Matrix", 1999),
            movie(2, "Fight Club", 1999),
            movie(3, "Inception", 2010),
        ])?;
        let view = Model::<Movie>::new()?.bind(&state);
        assert_eq!(count_movies_from(&view, 1999), 2);
        Ok(())
    }

    fn publish(producer: &mut Producer, movies: &[Movie]) -> Result<i64, Box<dyn Error>> {
        let version = producer.run_cycle(|cycle| {
            let mut writer = cycle.writer();
            for movie in movies {
                writer.add(movie)?;
            }
            Ok::<(), write::Error>(())
        })?;
        Ok(version.ok_or("nothing announced")?)
    }

    #[test]
    fn index_follows_deltas() -> Result<(), Box<dyn Error>> {
        let store = InMemoryPublisher::new();
        let mut producer = Producer::builder(store.clone())
            .blob_stager(InMemoryBlobStager)
            .build()?;
        let v1 = publish(
            &mut producer,
            &[movie(1, "The Matrix", 1999), movie(3, "Pulp Fiction", 1994)],
        )?;
        let v2 = publish(
            &mut producer,
            &[movie(1, "The Matrix", 1999), movie(5, "Inception", 2010)],
        )?;

        let consumer = Consumer::builder(store).build();
        let movies = Model::<Movie>::new()?;
        let by_id = consumer.attach_index(move |state| PrimaryKeyIndex::new(&movies, state));
        consumer.refresh_to(v1)?;
        assert!(consumer.current().get(&by_id)?.find(3).is_some());

        consumer.refresh_to(v2)?;
        let bundle = consumer.current();
        let index = bundle.get(&by_id)?;
        assert!(
            index.find(3).is_none(),
            "movie 3 was removed, but the index still finds it"
        );
        assert!(
            index.find(5).is_some(),
            "movie 5 was added, but the index does not find it"
        );
        Ok(())
    }

    #[test]
    fn replays_a_chain() -> Result<(), Box<dyn Error>> {
        let dir = TempDir::new("testing-chain");
        let mut producer = Producer::builder(FilesystemPublisher::new(dir.path()))
            .announcer(FilesystemAnnouncer::new(dir.path()))
            .num_states_between_snapshots(10)
            .build()?;
        let mut published = Vec::new();
        for n in 1..=4 {
            let movies: Vec<Movie> = (1..=n).map(|id| movie(id, "Movie", 2000)).collect();
            published.push(publish(&mut producer, &movies)?);
        }
        let mut seen = Vec::new();
        follow_chain(dir.path(), |version, state| {
            let index = UniqueKeyIndex::primary_key(state, "Movie")?;
            assert!(index.find(1).is_some());
            seen.push(version);
            Ok(())
        })?;
        assert_eq!(seen, published);
        Ok(())
    }
}
