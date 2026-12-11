// SPDX-License-Identifier: Apache-2.0

//! The incremental producer.

use std::error;
use std::fmt;
use std::time::Instant;

use super::run::PopulateArgs;
use super::validation::Validator;
use super::{Error, Listener, ListenerId, Metrics, Producer, Status};
use crate::consumer::BlobRetriever;
use crate::model::HollowType;
use crate::read::ReadState;
use crate::schema::Schema;
use crate::write::{Mutations, WriteState};

/// A producer fed with changes rather than complete states: Java's
/// `HollowProducer.Incremental`.
///
/// Each cycle carries the previous state over and applies the changes its
/// populate closure records, keyed by primary key: records added or
/// modified, added if absent, or deleted (with whatever only they
/// referenced). It runs the same stages as a [`Producer`], with the same
/// configuration ([`ProducerBuilder::build_incremental`](super::ProducerBuilder::build_incremental)),
/// and consumers cannot tell the difference. Every type changed this way
/// must declare a primary key.
///
/// A separate type, so that an incremental service cannot run a complete
/// cycle by mistake: a complete cycle removes every record it does not add.
///
/// Records are added in the order their keys were first changed, so the
/// ordinals a cycle assigns do not depend on thread scheduling (Java's
/// order is not deterministic).
///
/// ```no_run
/// # use hollow_native::producer::IncrementalProducer;
/// # fn f(producer: &mut IncrementalProducer) -> Result<(), hollow_native::producer::Error> {
/// producer.run_cycle(|cycle| {
///     let changes = cycle.changes();
///     changes.delete_key("Movie", 6i64)?;
///     Ok::<(), hollow_native::write::Error>(())
/// })?;
/// # Ok(()) }
/// ```
pub struct IncrementalProducer {
    producer: Producer,
}

impl IncrementalProducer {
    pub(super) fn new(producer: Producer) -> IncrementalProducer {
        IncrementalProducer { producer }
    }

    /// As [`Producer::initialize_data_model`].
    ///
    /// # Errors
    ///
    /// As [`Producer::initialize_data_model`].
    pub fn initialize_data_model(&mut self, schemas: &[Schema]) -> Result<(), Error> {
        self.producer.initialize_data_model(schemas)
    }

    /// As [`Producer::initialize_data_model_for`].
    ///
    /// # Errors
    ///
    /// As [`Producer::initialize_data_model_for`].
    pub fn initialize_data_model_for<T: HollowType>(&mut self) -> Result<(), Error> {
        self.producer.initialize_data_model_for::<T>()
    }

    /// As [`Producer::restore`]. The next cycle carries the restored state
    /// over (Java's `hardRestore`).
    ///
    /// # Errors
    ///
    /// As [`Producer::restore`].
    pub fn restore(&mut self, version: i64, retriever: &dyn BlobRetriever) -> Result<(), Error> {
        self.producer.restore(version, retriever)
    }

    /// As [`Producer::restore_from_state`].
    ///
    /// # Errors
    ///
    /// As [`Producer::restore_from_state`].
    pub fn restore_from_state(&mut self, version: i64, state: &ReadState) -> Result<(), Error> {
        self.producer.restore_from_state(version, state)
    }

    /// Runs one incremental cycle (Java's `runIncrementalCycle`): mints a
    /// version, has `populate` record the cycle's changes, applies them to
    /// the previous state ([`WriteState::apply_mutations`]), and, when the
    /// state changed, publishes, checks, validates and announces it, as
    /// [`Producer::run_cycle`] does. Returns what
    /// [`Producer::run_cycle`] returns.
    ///
    /// `populate` receives the [`IncrementalCycle`], which is `Sync`:
    /// changes may be recorded from scoped threads.
    ///
    /// # Errors
    ///
    /// As [`Producer::run_cycle`]; an error of a recorded change is the
    /// closure's to return.
    pub fn run_cycle<F, E>(&mut self, populate: F) -> Result<Option<i64>, Error>
    where
        F: FnOnce(&IncrementalCycle<'_>) -> Result<(), E>,
        E: Into<Box<dyn error::Error + Send + Sync>>,
    {
        let mut populate = Some(populate);
        self.producer
            .inner_mut()
            .run_cycle(&mut |args: PopulateArgs<'_>| {
                let populate = populate
                    .take()
                    .ok_or(Error::Config("a cycle populated twice"))?;
                let version = args.version;
                args.listeners
                    .each(|l| l.incremental_populate_started(version));
                let start = Instant::now();
                let changes = args.state.mutations();
                let cycle = IncrementalCycle {
                    state: args.state,
                    changes: &changes,
                    version,
                    prior: args.prior,
                };
                let result = populate(&cycle).map_err(|err| Error::Populate(err.into()));
                let counts = changes.counts();
                let status = Status {
                    version,
                    elapsed: start.elapsed(),
                    error: result.as_ref().err(),
                };
                args.listeners.each(|l| {
                    l.incremental_populate_completed(
                        &status,
                        counts.deleted,
                        counts.added_or_modified,
                    );
                });
                result?;
                // Nothing was applied if the closure failed; a failure while
                // applying rolls the whole cycle back.
                args.state
                    .apply_mutations(changes, args.prior.map(|(_, s)| s))?;
                Ok(())
            })
    }

    /// As [`Producer::version`].
    pub fn version(&self) -> Option<i64> {
        self.producer.version()
    }

    /// As [`Producer::read_state`].
    pub fn read_state(&self) -> Option<&ReadState> {
        self.producer.read_state()
    }

    /// As [`Producer::write_state`].
    pub fn write_state(&self) -> &WriteState {
        self.producer.write_state()
    }

    /// As [`Producer::metrics`].
    pub fn metrics(&self) -> Metrics {
        self.producer.metrics()
    }

    /// As [`Producer::add_listener`].
    pub fn add_listener(&mut self, listener: impl Listener + 'static) -> ListenerId {
        self.producer.add_listener(listener)
    }

    /// As [`Producer::add_validator`].
    pub fn add_validator(&mut self, validator: impl Validator + 'static) -> ListenerId {
        self.producer.add_validator(validator)
    }

    /// As [`Producer::remove_listener`].
    pub fn remove_listener(&mut self, id: ListenerId) -> bool {
        self.producer.remove_listener(id)
    }
}

impl fmt::Debug for IncrementalProducer {
    /// As the producer's.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.producer, f)
    }
}

/// The cycle an incremental populate closure records changes in: Java's
/// `HollowProducer.Incremental.IncrementalWriteState`.
///
/// [`changes`](IncrementalCycle::changes) are the cycle's [`Mutations`],
/// recorded from any number of threads; [`state`](IncrementalCycle::state)
/// gives the type handles that records built at run time need
/// ([`Mutations::add_or_modify_with`]). It is `Sync` and cannot outlive the
/// closure.
#[derive(Clone, Copy)]
pub struct IncrementalCycle<'a> {
    state: &'a WriteState,
    changes: &'a Mutations,
    version: i64,
    prior: Option<(i64, &'a ReadState)>,
}

impl<'a> IncrementalCycle<'a> {
    /// The version the cycle produces.
    pub fn version(&self) -> i64 {
        self.version
    }

    /// The changes of the cycle: add or modify, add if absent, delete.
    pub fn changes(&self) -> &'a Mutations {
        self.changes
    }

    /// The write state, for its type handles and header tags. Records are
    /// changed through [`changes`](IncrementalCycle::changes), not added to
    /// it directly.
    pub fn state(&self) -> &'a WriteState {
        self.state
    }

    /// The version and read state of the previous cycle's state, `None` at
    /// the start of a delta chain.
    pub fn prior_state(&self) -> Option<(i64, &'a ReadState)> {
        self.prior
    }
}

impl fmt::Debug for IncrementalCycle<'_> {
    /// The version and the changes.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IncrementalCycle")
            .field("version", &self.version)
            .field("changes", self.changes)
            .finish_non_exhaustive()
    }
}
