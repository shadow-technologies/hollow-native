// SPDX-License-Identifier: Apache-2.0

//! The producer, its builder, its cycles and its metrics.

use std::error;
use std::fmt;
use std::time::{Instant, SystemTime};

use super::run::{Listeners, PopulateArgs};
use super::validation::Validator;
use super::{
    Announcer, BlobStager, Error, FilesystemBlobStager, IncrementalProducer, Listener, Publisher,
    VersionMinter, VersionMinterWithCounter,
};
use crate::blob::Compressor;
use crate::consumer::BlobRetriever;
use crate::model::HollowType;
use crate::read::ReadState;
use crate::schema::Schema;
use crate::write::{CompactionConfig, WriteState, Writer};

/// The default target shard size, as Java's producer's.
const DEFAULT_TARGET_MAX_TYPE_SHARD_SIZE: u64 = 16 << 20;

/// Turns a source of truth into published Hollow states, cycle after cycle:
/// Java's `HollowProducer`.
///
/// Create one with [`Producer::builder`], initialize its data model
/// ([`initialize_data_model`](Producer::initialize_data_model) or
/// [`initialize_data_model_for`](Producer::initialize_data_model_for)),
/// [restore](Producer::restore) the last announced state at startup, then
/// call [`run_cycle`](Producer::run_cycle) whenever the data may have
/// changed. See the [module](super) documentation for what a cycle does.
///
/// # Threading
///
/// Everything that runs a cycle or changes the producer takes `&mut self`:
/// cycles, restores and compactions run one at a time by construction, and
/// a listener or validator cannot call back into the producer that runs it.
/// Within a cycle, the populate closure adds from as many threads as it
/// likes (see [`Cycle`]). A `Producer` is `Send + Sync`; code that runs
/// cycles from several threads shares it in a `Mutex`.
pub struct Producer {
    inner: ProducerInner,
}

/// The write state, the read state of the last announced version, the
/// configuration, the listeners and validators, the delta chain's counters
/// and the metrics.
pub(super) struct ProducerInner {
    pub(super) state: WriteState,
    pub(super) config: Config,
    pub(super) listeners: Listeners,
    /// The version and read state of the last announced (or restored)
    /// state.
    pub(super) current: Option<(i64, ReadState)>,
    /// Cycles until the next snapshot is published: Java's
    /// `numStatesUntilNextSnapshot`.
    pub(super) states_until_snapshot: i64,
    /// Set while a cycle runs: a cycle interrupted by a panic leaves it set,
    /// and the next cycle then discards what the interrupted one added.
    pub(super) in_cycle: bool,
    pub(super) metrics: Metrics,
    /// Set while the running cycle's outcome is not in the metrics yet: an
    /// announcement records it before its listeners hear of it, the end of
    /// the cycle otherwise.
    pub(super) metrics_pending: bool,
}

/// What a producer is configured with, apart from its listeners.
pub(super) struct Config {
    pub(super) publisher: Box<dyn Publisher>,
    pub(super) announcer: Option<Box<dyn Announcer>>,
    pub(super) stager: Box<dyn BlobStager>,
    /// `None` stores blobs as they are.
    pub(super) compressor: Option<Box<dyn Compressor>>,
    pub(super) minter: Box<dyn VersionMinter>,
    pub(super) skip_validation: Option<Box<dyn Fn() -> bool + Send + Sync>>,
    pub(super) collector: Option<Box<dyn MetricsCollector>>,
    pub(super) num_states_between_snapshots: u32,
    pub(super) integrity_check: bool,
}

impl Producer {
    /// Starts configuring a producer that publishes through `publisher`
    /// (Java's `HollowProducer.withPublisher`).
    pub fn builder(publisher: impl Publisher + 'static) -> ProducerBuilder {
        ProducerBuilder {
            inner: BuilderInner {
                config: Config {
                    publisher: Box::new(publisher),
                    announcer: None,
                    stager: Box::new(FilesystemBlobStager::new(std::env::temp_dir())),
                    compressor: None,
                    minter: Box::new(VersionMinterWithCounter),
                    skip_validation: None,
                    collector: None,
                    num_states_between_snapshots: 0,
                    integrity_check: true,
                },
                listeners: Listeners::default(),
                target_max_type_shard_size: DEFAULT_TARGET_MAX_TYPE_SHARD_SIZE,
                type_resharding: false,
            },
        }
    }

    /// Registers the data model from schemas (Java's
    /// `initializeDataModel(HollowSchema...)`): the types every cycle may
    /// add records of, in any order. Initializing before restoring lets a
    /// restore keep only the types the producer still produces, and carry a
    /// changed data model over; it is required before
    /// [`restore`](Producer::restore). May be called again to add types.
    ///
    /// # Errors
    ///
    /// [`Error::Write`] with a [`SchemaConflict`](crate::write::Error::SchemaConflict)
    /// when a type is already registered with another schema.
    pub fn initialize_data_model(&mut self, schemas: &[Schema]) -> Result<(), Error> {
        let start = Instant::now();
        for schema in schemas {
            self.inner.state.add_type(schema.clone())?;
        }
        let elapsed = start.elapsed();
        self.inner
            .listeners
            .each(|l| l.data_model_initialized(elapsed));
        Ok(())
    }

    /// Registers the data model a Rust type maps to (Java's
    /// `initializeDataModel(Class...)`), with the shard counts it pins: `T`'s
    /// types and every type they reference. Call it once per root type.
    ///
    /// # Errors
    ///
    /// [`Error::Write`] with a [`Mapping`](crate::write::Error::Mapping)
    /// error when `T`'s mapping is not valid, and as
    /// [`initialize_data_model`](Producer::initialize_data_model).
    pub fn initialize_data_model_for<T: HollowType>(&mut self) -> Result<(), Error> {
        let start = Instant::now();
        self.inner.state.register::<T>()?;
        let elapsed = start.elapsed();
        self.inner
            .listeners
            .each(|l| l.data_model_initialized(elapsed));
        Ok(())
    }

    /// Restores the producer to `version`, loaded from the blob store
    /// through `retriever` the way a consumer loads it (from the nearest
    /// snapshot, following deltas), so that the next cycle continues its
    /// delta chain rather than starting a new one: Java's
    /// `restore(version, blobRetriever)`.
    ///
    /// Only the types of the initialized data model are restored; a type
    /// whose schema changed is restored field by field, by name (see
    /// [`WriteState::restore_from`]). Shard counts are the restored state's.
    /// The blobs are decompressed with the producer's compressor.
    ///
    /// Restoring from a version older than the announced one truncates the
    /// delta chain: the next cycle publishes a delta from that version,
    /// which is how a producer recovers after pinning consumers.
    ///
    /// The blobs are read without a filter, whatever the producer's
    /// consumers use: the restored state holds every type and field.
    ///
    /// # Errors
    ///
    /// - [`Error::NoDataModel`] before the data model is initialized;
    /// - [`Error::RestoreVersion`] when the store does not reach `version`
    ///   exactly (Java restores the nearest version below it);
    /// - [`Error::Restore`] when retrieving or loading fails.
    ///
    /// Either way the producer is unchanged.
    pub fn restore(&mut self, version: i64, retriever: &dyn BlobRetriever) -> Result<(), Error> {
        self.inner.restore(version, |inner| {
            if inner.state.schemas().is_empty() {
                return Err((Error::NoDataModel, None));
            }
            super::run::load_version(retriever, inner.config.compressor.as_deref(), version)
        })
    }

    /// Restores the producer to `state`, already loaded (the
    /// [`Bundle::state`](crate::consumer::Bundle::state) of a consumer
    /// without a type filter, or a snapshot read by hand), as version
    /// `version`: Go's `RestoreState`. `state` is
    /// shared, not copied, and stays usable.
    ///
    /// # Errors
    ///
    /// [`Error::NoDataModel`]; [`Error::FilteredState`] for a state read
    /// with a [`TypeFilter`](crate::read::TypeFilter) that left out a type
    /// or a field (a filtered consumer's), whose next delta would corrupt
    /// unfiltered consumers; [`Error::Write`] when the state cannot be
    /// restored (see [`WriteState::restore_from`]).
    pub fn restore_from_state(&mut self, version: i64, state: &ReadState) -> Result<(), Error> {
        self.inner.restore(version, |inner| {
            if inner.state.schemas().is_empty() {
                return Err((Error::NoDataModel, None));
            }
            if state.is_filtered() {
                return Err((Error::FilteredState, None));
            }
            Ok(state.clone())
        })
    }

    /// Runs one cycle: mints a version, has `populate` add the complete new
    /// state, and, when it differs from the previous one, publishes it,
    /// checks its integrity, validates it and announces it (Java's
    /// `runCycle`). Returns the version consumers are announced to after the
    /// cycle: the new version when the cycle published one, the last
    /// announced version when nothing changed, `None` when nothing was ever
    /// announced (an empty first cycle).
    ///
    /// `populate` receives the [`Cycle`], which is `Sync`: it may add from
    /// scoped threads, which must all have finished when it returns (the
    /// borrow checker sees to it). It returns its own error type, which the
    /// producer boxes into [`Error::Populate`]. The new state holds what
    /// `populate` adds and nothing else: a record not added again is removed
    /// from it, and records added outside the cycle (through
    /// [`write_state`](Producer::write_state)) are discarded.
    ///
    /// # Errors
    ///
    /// Any stage that fails fails the cycle: [`Error::Populate`],
    /// [`Error::Write`], [`Error::Stage`], [`Error::Publish`],
    /// [`Error::ReadBack`], [`Error::IncompatibleCollection`], [`Error::IntegrityCheck`],
    /// [`Error::Validation`], [`Error::Announce`]. The producer then
    /// discards the cycle's records, withdraws the blobs it published unless
    /// announcing failed (see [`Publisher::withdraw`]), and stays on the last
    /// announced state, from which the next cycle continues the delta chain.
    /// Listeners are told of the failure.
    ///
    /// # Panics
    ///
    /// A panic in `populate` or in a listener propagates; the producer is
    /// left consistent with what it published and announced, as
    /// [`Listener`](super::Listener#panics) says event by event.
    pub fn run_cycle<F, E>(&mut self, populate: F) -> Result<Option<i64>, Error>
    where
        F: FnOnce(&Cycle<'_>) -> Result<(), E>,
        E: Into<Box<dyn error::Error + Send + Sync>>,
    {
        let mut populate = Some(populate);
        self.inner.run_cycle(&mut |args: PopulateArgs<'_>| {
            let populate = populate
                .take()
                .ok_or(Error::Config("a cycle populated twice"))?;
            let cycle = Cycle {
                state: args.state,
                version: args.version,
                prior: args.prior,
            };
            populate(&cycle).map_err(|err| Error::Populate(err.into()))
        })
    }

    /// The producer's state, for the incremental producer.
    pub(super) fn inner_mut(&mut self) -> &mut ProducerInner {
        &mut self.inner
    }

    /// Runs a cycle that publishes the last announced state compacted (Java's
    /// `runCompactionCycle`): the same data, with the records of the types
    /// `config` selects moved into the holes removed records left (see
    /// [`WriteState::compact`]). Returns the version published, or `None`
    /// when no type needed compaction and no cycle ran. A compaction cycle
    /// takes its turn with regular cycles, and is published, checked,
    /// validated and announced like one.
    ///
    /// # Errors
    ///
    /// As [`run_cycle`](Producer::run_cycle), without
    /// [`Error::Populate`].
    pub fn run_compaction_cycle(
        &mut self,
        config: &CompactionConfig,
    ) -> Result<Option<i64>, Error> {
        let inner = &mut self.inner;
        let Some((_, prior)) = inner.current.clone() else {
            return Ok(None);
        };
        if inner.in_cycle {
            inner.state.reset_to_last_prepare_for_next_cycle();
            inner.in_cycle = false;
        }
        // The write state still holds the last cycle as its current state;
        // compaction plans against the previous one, so the cycle starts
        // now.
        inner.state.prepare_for_next_cycle();
        if !inner.state.needs_compaction(&prior, config) {
            return Ok(None);
        }
        inner.run_cycle(&mut |args: PopulateArgs<'_>| {
            args.state.compact(&prior, config)?;
            Ok(())
        })
    }

    /// The version of the last announced (or restored) state, `None` before
    /// the first.
    pub fn version(&self) -> Option<i64> {
        self.inner.current.as_ref().map(|&(v, _)| v)
    }

    /// The read state of the last announced (or restored) version, `None`
    /// before the first: what consumers of that version hold. Cheap to clone
    /// and immutable; a validator or a test reads it like any read state.
    pub fn read_state(&self) -> Option<&ReadState> {
        self.inner.current.as_ref().map(|(_, s)| s)
    }

    /// The write state cycles populate (Java's `getWriteEngine`): for the
    /// handles of its types ([`WriteState::object_type`] and the others),
    /// to pin a type's shard count before initializing the data model
    /// ([`WriteState::add_type_with_shards`]), and to set header tags.
    /// Cycle-level operations are the producer's own.
    ///
    /// Records belong in a cycle: those added through this state outside
    /// one are discarded when the next cycle starts (and after a cycle
    /// that published, the state refuses them with
    /// [`CycleWritten`](crate::write::Error::CycleWritten) until then).
    pub fn write_state(&self) -> &WriteState {
        &self.inner.state
    }

    /// The producer's running metrics (Java's `getMetrics`), as the metrics
    /// collector last received them.
    pub fn metrics(&self) -> Metrics {
        self.inner.metrics.clone()
    }

    /// Registers a listener, told of every stage from now on, after the
    /// listeners registered before it (Java's `addListener`). Returns the id
    /// that removes it.
    pub fn add_listener(&mut self, listener: impl Listener + 'static) -> ListenerId {
        self.inner.listeners.add_listener(Box::new(listener))
    }

    /// Registers a validator, run in every cycle from the next one on, after
    /// the validators registered before it (Java's `addListener` with a
    /// `ValidatorListener`). A validator that is also a listener
    /// ([`Validator::listener`]) is told of every stage too. Returns the id
    /// that removes it.
    pub fn add_validator(&mut self, validator: impl Validator + 'static) -> ListenerId {
        self.inner.listeners.add_validator(Box::new(validator))
    }

    /// Unregisters the listener or validator `id` names (Java's
    /// `removeListener`). Returns whether it was registered.
    pub fn remove_listener(&mut self, id: ListenerId) -> bool {
        self.inner.listeners.remove(id)
    }
}

impl fmt::Debug for Producer {
    /// The version, the configuration and the write state's summary.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let inner = &self.inner;
        f.debug_struct("Producer")
            .field("version", &self.version())
            .field("config", &inner.config)
            .field("listeners", &inner.listeners.len())
            .field("state", &inner.state)
            .finish()
    }
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("announcer", &self.announcer.is_some())
            .field("compressor", &self.compressor.is_some())
            .field("skip_validation", &self.skip_validation.is_some())
            .field("metrics_collector", &self.collector.is_some())
            .field(
                "num_states_between_snapshots",
                &self.num_states_between_snapshots,
            )
            .field("integrity_check", &self.integrity_check)
            .finish_non_exhaustive()
    }
}

/// Configures a [`Producer`]: Java's `HollowProducer.Builder`.
///
/// | Java builder method | Rust |
/// | --- | --- |
/// | `withPublisher` | [`Producer::builder`] |
/// | `withAnnouncer` | [`announcer`](ProducerBuilder::announcer) |
/// | `withListener(s)`, `withValidator(s)` | [`listener`](ProducerBuilder::listener), [`validator`](ProducerBuilder::validator), and [`Producer::add_listener`], [`Producer::add_validator`] |
/// | `withBlobStager`, `withBlobStagingDir` | [`blob_stager`](ProducerBuilder::blob_stager), with a [`FilesystemBlobStager`](super::FilesystemBlobStager) for a directory |
/// | `withBlobCompressor` | [`compressor`](ProducerBuilder::compressor) |
/// | `withVersionMinter` | [`version_minter`](ProducerBuilder::version_minter) |
/// | `withNumStatesBetweenSnapshots` | [`num_states_between_snapshots`](ProducerBuilder::num_states_between_snapshots) |
/// | `withTargetMaxTypeShardSize` | [`target_max_type_shard_size`](ProducerBuilder::target_max_type_shard_size) |
/// | `withTypeResharding(allow)` | [`type_resharding`](ProducerBuilder::type_resharding) |
/// | `noIntegrityCheck` | [`integrity_check(false)`](ProducerBuilder::integrity_check) |
/// | `withSkipValidation` | [`skip_validation`](ProducerBuilder::skip_validation) |
/// | `withMetricsCollector` | [`metrics_collector`](ProducerBuilder::metrics_collector) |
/// | `build`, `buildIncremental` | [`build`](ProducerBuilder::build), [`build_incremental`](ProducerBuilder::build_incremental) |
/// | `withTypeResharding(allow, forceCoverage)` | left out: a test-only switch |
/// | `withSnapshotPublishExecutor` | left out: snapshots are published within the cycle |
/// | `withSingleProducerEnforcer`, `noSingleProducerEnforcer`, `enablePrimaryProducer` | left out: deployment plumbing; run one producer per namespace |
/// | `withBlobStorageCleaner` | left out: clean the store with its own retention tools |
/// | `withPartitionedOrdinalMap`, `withIgnoreSoftLimits` | left out: the 2^29 records per type limit stands |
/// | `withOptionalPartConfig`, `withUpdatePlanVerifier` | left out: not ported (rarely used) |
/// | `withFocusHoleFillInFewestShards` | left out: experimental in Java, not needed by immutable read states |
/// | `withParallelPerShardChecksum`, `withHashCodeFinder`, `withMetricsListenerFromExisting` | left out: JVM tuning, deprecated, JVM metrics plumbing |
#[must_use = "a builder does nothing until build is called"]
pub struct ProducerBuilder {
    inner: BuilderInner,
}

/// The configuration collected so far.
struct BuilderInner {
    config: Config,
    listeners: Listeners,
    target_max_type_shard_size: u64,
    type_resharding: bool,
}

impl ProducerBuilder {
    /// Announces each version through `announcer` once it is validated.
    /// Without one, versions are published but never announced, and
    /// consumers find them only by asking the blob store for the newest.
    pub fn announcer(mut self, announcer: impl Announcer + 'static) -> ProducerBuilder {
        self.inner.config.announcer = Some(Box::new(announcer));
        self
    }

    /// Registers a listener for the producer's whole life.
    pub fn listener(mut self, listener: impl Listener + 'static) -> ProducerBuilder {
        self.inner.listeners.add_listener(Box::new(listener));
        self
    }

    /// Registers a validator for the producer's whole life.
    pub fn validator(mut self, validator: impl Validator + 'static) -> ProducerBuilder {
        self.inner.listeners.add_validator(Box::new(validator));
        self
    }

    /// Stages blobs through `stager` instead of the default, a
    /// [`FilesystemBlobStager`](super::FilesystemBlobStager) in
    /// [`std::env::temp_dir`].
    pub fn blob_stager(mut self, stager: impl BlobStager + 'static) -> ProducerBuilder {
        self.inner.config.stager = Box::new(stager);
        self
    }

    /// Compresses every blob with `compressor`, and decompresses the blobs
    /// it reads back and restores from. Consumers need the same one. The
    /// default stores blobs as they are.
    pub fn compressor(mut self, compressor: impl Compressor + 'static) -> ProducerBuilder {
        self.inner.config.compressor = Some(Box::new(compressor));
        self
    }

    /// Mints versions with `minter` instead of the default
    /// [`VersionMinterWithCounter`](super::VersionMinterWithCounter).
    pub fn version_minter(mut self, minter: impl VersionMinter + 'static) -> ProducerBuilder {
        self.inner.config.minter = Box::new(minter);
        self
    }

    /// Publishes a snapshot every `states + 1` states of a delta chain (and
    /// for its first state), and only a delta and reverse delta for the
    /// others. The default, `0`, publishes a snapshot for every state, as
    /// Java's does. A consumer that starts between two snapshots loads the
    /// one before the announced version and follows the deltas from there.
    pub fn num_states_between_snapshots(mut self, states: u32) -> ProducerBuilder {
        self.inner.config.num_states_between_snapshots = states;
        self
    }

    /// Sets the size each shard of a type should stay under: 16 MiB by
    /// default, as in Java (see
    /// [`WriteState::set_target_max_type_shard_size`]).
    pub fn target_max_type_shard_size(mut self, bytes: u64) -> ProducerBuilder {
        self.inner.target_max_type_shard_size = bytes;
        self
    }

    /// Lets each cycle double or halve a type's shard count to keep its
    /// shards near the target size (Java's `withTypeResharding`,
    /// experimental; see [`WriteState::set_type_resharding`]). It requires
    /// the integrity check.
    pub fn type_resharding(mut self, allow: bool) -> ProducerBuilder {
        self.inner.type_resharding = allow;
        self
    }

    /// Turns the integrity check on (the default) or off (Java's
    /// `noIntegrityCheck`): after publishing, the producer reads the new
    /// state back from its snapshot (or the previous state with the delta
    /// applied, when no snapshot is due), applies the reverse delta, and
    /// compares checksums ([`ReadState::checksum_with_common_schemas`]).
    /// A list, set or map present in both states must keep the same schema,
    /// including any hash key, or the cycle fails with
    /// [`Error::IncompatibleCollection`].
    pub fn integrity_check(mut self, enabled: bool) -> ProducerBuilder {
        self.inner.config.integrity_check = enabled;
        self
    }

    /// Consults `skip` at the start of every cycle's validation: when it
    /// returns `true`, no validator runs and no validation event is sent for
    /// that cycle (Java's `withSkipValidation`): an operational switch to
    /// publish an intended large change.
    pub fn skip_validation(
        mut self,
        skip: impl Fn() -> bool + Send + Sync + 'static,
    ) -> ProducerBuilder {
        self.inner.config.skip_validation = Some(Box::new(skip));
        self
    }

    /// Passes the producer's [`Metrics`] to `collector` after every cycle
    /// (Java's `withMetricsCollector`).
    pub fn metrics_collector(
        mut self,
        collector: impl MetricsCollector + 'static,
    ) -> ProducerBuilder {
        self.inner.config.collector = Some(Box::new(collector));
        self
    }

    /// The producer, with an empty data model and no state.
    ///
    /// # Errors
    ///
    /// [`Error::Config`] for type resharding without the integrity check.
    pub fn build(self) -> Result<Producer, Error> {
        let BuilderInner {
            config,
            listeners,
            target_max_type_shard_size,
            type_resharding,
        } = self.inner;
        if type_resharding && !config.integrity_check {
            return Err(Error::Config(
                "type resharding requires the integrity check",
            ));
        }
        let mut state = WriteState::new();
        state.set_target_max_type_shard_size(target_max_type_shard_size);
        state.set_type_resharding(type_resharding);
        Ok(Producer {
            inner: ProducerInner {
                state,
                config,
                listeners,
                current: None,
                states_until_snapshot: 0,
                in_cycle: false,
                metrics: Metrics::default(),
                metrics_pending: false,
            },
        })
    }

    /// An incremental producer with this configuration (Java's
    /// `buildIncremental`).
    ///
    /// # Errors
    ///
    /// As [`build`](ProducerBuilder::build).
    pub fn build_incremental(self) -> Result<IncrementalProducer, Error> {
        self.build().map(IncrementalProducer::new)
    }
}

impl fmt::Debug for ProducerBuilder {
    /// The configuration, without the trait objects' contents.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let inner = &self.inner;
        f.debug_struct("ProducerBuilder")
            .field("config", &inner.config)
            .field("listeners", &inner.listeners.len())
            .field(
                "target_max_type_shard_size",
                &inner.target_max_type_shard_size,
            )
            .field("type_resharding", &inner.type_resharding)
            .finish()
    }
}

/// The cycle a populate closure adds the new state to: Java's
/// `HollowProducer.WriteState`.
///
/// It is `Sync`: share it with scoped threads, each of which adds through a
/// [`writer`](Cycle::writer) of its own; it cannot outlive the closure, so
/// every add has finished when the cycle goes on.
///
/// ```no_run
/// # use hollow_native::producer::{Cycle, Producer};
/// # use hollow_native::write::Writer;
/// # struct Movie;
/// # fn add(w: &mut Writer<'_>, m: &Movie) -> Result<(), hollow_native::write::Error> { Ok(()) }
/// # fn f(producer: &mut Producer, movies: &[Movie]) -> Result<(), hollow_native::producer::Error> {
/// producer.run_cycle(|cycle: &Cycle<'_>| {
///     std::thread::scope(|scope| {
///         let workers: Vec<_> = movies
///             .chunks(movies.len().div_ceil(4).max(1))
///             .map(|chunk| {
///                 scope.spawn(move || {
///                     let mut writer = cycle.writer();
///                     chunk.iter().try_for_each(|movie| add(&mut writer, movie))
///                 })
///             })
///             .collect();
///         workers.into_iter().try_for_each(|w| w.join().expect("worker panicked"))
///     })
/// })?;
/// # Ok(()) }
/// ```
#[derive(Clone, Copy)]
pub struct Cycle<'a> {
    state: &'a WriteState,
    version: i64,
    prior: Option<(i64, &'a ReadState)>,
}

impl<'a> Cycle<'a> {
    /// The version the cycle produces (Java's `getVersion`).
    pub fn version(&self) -> i64 {
        self.version
    }

    /// A writer that adds records to the cycle from the calling thread
    /// ([`WriteState::writer`]). Take one per thread.
    pub fn writer(&self) -> Writer<'a> {
        self.state.writer()
    }

    /// The write state being populated (Java's `getStateEngine`): its type
    /// handles for low-level adds, and its header tags.
    pub fn state(&self) -> &'a WriteState {
        self.state
    }

    /// The version and read state of the previous cycle's state, `None` at
    /// the start of a delta chain (Java's `getPriorState`).
    pub fn prior_state(&self) -> Option<(i64, &'a ReadState)> {
        self.prior
    }
}

impl fmt::Debug for Cycle<'_> {
    /// The version and the prior version.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cycle")
            .field("version", &self.version)
            .field("prior_version", &self.prior.map(|(v, _)| v))
            .finish_non_exhaustive()
    }
}

/// A state the producer produced, as validators and listeners see it
/// (Java's `HollowProducer.ReadState`): its version and read state, with the
/// previous state for comparison.
///
/// When the state continues a delta chain and the integrity check ran,
/// `state` is `previous` with the cycle's delta applied, so
/// [`state.changes_since(previous)`](ReadState::changes_since) gives the
/// records the cycle removed and added (Java's `getPreviousOrdinals`).
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct ProducedState<'a> {
    /// The state's version.
    pub version: i64,
    /// The state.
    pub state: &'a ReadState,
    /// The version and state of the cycle before, `None` at the start of a
    /// delta chain.
    pub previous: Option<(i64, &'a ReadState)>,
}

/// Identifies a listener or validator registered with
/// [`Producer::add_listener`] or [`Producer::add_validator`], to remove it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ListenerId(pub(super) u64);

/// A producer's running metrics: Java's `HollowProducerMetrics`, without
/// its JVM heap figures.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Metrics {
    /// Cycles run, successful or not.
    pub cycles_completed: u64,
    /// Cycles that succeeded, whether or not they published a state.
    pub cycles_succeeded: u64,
    /// Cycles that failed.
    pub cycles_failed: u64,
    /// The records of the last announced state, all types together.
    pub total_populated_ordinals: u64,
    /// When a cycle last succeeded.
    pub last_cycle_success: Option<SystemTime>,
    /// The version last announced, `None` before the first.
    pub last_announced_version: Option<i64>,
}

/// Receives a producer's [`Metrics`] after every cycle: Java's
/// `HollowMetricsCollector<HollowProducerMetrics>`. It runs on the cycle's
/// thread.
pub trait MetricsCollector: Send + Sync {
    /// Receives the metrics after a cycle.
    fn collect(&self, metrics: &Metrics);
}
