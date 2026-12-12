// SPDX-License-Identifier: Apache-2.0

//! The samples of `docs/rust/consume.md`: configuring a consumer, listeners
//! and metrics, consistent reads, held versions and filters.

use std::error::Error;
use std::io::Write;
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use hollow_native::consumer::{
    self, Attachment, Bundle, CancelToken, Consumer, DoubleSnapshotConfig,
    FilesystemAnnouncementWatcher, FilesystemRetriever, Metrics, MetricsCollector, RefreshListener,
    RefreshTarget,
};
use hollow_native::model::View;
use hollow_native::read::{ReadOptions, ReadState, TypeFilter};

use crate::movie::Movie;

/// Logs failed refreshes and failed announcement checks to `out`.
struct RefreshLog<W> {
    out: Mutex<W>,
}

impl<W: Write + Send> RefreshListener for RefreshLog<W> {
    fn refresh_failed(
        &self,
        before: Option<i64>,
        after: Option<i64>,
        requested: i64,
        error: &consumer::Error,
    ) {
        let mut out = self.out.lock().unwrap();
        let _ = writeln!(
            out,
            "hollow: refresh from {before:?} to {requested} failed at {after:?}: {error}"
        );
    }

    fn watch_failed(&self, error: &consumer::Error) {
        let mut out = self.out.lock().unwrap();
        let _ = writeln!(out, "hollow: the announcement cannot be read: {error}");
    }
}

/// Keeps the consumer's latest metrics for a metrics endpoint to read.
#[derive(Clone, Default)]
struct ConsumerMetrics {
    latest: Arc<Mutex<Metrics>>,
}

impl MetricsCollector for ConsumerMetrics {
    fn collect(&self, metrics: &Metrics) {
        *self.latest.lock().unwrap() = metrics.clone();
    }
}

fn new_configured_consumer(
    publish_dir: &Path,
    log: impl Write + Send + 'static,
    metrics: ConsumerMetrics,
) -> Consumer {
    let mut double_snapshot = DoubleSnapshotConfig::default();
    double_snapshot.max_deltas_before_double_snapshot = 32;
    Consumer::builder(FilesystemRetriever::new(publish_dir))
        .announcement_watcher(FilesystemAnnouncementWatcher::new(publish_dir))
        .listener(RefreshLog {
            out: Mutex::new(log),
        })
        .metrics_collector(metrics)
        .double_snapshot(double_snapshot)
        .read_options(ReadOptions::new().max_threads(4))
        .build()
}

/// Refreshes to the announced version, giving up after `timeout`: the
/// consumer then stays on the version it had.
fn refresh_within(consumer: &Consumer, timeout: Duration) -> Result<Arc<Bundle>, consumer::Error> {
    let cancel = CancelToken::new();
    let (done, finished) = mpsc::channel::<()>();
    thread::scope(|scope| {
        let cancel = &cancel;
        scope.spawn(move || {
            if finished.recv_timeout(timeout) == Err(RecvTimeoutError::Timeout) {
                cancel.cancel();
            }
        });
        let result = consumer.refresh_with(RefreshTarget::Announced, cancel);
        drop(done); // the refresh ended: the timer stops
        result
    })
}

fn handle_request(
    out: &mut impl Write,
    consumer: &Consumer,
    movies: &Attachment<View<Movie>>,
) -> Result<(), Box<dyn Error>> {
    let bundle = consumer.current(); // one version for the whole request
    let view = bundle.get(movies)?;
    writeln!(out, "{} movies:", view.len())?;
    for movie in view.all() {
        if let Some(title) = movie.title() {
            writeln!(out, "- {title}")?;
        }
    }
    Ok(())
}

fn print_changes(
    out: &mut impl Write,
    older: &Bundle,
    newer: &Bundle,
) -> Result<(), Box<dyn Error>> {
    let changes = newer
        .state()
        .changes_since(older.state())
        .ok_or("the versions are not on one delta chain")?;
    for (type_name, changes) in changes.iter() {
        let (removed, added) = (changes.removed().len(), changes.added().len());
        writeln!(out, "{type_name}: {removed} removed, {added} added")?;
    }
    Ok(())
}

fn new_movies_only_consumer(publish_dir: &Path) -> Consumer {
    let filter = TypeFilter::new().exclude_field_recursive("Movie", "actors");
    Consumer::builder(FilesystemRetriever::new(publish_dir))
        .read_options(ReadOptions::new().filter(filter))
        .build()
}

fn print_schemas(out: &mut impl Write, state: &ReadState) -> Result<(), Box<dyn Error>> {
    for type_state in state.types() {
        writeln!(out, "{}", type_state.schema())?;
    }
    Ok(())
}

fn print_actor_count(out: &mut impl Write, view: &View<Movie>, id: i64) -> std::io::Result<()> {
    for movie in view.all().filter(|movie| movie.id() == Some(id)) {
        let actors = movie.actors();
        let (set, count) = (actors.is_some(), actors.map_or(0, |a| a.len()));
        writeln!(out, "movie {id}: actors set {set}, {count} actors")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use hollow_native::model::Model;
    use hollow_native::producer::{FilesystemAnnouncer, FilesystemPublisher, Producer};
    use hollow_native::write;

    use super::*;
    use crate::movie::Actor;
    use crate::testing::{TempDir, check_output};

    fn movie(id: i64, title: &str, year: i32, actors: &[(i64, &str)]) -> Movie {
        Movie {
            id,
            title: title.into(),
            release_year: year,
            actors: actors
                .iter()
                .map(|&(actor_id, name)| Actor {
                    actor_id,
                    actor_name: name.into(),
                })
                .collect::<HashSet<_>>(),
        }
    }

    fn publish(producer: &mut Producer, movies: &[Movie]) {
        producer
            .run_cycle(|cycle| {
                let mut writer = cycle.writer();
                for m in movies {
                    writer.add(m)?;
                }
                Ok::<(), write::Error>(())
            })
            .unwrap();
    }

    #[test]
    fn consume() {
        let dir = TempDir::new("consume");
        let mut producer = Producer::builder(FilesystemPublisher::new(dir.path()))
            .announcer(FilesystemAnnouncer::new(dir.path()))
            .build()
            .unwrap();
        publish(
            &mut producer,
            &[
                movie(1, "The Matrix", 1999, &[]),
                movie(2, "Beasts of No Nation", 2015, &[]),
                movie(3, "Pulp Fiction", 1994, &[]),
            ],
        );

        let metrics = ConsumerMetrics::default();
        let consumer = new_configured_consumer(dir.path(), Vec::new(), metrics.clone());
        let movies = consumer.attach(Model::<Movie>::new().unwrap());
        refresh_within(&consumer, Duration::from_secs(60)).unwrap();
        let older = consumer.current();

        publish(
            &mut producer,
            &[
                movie(1, "The Matrix", 1999, &[]),
                movie(2, "Beasts of No Nation", 2015, &[]),
                movie(4, "Goodfellas", 1990, &[]),
                movie(5, "Inception", 2010, &[]),
            ],
        );
        refresh_within(&consumer, Duration::from_secs(60)).unwrap();
        let newer = consumer.current();

        let mut out = Vec::new();
        handle_request(&mut out, &consumer, &movies).unwrap();
        writeln!(out, "---").unwrap();
        print_changes(&mut out, &older, &newer).unwrap();
        assert_eq!(metrics.latest.lock().unwrap().refreshes_succeeded, 2);

        // Filtering: a consumer that keeps only Movie.
        publish(
            &mut producer,
            &[movie(
                6,
                "Event Horizon",
                1997,
                &[(102, "Laurence Fishburne"), (105, "Sam Neill")],
            )],
        );
        let filtered = new_movies_only_consumer(dir.path());
        let view = filtered.attach(Model::<Movie>::new().unwrap());
        filtered.refresh().unwrap();
        writeln!(out, "---").unwrap();
        print_schemas(&mut out, filtered.current().state()).unwrap();
        writeln!(out, "---").unwrap();
        print_actor_count(&mut out, filtered.current().get(&view).unwrap(), 6).unwrap();
        check_output("consume", &String::from_utf8(out).unwrap());
    }

    /// A refresh that cannot finish in time is cancelled, and the consumer
    /// stays where it was.
    #[test]
    fn cancelled() {
        let dir = TempDir::new("consume-cancel");
        let consumer = new_configured_consumer(dir.path(), Vec::new(), ConsumerMetrics::default());
        let result = refresh_within(&consumer, Duration::ZERO);
        assert!(
            matches!(result, Err(consumer::Error::Cancelled) | Ok(_)),
            "{result:?}"
        );
        assert_eq!(consumer.current().version(), None);
    }
}
