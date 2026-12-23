// SPDX-License-Identifier: Apache-2.0

//! Running a cycle and a restore: the stages of Java's
//! `AbstractHollowProducer.runCycle` and `restore`, and the listeners and
//! validators they report to.

use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::panic::{self, AssertUnwindSafe};
use std::thread;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use super::cycle::{Config, ProducerInner};
use super::validation::{ValidationResult, ValidationStatus, Validator};
use super::{
    BlobStatus, Error, Listener, ListenerId, ProducedState, RestoreStatus, StagedBlob, Status,
};
use crate::blob::{Blob, Compressor, header_tags};
use crate::consumer::plan::{Planner, destination};
use crate::consumer::{self, BlobRetriever, CancelToken};
use crate::read::{self, ReadState};
use crate::schema::{self, Schema};
use crate::write::{self, WriteState};

/// A registered listener or validator.
enum Entry {
    Listener(Box<dyn Listener>),
    Validator(Box<dyn Validator>),
}

/// The listeners and validators of a producer, in registration order.
#[derive(Default)]
pub(super) struct Listeners {
    entries: Vec<(ListenerId, Entry)>,
    next_id: u64,
}

impl Listeners {
    fn push(&mut self, entry: Entry) -> ListenerId {
        let id = ListenerId(self.next_id);
        self.next_id += 1;
        self.entries.push((id, entry));
        id
    }

    pub(super) fn add_listener(&mut self, listener: Box<dyn Listener>) -> ListenerId {
        self.push(Entry::Listener(listener))
    }

    pub(super) fn add_validator(&mut self, validator: Box<dyn Validator>) -> ListenerId {
        self.push(Entry::Validator(validator))
    }

    pub(super) fn remove(&mut self, id: ListenerId) -> bool {
        let before = self.entries.len();
        self.entries.retain(|(i, _)| *i != id);
        self.entries.len() != before
    }

    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    /// Tells every listener, and every validator that is also one, in
    /// registration order.
    pub(super) fn each(&self, mut tell: impl FnMut(&dyn Listener)) {
        for (_, entry) in &self.entries {
            match entry {
                Entry::Listener(l) => tell(&**l),
                Entry::Validator(v) => {
                    if let Some(l) = v.listener() {
                        tell(l);
                    }
                }
            }
        }
    }

    fn validators(&self) -> impl Iterator<Item = &dyn Validator> {
        self.entries.iter().filter_map(|(_, entry)| match entry {
            Entry::Validator(v) => Some(&**v),
            Entry::Listener(_) => None,
        })
    }
}

/// What a cycle's populate stage is given.
pub(super) struct PopulateArgs<'a> {
    pub(super) state: &'a mut WriteState,
    pub(super) version: i64,
    pub(super) prior: Option<(i64, &'a ReadState)>,
    pub(super) listeners: &'a Listeners,
}

/// The populate stage of a cycle: adds the new state to the write state.
pub(super) type Populate<'f> = dyn FnMut(PopulateArgs<'_>) -> Result<(), Error> + 'f;

/// The blobs a cycle staged, and those it handed to the publisher, in order.
#[derive(Default)]
struct Artifacts {
    snapshot: Option<Box<dyn StagedBlob>>,
    delta: Option<Box<dyn StagedBlob>>,
    reverse_delta: Option<Box<dyn StagedBlob>>,
    header: Option<Box<dyn StagedBlob>>,
    published: Vec<Blob>,
}

impl ProducerInner {
    /// Runs a cycle (Java's `runCycle`) and returns the version announced
    /// after it.
    pub(super) fn run_cycle(&mut self, populate: &mut Populate<'_>) -> Result<Option<i64>, Error> {
        let version = self.config.minter.mint();
        if self.current.is_none() {
            self.listeners.each(|l| l.new_delta_chain(version));
        }
        self.listeners.each(|l| l.cycle_started(version));
        let start = Instant::now();
        self.metrics_pending = true;
        let result = self.cycle(version, populate);
        // The producer's own state, the metrics included, is complete before
        // a listener hears of it: a listener's panic loses nothing. An
        // announcement recorded the cycle already.
        self.update_metrics(result.as_ref().ok().copied());
        let status = Status {
            version,
            elapsed: start.elapsed(),
            error: result.as_ref().err(),
        };
        let produced = self.current.as_ref().map(|(v, state)| ProducedState {
            version: *v,
            state,
            previous: None,
        });
        self.listeners
            .each(|l| l.cycle_completed(&status, produced.as_ref()));
        if let Some(collector) = &self.config.collector {
            collector.collect(&self.metrics);
        }
        result.map(|_| self.current.as_ref().map(|&(v, _)| v))
    }

    /// Records the running cycle's outcome in the metrics, once: `None` for
    /// a failed cycle, whether it published a state otherwise.
    fn update_metrics(&mut self, outcome: Option<bool>) {
        if !std::mem::replace(&mut self.metrics_pending, false) {
            return;
        }
        let metrics = &mut self.metrics;
        metrics.cycles_completed += 1;
        match outcome {
            None => metrics.cycles_failed += 1,
            Some(published) => {
                metrics.cycles_succeeded += 1;
                metrics.last_cycle_success = Some(SystemTime::now());
                if published {
                    metrics.last_announced_version = self.current.as_ref().map(|&(v, _)| v);
                }
                metrics.total_populated_ordinals = self.current.as_ref().map_or(0, |(_, s)| {
                    s.types()
                        .iter()
                        .map(|t| t.populated_ordinals().len() as u64)
                        .sum()
                });
            }
        }
    }

    /// The stages of a cycle; returns whether it published a state. Any
    /// error rolls the write state back.
    fn cycle(&mut self, version: i64, populate: &mut Populate<'_>) -> Result<bool, Error> {
        if self.in_cycle || self.state.has_unwritten_records() {
            // A cycle starts from a clean slate: discard what a cycle a
            // panic interrupted added, or what was added through
            // `write_state()` since the last cycle ended.
            self.state.reset_to_last_prepare_for_next_cycle();
        }
        self.in_cycle = true;
        self.state.prepare_for_next_cycle();
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        self.state
            .set_header_tag(header_tags::CYCLE_START, millis.to_string());
        let result = self.stages(version, populate);
        if result.is_err() {
            self.state.reset_to_last_prepare_for_next_cycle();
        }
        self.in_cycle = false;
        result
    }

    fn stages(&mut self, version: i64, populate: &mut Populate<'_>) -> Result<bool, Error> {
        self.populate(version, populate)?;
        if !self.state.has_changed_since_last_cycle() {
            self.state.reset_to_last_prepare_for_next_cycle();
            self.listeners.each(|l| l.no_delta(version));
            return Ok(false);
        }
        let schema_changed = self
            .current
            .as_ref()
            .is_some_and(|(_, s)| !same_schemas(&self.state.schemas(), s));
        self.update_header_tags(version, schema_changed);
        // A delta cannot introduce a type or field to an existing reader.
        let snapshot_due =
            self.current.is_none() || schema_changed || self.states_until_snapshot == 0;

        // From the first blob published until the announcement, a failure,
        // or a listener's panic, withdraws what the cycle published.
        let mut art = Artifacts::default();
        let checked = panic::catch_unwind(AssertUnwindSafe(|| {
            self.publish_check_validate(version, &mut art, schema_changed, snapshot_due)
        }));
        let (pending, continues) = match checked {
            Ok(Ok(checked)) => checked,
            Ok(Err(err)) => return Err(self.withdraw(&art, err)),
            Err(panic) => {
                self.withdraw_published(&art);
                panic::resume_unwind(panic);
            }
        };
        let Some(announcer) = &self.config.announcer else {
            self.commit(version, pending, snapshot_due);
            return Ok(true);
        };
        // The announcement. A failed one keeps the blobs: consumers may
        // have been told of them; the producer stays on its last version.
        let start = Instant::now();
        let result = announcer
            .announce(version, &self.state.header_tags())
            .map_err(|source| Error::Announce { version, source });
        let elapsed = start.elapsed();
        if let Err(err) = result {
            let status = Status {
                version,
                elapsed,
                error: Some(&err),
            };
            // As for a success: the metrics first (the write state is
            // rolled back by the caller, which touches no metric).
            self.update_metrics(None);
            self.listeners
                .each(|l| l.announcement_completed(&status, None));
            return Err(err);
        }
        let status = Status {
            version,
            elapsed,
            error: None,
        };
        // Announced: the producer is on the new version, its cycle is over
        // and its metrics updated, before any listener hears of it, so that
        // a listener's panic cannot leave it behind what consumers were
        // told.
        let previous = self.commit(version, pending, snapshot_due);
        self.in_cycle = false;
        self.update_metrics(Some(true));
        let Some((_, state)) = &self.current else {
            unreachable!("the state was just set")
        };
        let produced = ProducedState {
            version,
            state,
            previous: previous
                .as_ref()
                .filter(|_| continues)
                .map(|(v, s)| (*v, s)),
        };
        self.listeners
            .each(|l| l.announcement_completed(&status, Some(&produced)));
        Ok(true)
    }

    /// Advance the snapshot schedule only when the new state becomes
    /// current. A rejected cycle may already have published a snapshot.
    fn commit(
        &mut self,
        version: i64,
        pending: ReadState,
        snapshot_due: bool,
    ) -> Option<(i64, ReadState)> {
        self.states_until_snapshot = if snapshot_due {
            self.config.num_states_between_snapshots
        } else {
            self.states_until_snapshot - 1
        };
        self.current.replace((version, pending))
    }

    /// Publishes the cycle's blobs, checks and validates the new state, and
    /// starts the announcement; returns the new state, and whether it was
    /// derived from the previous one.
    fn publish_check_validate(
        &mut self,
        version: i64,
        art: &mut Artifacts,
        schema_changed: bool,
        snapshot_due: bool,
    ) -> Result<(ReadState, bool), Error> {
        self.publish(version, art, snapshot_due)?;
        let (pending, continues) = if self.config.integrity_check {
            self.check_integrity(version, art, schema_changed)?
        } else {
            self.read_without_check(art, schema_changed)?
        };
        let previous = self
            .current
            .as_ref()
            .filter(|_| continues)
            .map(|(v, s)| (*v, s));
        let produced = ProducedState {
            version,
            state: &pending,
            previous,
        };
        validate(&self.config, &self.listeners, &produced)?;
        if self.config.announcer.is_some() {
            self.listeners.each(|l| l.announcement_started(version));
        }
        Ok((pending, continues))
    }

    fn populate(&mut self, version: i64, populate: &mut Populate<'_>) -> Result<(), Error> {
        self.listeners.each(|l| l.populate_started(version));
        let start = Instant::now();
        let result = populate(PopulateArgs {
            state: &mut self.state,
            version,
            prior: self.current.as_ref().map(|(v, s)| (*v, s)),
            listeners: &self.listeners,
        });
        let status = Status {
            version,
            elapsed: start.elapsed(),
            error: result.as_ref().err(),
        };
        self.listeners.each(|l| l.populate_completed(&status));
        result
    }

    /// The tags Java's producer writes for a cycle that publishes
    /// (`AbstractHollowProducer.updateHeaderTags`).
    fn update_header_tags(&self, version: i64, schema_changed: bool) {
        let state = &self.state;
        state.set_header_tag(
            header_tags::SCHEMA_HASH,
            schema::schema_hash(&state.schemas()).to_string(),
        );
        if schema_changed {
            state.set_header_tag(header_tags::SCHEMA_CHANGE, "true");
        } else {
            state.remove_header_tag(header_tags::SCHEMA_CHANGE);
        }
        state.set_header_tag(header_tags::TO_VERSION, version.to_string());
        state.remove_header_tag(header_tags::TYPE_RESHARDING_INVOKED);
        let counter: i64 = self
            .current
            .as_ref()
            .and_then(|(_, s)| {
                s.header_tags()
                    .get(header_tags::DELTA_CHAIN_COUNTER)?
                    .parse()
                    .ok()
            })
            .unwrap_or(0);
        state.set_header_tag(header_tags::DELTA_CHAIN_COUNTER, (counter + 1).to_string());
        state.set_header_tag(header_tags::PARTITIONED_ORDINAL_MAP, "false");
    }

    /// Withdraws the blobs a failed cycle published, newest first, where
    /// the publisher can; returns the cycle's error.
    fn withdraw(&self, art: &Artifacts, err: Error) -> Error {
        self.withdraw_published(art);
        err
    }

    /// Withdraws the blobs a failed cycle published, newest first, where
    /// the publisher can.
    fn withdraw_published(&self, art: &Artifacts) {
        for blob in art.published.iter().rev() {
            // A blob that cannot be withdrawn stays; the others are still
            // withdrawn, and the cycle fails with its own error.
            let _ = self.config.publisher.withdraw(blob);
        }
    }

    /// Stages and publishes the cycle's blobs, in Java's order
    /// (`AbstractHollowProducer.publish`): the snapshot is staged when it
    /// is due or the integrity check will read it; the header is published,
    /// then the delta and reverse delta, then the snapshot when it is due.
    fn publish(
        &mut self,
        version: i64,
        art: &mut Artifacts,
        snapshot_due: bool,
    ) -> Result<(), Error> {
        self.listeners.each(|l| l.publish_started(version));
        let start = Instant::now();
        let result = self.publish_blobs(version, art, snapshot_due);
        let status = Status {
            version,
            elapsed: start.elapsed(),
            error: result.as_ref().err(),
        };
        self.listeners.each(|l| l.publish_completed(&status));
        result
    }

    fn publish_blobs(
        &mut self,
        version: i64,
        art: &mut Artifacts,
        snapshot_due: bool,
    ) -> Result<(), Error> {
        let Self {
            state,
            config,
            listeners,
            current,
            ..
        } = self;
        if snapshot_due || config.integrity_check {
            art.snapshot = Some(stage(config, listeners, Blob::Snapshot { version }, |w| {
                state.write_snapshot(w)
            })?);
        }
        let header = stage_blob(config, Blob::Header { version }, |w| state.write_header(w))?;
        art.published.push(header.blob());
        config
            .publisher
            .publish(&*header)
            .map_err(|source| Error::Publish {
                blob: header.blob(),
                source,
            })?;
        art.header = Some(header);
        let Some((from, _)) = current else {
            return publish_blob(config, listeners, art, Artifact::Snapshot);
        };
        let from = *from;
        art.delta = Some(stage(
            config,
            listeners,
            Blob::Delta { from, to: version },
            |w| state.write_delta(w),
        )?);
        art.reverse_delta = Some(stage(
            config,
            listeners,
            Blob::ReverseDelta {
                from: version,
                to: from,
            },
            |w| state.write_reverse_delta(w),
        )?);
        publish_blob(config, listeners, art, Artifact::Delta)?;
        publish_blob(config, listeners, art, Artifact::ReverseDelta)?;
        if snapshot_due {
            publish_blob(config, listeners, art, Artifact::Snapshot)?;
        }
        Ok(())
    }

    /// The integrity check (Java's `checkIntegrity`): reads the staged
    /// snapshot back and, continuing a delta chain, checks by checksum that
    /// the delta leads from the previous state to it and the reverse delta
    /// back. Returns the new state, and whether it was derived from the
    /// previous one by the delta.
    fn check_integrity(
        &self,
        version: i64,
        art: &Artifacts,
        schema_changed: bool,
    ) -> Result<(ReadState, bool), Error> {
        self.listeners.each(|l| l.integrity_check_started(version));
        let start = Instant::now();
        let result = self.integrity(art, schema_changed);
        let status = Status {
            version,
            elapsed: start.elapsed(),
            error: result.as_ref().err(),
        };
        let produced = result
            .as_ref()
            .ok()
            .map(|(state, continues)| ProducedState {
                version,
                state,
                previous: self
                    .current
                    .as_ref()
                    .filter(|_| *continues)
                    .map(|(v, s)| (*v, s)),
            });
        self.listeners
            .each(|l| l.integrity_check_completed(&status, produced.as_ref()));
        result
    }

    fn integrity(&self, art: &Artifacts, schema_changed: bool) -> Result<(ReadState, bool), Error> {
        let compressor = self.config.compressor.as_deref();
        let snapshot = staged(&art.snapshot)?;
        let pending = read_back(snapshot, compressor, |r| ReadState::read_snapshot(r))?;
        let Some((_, current)) = &self.current else {
            return Ok((pending, false));
        };
        // The standalone checksum skips incompatible types. Java's producer
        // rejects unequal collection schemas before applying either delta,
        // even for an empty collection. Objects can gain or lose fields.
        for old in current.types() {
            let Some(new) = pending.type_state(old.name()) else {
                continue;
            };
            if !matches!(
                (old.schema(), new.schema()),
                (Schema::Object(_), Schema::Object(_))
            ) && old.schema() != new.schema()
            {
                return Err(Error::IncompatibleCollection {
                    type_name: old.name().to_owned(),
                });
            }
        }
        let (delta, reverse) = (staged(&art.delta)?, staged(&art.reverse_delta)?);
        // Read states are immutable: the two halves share nothing they
        // change, and run in parallel.
        let (forward, backward) = thread::scope(|s| {
            let backward = s.spawn(|| {
                let expected = current.checksum_with_common_schemas(&pending);
                let state = read_back(reverse, compressor, |r| pending.apply_delta(r))?;
                Ok::<_, Error>((state.checksum_with_common_schemas(current), expected))
            });
            let forward = (|| {
                let expected = pending.checksum_with_common_schemas(current);
                let state = read_back(delta, compressor, |r| current.apply_delta(r))?;
                Ok::<_, Error>((
                    state.checksum_with_common_schemas(&pending),
                    expected,
                    state,
                ))
            })();
            let backward = backward
                .join()
                .unwrap_or_else(|panic| panic::resume_unwind(panic));
            (forward, backward)
        });
        let (applied, expected, forward_state) = forward?;
        if applied != expected {
            return Err(Error::IntegrityCheck {
                blob: delta.blob(),
                applied,
                expected,
            });
        }
        let (applied, expected) = backward?;
        if applied != expected {
            return Err(Error::IntegrityCheck {
                blob: reverse.blob(),
                applied,
                expected,
            });
        }
        if schema_changed {
            // The previous state lacks the new data model: keep the
            // snapshot's state.
            Ok((pending, true))
        } else {
            Ok((forward_state, true))
        }
    }

    /// The new state without the integrity check (Java's
    /// `noIntegrityCheck`): the snapshot read back at the start of a delta
    /// chain or on a schema change, the delta applied to the previous state
    /// otherwise.
    fn read_without_check(
        &self,
        art: &Artifacts,
        schema_changed: bool,
    ) -> Result<(ReadState, bool), Error> {
        let compressor = self.config.compressor.as_deref();
        match &self.current {
            Some((_, current)) if !(schema_changed && art.snapshot.is_some()) => {
                let delta = staged(&art.delta)?;
                let state = read_back(delta, compressor, |r| current.apply_delta(r))?;
                Ok((state, true))
            }
            _ => {
                let snapshot = staged(&art.snapshot)?;
                let state = read_back(snapshot, compressor, |r| ReadState::read_snapshot(r))?;
                Ok((state, false))
            }
        }
    }

    /// Restores the state `load` gives (Java's `restore`), reporting to the
    /// restore listeners.
    pub(super) fn restore(
        &mut self,
        version: i64,
        load: impl FnOnce(&Self) -> Result<ReadState, (Error, Option<i64>)>,
    ) -> Result<(), Error> {
        self.listeners.each(|l| l.restore_started(version));
        let start = Instant::now();
        let result = load(self).and_then(|state| {
            self.restore_state(version, &state)
                .map_err(|err| (err, Some(version)))
        });
        let (error, reached) = match &result {
            Ok(()) => (None, Some(version)),
            Err((err, _)) => (Some(err), None),
        };
        let status = RestoreStatus {
            requested: version,
            reached,
            elapsed: start.elapsed(),
            error,
        };
        self.listeners.each(|l| l.restore_completed(&status));
        result.map_err(|(err, _)| err)
    }

    /// Replaces the write state with one restored from `state`, with the
    /// same data model, shard settings and header tags.
    fn restore_state(&mut self, version: i64, state: &ReadState) -> Result<(), Error> {
        if state.is_filtered() {
            return Err(Error::FilteredState);
        }
        let old = &self.state;
        let mut restored = WriteState::new();
        if let Some(target) = old.target_max_type_shard_size() {
            restored.set_target_max_type_shard_size(target);
        }
        restored.set_type_resharding(old.type_resharding());
        for schema in restored_schemas(old, state) {
            match old.pinned_shards(schema.name()) {
                Some(shards) => restored.add_type_with_shards(schema, shards)?,
                None => restored.add_type(schema)?,
            }
        }
        for (name, value) in old.header_tags() {
            restored.set_header_tag(name, value);
        }
        restored.restore_from(state)?;
        self.state = restored;
        self.in_cycle = false;
        self.current = Some((version, state.clone()));
        Ok(())
    }
}

/// The schemas a restore registers: the data model, and the types of the
/// restored state that the data model's types reference, transitively, but
/// the data model lacks (Go's `restoredSchemas`).
fn restored_schemas(model: &WriteState, state: &ReadState) -> Vec<Schema> {
    let mut schemas = model.schemas();
    let mut known: HashSet<String> = schemas.iter().map(|s| s.name().to_owned()).collect();
    // A worklist: `schemas` grows as it is walked.
    let mut i = 0;
    while i < schemas.len() {
        let missing: Vec<Schema> = schemas[i]
            .referenced_types()
            .filter(|dep| !known.contains(*dep))
            .filter_map(|dep| state.type_state(dep).map(|t| t.schema().clone()))
            .collect();
        for schema in missing {
            if known.insert(schema.name().to_owned()) {
                schemas.push(schema);
            }
        }
        i += 1;
    }
    schemas
}

/// Loads `version` with a consumer's snapshot plan. The plan must reach
/// `version` exactly.
pub(super) fn load_version(
    retriever: &dyn BlobRetriever,
    compressor: Option<&dyn Compressor>,
    version: i64,
) -> Result<ReadState, (Error, Option<i64>)> {
    let restore = |source: consumer::Error| Error::Restore {
        version,
        source: Box::new(source),
    };
    let cancel = CancelToken::new();
    let planner = Planner {
        retriever,
        max_deltas: usize::MAX,
        cancel: &cancel,
    };
    let plan = planner
        .snapshot_plan(version)
        .map_err(|err| (restore(err), None))?;
    if plan.is_empty() {
        return Err((
            Error::RestoreVersion {
                requested: version,
                reached: None,
            },
            None,
        ));
    }
    let reached = destination(&plan, i64::MIN);
    if reached != version {
        return Err((
            Error::RestoreVersion {
                requested: version,
                reached: Some(reached),
            },
            None,
        ));
    }
    let mut state: Option<ReadState> = None;
    for &blob in &plan {
        let source = retriever
            .open(&blob)
            .map_err(|source| (restore(consumer::Error::Open { blob, source }), None))?;
        let read_err =
            |source: read::Error| (restore(consumer::Error::Read { blob, source }), None);
        let mut reader = match compressor {
            None => source,
            Some(c) => c
                .decompress(source)
                .map_err(|err| read_err(read::Error::Decode(err.into())))?,
        };
        let next = match &state {
            None => ReadState::read_snapshot(&mut reader),
            Some(state) => state.apply_delta(&mut reader),
        };
        state = Some(next.map_err(read_err)?);
    }
    state.ok_or((
        Error::RestoreVersion {
            requested: version,
            reached: None,
        },
        None,
    ))
}

/// A staged blob the cycle needs, which must be there.
fn staged(blob: &Option<Box<dyn StagedBlob>>) -> Result<&dyn StagedBlob, Error> {
    blob.as_deref()
        .ok_or(Error::Config("the cycle staged no such blob"))
}

/// Reads a staged blob back, decompressed, with `read`.
fn read_back<T>(
    blob: &dyn StagedBlob,
    compressor: Option<&dyn Compressor>,
    read: impl FnOnce(&mut dyn Read) -> Result<T, read::Error>,
) -> Result<T, Error> {
    let fail = |source: read::Error| Error::ReadBack {
        blob: blob.blob(),
        source: Box::new(source),
    };
    let io = |err: io::Error| fail(read::Error::Decode(err.into()));
    let source = blob.open().map_err(io)?;
    let mut reader = match compressor {
        None => source,
        Some(c) => c.decompress(source).map_err(io)?,
    };
    read(&mut reader).map_err(fail)
}

/// Stages a blob written by `write`, compressed, and tells the listeners.
fn stage(
    config: &Config,
    listeners: &Listeners,
    blob: Blob,
    write: impl FnOnce(&mut dyn Write) -> Result<(), write::Error>,
) -> Result<Box<dyn StagedBlob>, Error> {
    let start = Instant::now();
    let result = stage_blob(config, blob, write);
    let status = BlobStatus {
        blob,
        size: result.as_ref().ok().map(|b| b.size()),
        elapsed: start.elapsed(),
        error: result.as_ref().err(),
    };
    listeners.each(|l| l.blob_staged(&status));
    result
}

/// Stages a blob written by `write`, compressed with the producer's
/// compressor.
fn stage_blob(
    config: &Config,
    blob: Blob,
    write: impl FnOnce(&mut dyn Write) -> Result<(), write::Error>,
) -> Result<Box<dyn StagedBlob>, Error> {
    let mut write = Some(write);
    let mut failed: Option<write::Error> = None;
    let mut run = |out: &mut (dyn Write + Send)| -> io::Result<()> {
        let Some(write) = write.take() else {
            return Err(io::Error::other("the stager wrote a blob twice"));
        };
        let result = match config.compressor.as_deref() {
            None => write(out),
            Some(c) => {
                let mut sink = c.compress(Box::new(out))?;
                write(&mut sink).and_then(|()| sink.finish().map_err(write::Error::Io))
            }
        };
        result.map_err(|err| match err {
            write::Error::Io(err) => err,
            err => {
                failed = Some(err);
                io::Error::other("the write state could not write the blob")
            }
        })
    };
    let result = config.stager.stage(blob, &mut run);
    match (result, failed) {
        (Ok(staged), _) => Ok(staged),
        (Err(_), Some(err)) => Err(Error::Write(err)),
        (Err(source), None) => Err(Error::Stage { blob, source }),
    }
}

/// Which staged blob to publish.
#[derive(Clone, Copy)]
enum Artifact {
    Snapshot,
    Delta,
    ReverseDelta,
}

/// Hands a staged blob to the publisher and tells the listeners.
fn publish_blob(
    config: &Config,
    listeners: &Listeners,
    art: &mut Artifacts,
    which: Artifact,
) -> Result<(), Error> {
    let staged = match which {
        Artifact::Snapshot => &art.snapshot,
        Artifact::Delta => &art.delta,
        Artifact::ReverseDelta => &art.reverse_delta,
    };
    let staged = staged
        .as_deref()
        .ok_or(Error::Config("the cycle staged no such blob"))?;
    let blob = staged.blob();
    let start = Instant::now();
    // Recorded even on failure: the blob may be partly there.
    art.published.push(blob);
    let result = config
        .publisher
        .publish(staged)
        .map_err(|source| Error::Publish { blob, source });
    let status = BlobStatus {
        blob,
        size: Some(staged.size()),
        elapsed: start.elapsed(),
        error: result.as_ref().err(),
    };
    listeners.each(|l| l.blob_published(&status));
    result
}

/// The validation stage: every validator runs, in registration order; a
/// panic is an error result.
fn validate(
    config: &Config,
    listeners: &Listeners,
    produced: &ProducedState<'_>,
) -> Result<(), Error> {
    if config.skip_validation.as_ref().is_some_and(|skip| skip()) {
        return Ok(());
    }
    let version = produced.version;
    listeners.each(|l| l.validation_started(version));
    let start = Instant::now();
    let results: Vec<ValidationResult> = listeners
        .validators()
        .map(|v| run_validator(v, produced))
        .collect();
    let status = ValidationStatus::new(results);
    let elapsed = start.elapsed();
    listeners.each(|l| l.validation_completed(&status, version, elapsed));
    if status.passed() {
        Ok(())
    } else {
        Err(Error::Validation(status))
    }
}

/// Runs a validator, turning a panic into an error result as Java turns an
/// exception.
fn run_validator(v: &dyn Validator, produced: &ProducedState<'_>) -> ValidationResult {
    match panic::catch_unwind(AssertUnwindSafe(|| v.validate(produced))) {
        Ok(result) => result,
        Err(payload) => {
            let message = payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_owned())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "a panic without a message".to_owned());
            ValidationResult::builder(v.name())
                .error(format!("validator {} panicked: {message}", v.name()))
        }
    }
}

/// Whether a read state holds exactly `schemas` (Java's
/// `hasIdenticalSchemas`).
fn same_schemas(schemas: &[Schema], state: &ReadState) -> bool {
    schemas.len() == state.types().len()
        && schemas
            .iter()
            .all(|s| state.type_state(s.name()).is_some_and(|t| t.schema() == s))
}

#[cfg(test)]
mod tests {
    use crate::encoding::hash::hash_string;

    /// `HashCodes.hashCode("Movie")` in Java, which the schema hash is
    /// built on.
    #[test]
    fn hollow_string_hash() {
        assert_eq!(hash_string("Movie"), 1_703_479_209);
    }
}
