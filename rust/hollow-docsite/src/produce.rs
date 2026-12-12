// SPDX-License-Identifier: Apache-2.0

//! The samples of `docs/rust/produce.md`: configuring and running a
//! producer, listeners, metrics, rolling back and compaction.

use std::error::Error;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};

use hollow_native::producer::{
    self, FilesystemAnnouncer, FilesystemBlobStager, FilesystemPublisher, Listener, Metrics,
    MetricsCollector, ProducedState, Producer, Status,
};
use hollow_native::write::CompactionConfig;

use crate::movie::Movie;

/// Logs every cycle to `out` (standard error, say).
struct CycleLog<W> {
    out: Mutex<W>,
}

impl<W: Write + Send> Listener for CycleLog<W> {
    fn new_delta_chain(&self, version: i64) {
        let mut out = self.out.lock().unwrap();
        let _ = writeln!(out, "hollow: version {version} starts a new delta chain");
    }

    fn cycle_completed(&self, status: &Status<'_>, _: Option<&ProducedState<'_>>) {
        let (version, elapsed) = (status.version, status.elapsed);
        let mut out = self.out.lock().unwrap();
        let _ = match status.error {
            None => writeln!(out, "hollow: cycle {version} done in {elapsed:?}"),
            Some(err) => writeln!(out, "hollow: cycle {version} failed: {err}"),
        };
    }
}

/// Keeps the producer's latest metrics for a metrics endpoint to read.
#[derive(Clone, Default)]
struct ProducerMetrics {
    latest: Arc<Mutex<Metrics>>,
}

impl MetricsCollector for ProducerMetrics {
    fn collect(&self, metrics: &Metrics) {
        *self.latest.lock().unwrap() = metrics.clone();
    }
}

fn new_configured_producer(
    publish_dir: &Path,
    staging_dir: &Path,
    log: impl Write + Send + 'static,
    metrics: ProducerMetrics,
) -> Result<Producer, producer::Error> {
    Producer::builder(FilesystemPublisher::new(publish_dir))
        .announcer(FilesystemAnnouncer::new(publish_dir))
        .listener(CycleLog {
            out: Mutex::new(log),
        })
        .metrics_collector(metrics)
        .blob_stager(FilesystemBlobStager::new(staging_dir))
        .num_states_between_snapshots(4)
        .target_max_type_shard_size(16 << 20)
        .build()
}

fn run_or_report(producer: &mut Producer, movies: &[Movie]) -> Result<(), Box<dyn Error>> {
    let result = producer.run_cycle(|cycle| {
        let mut writer = cycle.writer();
        for movie in movies {
            writer.add(movie)?;
        }
        if movies.is_empty() {
            return Err("the source of truth returned no movies".into());
        }
        Ok::<(), Box<dyn Error + Send + Sync>>(())
    });
    match result {
        Ok(version) => println!("consumers are on {version:?}"),
        // The producer is back on the last announced state; the next cycle
        // publishes a delta from it.
        Err(producer::Error::Populate(err)) => eprintln!("the cycle was abandoned: {err}"),
        Err(err) => return Err(err.into()),
    }
    Ok(())
}

fn compact(producer: &mut Producer) -> Result<bool, producer::Error> {
    let config = CompactionConfig::new(0, 10);
    let version = producer.run_compaction_cycle(&config)?;
    Ok(version.is_some()) // None: no type needed compaction, and no cycle ran
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::testing::TempDir;

    fn movies(ids: std::ops::Range<i64>) -> Vec<Movie> {
        ids.map(|id| Movie {
            id,
            title: format!("Movie {id}"),
            release_year: 2000,
            actors: HashSet::new(),
        })
        .collect()
    }

    #[test]
    fn configured_producer() {
        let dir = TempDir::new("produce");
        let staging = TempDir::new("produce-staging");
        let metrics = ProducerMetrics::default();
        let mut producer =
            new_configured_producer(dir.path(), staging.path(), Vec::new(), metrics.clone())
                .unwrap();
        run_or_report(&mut producer, &movies(1..100)).unwrap();
        let announced = producer.version();
        run_or_report(&mut producer, &[]).unwrap();
        assert_eq!(
            producer.version(),
            announced,
            "a failed cycle announces nothing"
        );
        run_or_report(&mut producer, &movies(50..100)).unwrap();

        let latest = metrics.latest.lock().unwrap().clone();
        assert_eq!(
            (
                latest.cycles_completed,
                latest.cycles_succeeded,
                latest.cycles_failed
            ),
            (3, 2, 1)
        );
        assert_eq!(latest.last_announced_version, producer.version());

        // The first half of the movies were removed: compaction moves the
        // others into the holes they left.
        assert!(compact(&mut producer).unwrap());
        assert!(!compact(&mut producer).unwrap());
    }

    /// A log the test reads back.
    #[derive(Clone, Default)]
    struct SharedLog(Arc<Mutex<Vec<u8>>>);

    impl Write for SharedLog {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(buf)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn cycle_log() {
        let dir = TempDir::new("produce-log");
        let staging = TempDir::new("produce-log-staging");
        let log = SharedLog::default();
        let mut producer = new_configured_producer(
            dir.path(),
            staging.path(),
            log.clone(),
            ProducerMetrics::default(),
        )
        .unwrap();
        run_or_report(&mut producer, &movies(1..3)).unwrap();
        run_or_report(&mut producer, &[]).unwrap();
        let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        assert!(lines[0].ends_with("starts a new delta chain"), "{text}");
        assert!(lines[1].contains(" done in "), "{text}");
        assert!(lines[2].contains(" failed: "), "{text}");
    }
}
