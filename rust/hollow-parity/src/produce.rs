// SPDX-License-Identifier: Apache-2.0

//! `produce --scenario FILE --out DIR [--from-cycle I] [--to-cycle J]
//! [--restore-version V] [--incremental true]`: runs cycles `[I, J)` of a
//! scenario and publishes their blobs into `DIR` with Hollow's filesystem
//! layout (`parity/README.md`).
//!
//! The cycles run through `hollow_native::producer::Producer`, configured
//! as the Java and Go drivers configure theirs: a filesystem publisher (and
//! announcer) into `DIR`, the scenario's versions from a version minter, a
//! snapshot for every state (`withNumStatesBetweenSnapshots(0)`), the
//! integrity check (off when `HOLLOW_NO_INTEGRITY` is set, as for the Go
//! driver), and the scenario's shard settings. `--restore-version` restores
//! through [`Producer::restore`] from `DIR`, as an application restores
//! from its blob store. Adding a scenario's records is the business of
//! [`crate::ingest`]; `--incremental true` is [`crate::incremental`]'s.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use hollow_native::consumer::FilesystemRetriever;
use hollow_native::producer::{
    FilesystemAnnouncer, FilesystemBlobStager, FilesystemPublisher, Producer, ProducerBuilder,
};
use hollow_native::schema::{self, Schema};
use hollow_native::write::{self, WriteState};

use crate::args::Args;
use crate::ingest::{Ingest, Scratch};
use crate::scenario::{Cycle, Scenario};

pub(crate) fn run(args: &Args) -> Result<(), Box<dyn Error>> {
    args.allow_only(&[
        "scenario",
        "out",
        "from-cycle",
        "to-cycle",
        "restore-version",
        "incremental",
    ])?;
    let scenario = Scenario::load(Path::new(args.require("scenario")?))?;
    let out = Path::new(args.require("out")?);
    let cycles = scenario.cycles.len() as i64;
    let from = args.int("from-cycle", 0)?;
    let to = args.int("to-cycle", cycles)?;
    if from < 0 || to > cycles || from > to {
        return Err(format!("cycles [{from}, {to}) out of range for {cycles} cycles").into());
    }
    let (from, to) = (from as usize, to as usize);
    // A producer has one data model: the one in effect at its first cycle.
    if let Some(i) = scenario.first_schema_change_in(from, to) {
        return Err(format!(
            "cycles {from}..{to} span a data model change at cycle {i}; produce them separately"
        )
        .into());
    }
    let restore = args
        .get("restore-version")
        .map(|v| {
            v.parse::<i64>()
                .map_err(|_| format!("--restore-version: not an integer: {v}"))
        })
        .transpose()?;
    let schemas =
        schema::parse_all(scenario.schema_at(from)).map_err(|e| format!("parse schema: {e}"))?;
    fs::create_dir_all(out)?;
    let staging = staging_dir(out);
    let builder = producer_builder(&scenario, out, &staging, from);
    let result = if args.get("incremental") == Some("true") {
        crate::incremental::run(builder, &scenario, &schemas, out, restore, from, to)
    } else {
        produce(builder, &scenario, &schemas, out, restore, from, to)
    };
    let _ = fs::remove_dir_all(&staging);
    result
}

/// Runs cycles `[from, to)` through a producer.
fn produce(
    builder: ProducerBuilder,
    scenario: &Scenario,
    schemas: &[Schema],
    out: &Path,
    restore: Option<i64>,
    from: usize,
    to: usize,
) -> Result<(), Box<dyn Error>> {
    let mut producer = builder.build()?;
    register(producer.write_state(), scenario, schemas)?;
    producer.initialize_data_model(schemas)?;
    if let Some(version) = restore {
        producer
            .restore(version, &FilesystemRetriever::new(out))
            .map_err(|e| format!("restore {version}: {e}"))?;
    }
    // After the restore: restoring replaces the write state.
    let ingest = Ingest::new(producer.write_state(), schemas)?;
    for cycle in &scenario.cycles[from..to] {
        producer
            .run_cycle(|c| populate(c.state(), &ingest, cycle).map_err(|e| e.to_string()))
            .map_err(|e| format!("cycle {}: {e}", cycle.version))?;
    }
    Ok(())
}

/// A directory to stage blobs in, next to `out` so that publishing links
/// them rather than copying them.
pub(crate) fn staging_dir(out: &Path) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let name = out
        .file_name()
        .map_or_else(|| "out".into(), |n| n.to_string_lossy().into_owned());
    out.with_file_name(format!(
        ".{name}.staging-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

/// A producer that publishes into `out` and mints the scenario's versions
/// from cycle `first` on, as the Java driver's producer does.
pub(crate) fn producer_builder(
    scenario: &Scenario,
    out: &Path,
    staging: &Path,
    first: usize,
) -> ProducerBuilder {
    let versions: Vec<i64> = scenario.cycles[first..].iter().map(|c| c.version).collect();
    let next = AtomicUsize::new(0);
    let minter = move || {
        let i = next.fetch_add(1, Ordering::Relaxed);
        versions.get(i).copied().unwrap_or(i64::MAX)
    };
    let mut builder = Producer::builder(FilesystemPublisher::new(out))
        .announcer(FilesystemAnnouncer::new(out))
        .blob_stager(FilesystemBlobStager::new(staging))
        .num_states_between_snapshots(0)
        .integrity_check(std::env::var_os("HOLLOW_NO_INTEGRITY").is_none())
        .version_minter(minter);
    if let Some(target) = scenario.target_max_type_shard_size {
        builder = builder.target_max_type_shard_size(target);
    }
    if scenario.type_resharding {
        builder = builder.type_resharding(true);
    }
    builder
}

/// Registers the data model, pinning the shard counts the scenario fixes.
pub(crate) fn register(
    state: &WriteState,
    scenario: &Scenario,
    schemas: &[Schema],
) -> Result<(), write::Error> {
    for s in schemas {
        if let Some(&shards) = scenario.num_shards.get(s.name()) {
            state.add_type_with_shards(s.clone(), shards)?;
        }
    }
    for s in schemas {
        state.add_type(s.clone())?;
    }
    Ok(())
}

/// Adds every record of a cycle.
pub(crate) fn populate(
    state: &WriteState,
    ingest: &Ingest,
    cycle: &Cycle,
) -> Result<(), Box<dyn Error>> {
    let mut writer = state.writer();
    let mut scratch = Scratch::default();
    for record in cycle.records()? {
        let record = record?;
        ingest
            .add_record(&mut writer, &mut scratch, &record.type_name, &record.data)
            .map_err(|e| format!("add {}: {e}", record.type_name))?;
    }
    Ok(())
}
