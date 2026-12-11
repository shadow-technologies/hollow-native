// SPDX-License-Identifier: Apache-2.0

//! The producer, its builder, its cycles and its metrics.

use std::error;
use std::fmt;
use std::time::SystemTime;

use super::validation::Validator;
use super::{
    Announcer, BlobStager, Error, IncrementalProducer, Listener, Publisher, VersionMinter,
};
use crate::blob::Compressor;
use crate::consumer::BlobRetriever;
use crate::model::HollowType;
use crate::read::ReadState;
use crate::schema::Schema;
use crate::write::{CompactionConfig, WriteState, Writer};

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

/// The write state, the read state of the last announced version (and of
/// the cycle in progress), the configuration, the listeners and validators,
/// the delta chain's counters and the metrics. Designed by the
/// implementation.
struct ProducerInner {}

impl Producer {
    /// Starts configuring a producer that publishes through `publisher`
    /// (Java's `HollowProducer.withPublisher`).
    pub fn builder(publisher: impl Publisher + 'static) -> ProducerBuilder {
        todo!()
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
        todo!()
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
        todo!()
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
    /// # Errors
    ///
    /// - [`Error::NoDataModel`] before the data model is initialized;
    /// - [`Error::RestoreVersion`] when the store does not reach `version`
    ///   exactly (Java restores the nearest version below it);
    /// - [`Error::Restore`] when retrieving or loading fails.
    ///
    /// Either way the producer is unchanged.
    pub fn restore(&mut self, version: i64, retriever: &dyn BlobRetriever) -> Result<(), Error> {
        todo!()
    }

    /// Restores the producer to `state`, already loaded (a consumer's
    /// [`Bundle::state`](crate::consumer::Bundle::state), or a snapshot read
    /// by hand), as version `version`: Go's `RestoreState`. `state` is
    /// shared, not copied, and stays usable.
    ///
    /// # Errors
    ///
    /// [`Error::NoDataModel`], and [`Error::Write`] when the state cannot
    /// be restored (see [`WriteState::restore_from`]).
    pub fn restore_from_state(&mut self, version: i64, state: &ReadState) -> Result<(), Error> {
        todo!()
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
    /// producer boxes into [`Error::Populate`]. A record not added again is
    /// removed from the new state.
    ///
    /// # Errors
    ///
    /// Any stage that fails fails the cycle: [`Error::Populate`],
    /// [`Error::Write`], [`Error::Stage`], [`Error::Publish`],
    /// [`Error::ReadBack`], [`Error::IntegrityCheck`],
    /// [`Error::Validation`], [`Error::Announce`]. The producer then
    /// discards the cycle's records, withdraws the blobs it published unless
    /// announcing failed (see [`Publisher::withdraw`]), and stays on the last
    /// announced state, from which the next cycle continues the delta chain.
    /// Listeners are told of the failure.
    pub fn run_cycle<F, E>(&mut self, populate: F) -> Result<Option<i64>, Error>
    where
        F: FnOnce(&Cycle<'_>) -> Result<(), E>,
        E: Into<Box<dyn error::Error + Send + Sync>>,
    {
        todo!()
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
        todo!()
    }

    /// The version of the last announced (or restored) state, `None` before
    /// the first.
    pub fn version(&self) -> Option<i64> {
        todo!()
    }

    /// The read state of the last announced (or restored) version, `None`
    /// before the first: what consumers of that version hold. Cheap to clone
    /// and immutable; a validator or a test reads it like any read state.
    pub fn read_state(&self) -> Option<&ReadState> {
        todo!()
    }

    /// The write state cycles populate (Java's `getWriteEngine`): to pin a
    /// type's shard count before initializing the data model
    /// ([`WriteState::add_type_with_shards`]), or set header tags. Cycle-level
    /// operations are the producer's own.
    pub fn write_state(&self) -> &WriteState {
        todo!()
    }

    /// The producer's running metrics (Java's `getMetrics`), as the metrics
    /// collector last received them.
    pub fn metrics(&self) -> Metrics {
        todo!()
    }

    /// Registers a listener, told of every stage from now on, after the
    /// listeners registered before it (Java's `addListener`). Returns the id
    /// that removes it.
    pub fn add_listener(&mut self, listener: impl Listener + 'static) -> ListenerId {
        todo!()
    }

    /// Registers a validator, run in every cycle from the next one on, after
    /// the validators registered before it (Java's `addListener` with a
    /// `ValidatorListener`). A validator that is also a listener
    /// ([`Validator::listener`]) is told of every stage too. Returns the id
    /// that removes it.
    pub fn add_validator(&mut self, validator: impl Validator + 'static) -> ListenerId {
        todo!()
    }

    /// Unregisters the listener or validator `id` names (Java's
    /// `removeListener`). Returns whether it was registered.
    pub fn remove_listener(&mut self, id: ListenerId) -> bool {
        todo!()
    }
}

impl fmt::Debug for Producer {
    /// The version, the configuration and the write state's summary.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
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

/// The configuration collected so far. Designed by the implementation.
struct BuilderInner {}

impl ProducerBuilder {
    /// Announces each version through `announcer` once it is validated.
    /// Without one, versions are published but never announced, and
    /// consumers find them only by asking the blob store for the newest.
    pub fn announcer(self, announcer: impl Announcer + 'static) -> ProducerBuilder {
        todo!()
    }

    /// Registers a listener for the producer's whole life.
    pub fn listener(self, listener: impl Listener + 'static) -> ProducerBuilder {
        todo!()
    }

    /// Registers a validator for the producer's whole life.
    pub fn validator(self, validator: impl Validator + 'static) -> ProducerBuilder {
        todo!()
    }

    /// Stages blobs through `stager` instead of the default, a
    /// [`FilesystemBlobStager`](super::FilesystemBlobStager) in
    /// [`std::env::temp_dir`].
    pub fn blob_stager(self, stager: impl BlobStager + 'static) -> ProducerBuilder {
        todo!()
    }

    /// Compresses every blob with `compressor`, and decompresses the blobs
    /// it reads back and restores from. Consumers need the same one. The
    /// default stores blobs as they are.
    pub fn compressor(self, compressor: impl Compressor + 'static) -> ProducerBuilder {
        todo!()
    }

    /// Mints versions with `minter` instead of the default
    /// [`VersionMinterWithCounter`](super::VersionMinterWithCounter).
    pub fn version_minter(self, minter: impl VersionMinter + 'static) -> ProducerBuilder {
        todo!()
    }

    /// Publishes a snapshot every `states + 1` states of a delta chain (and
    /// for its first state), and only a delta and reverse delta for the
    /// others. The default, `0`, publishes a snapshot for every state, as
    /// Java's does. A consumer that starts between two snapshots loads the
    /// one before the announced version and follows the deltas from there.
    pub fn num_states_between_snapshots(self, states: u32) -> ProducerBuilder {
        todo!()
    }

    /// Sets the size each shard of a type should stay under: 16 MiB by
    /// default, as in Java (see
    /// [`WriteState::set_target_max_type_shard_size`]).
    pub fn target_max_type_shard_size(self, bytes: u64) -> ProducerBuilder {
        todo!()
    }

    /// Lets each cycle double or halve a type's shard count to keep its
    /// shards near the target size (Java's `withTypeResharding`,
    /// experimental; see [`WriteState::set_type_resharding`]). It requires
    /// the integrity check.
    pub fn type_resharding(self, allow: bool) -> ProducerBuilder {
        todo!()
    }

    /// Turns the integrity check on (the default) or off (Java's
    /// `noIntegrityCheck`): after publishing, the producer reads the new
    /// state back from its snapshot (or the previous state with the delta
    /// applied, when no snapshot is due), applies the reverse delta, and
    /// compares checksums ([`ReadState::checksum_with_common_schemas`]).
    pub fn integrity_check(self, enabled: bool) -> ProducerBuilder {
        todo!()
    }

    /// Consults `skip` at the start of every cycle's validation: when it
    /// returns `true`, no validator runs and no validation event is sent for
    /// that cycle (Java's `withSkipValidation`): an operational switch to
    /// publish an intended large change.
    pub fn skip_validation(
        self,
        skip: impl Fn() -> bool + Send + Sync + 'static,
    ) -> ProducerBuilder {
        todo!()
    }

    /// Passes the producer's [`Metrics`] to `collector` after every cycle
    /// (Java's `withMetricsCollector`).
    pub fn metrics_collector(self, collector: impl MetricsCollector + 'static) -> ProducerBuilder {
        todo!()
    }

    /// The producer, with an empty data model and no state.
    ///
    /// # Errors
    ///
    /// [`Error::Config`] for type resharding without the integrity check.
    pub fn build(self) -> Result<Producer, Error> {
        todo!()
    }

    /// An incremental producer with this configuration (Java's
    /// `buildIncremental`).
    ///
    /// # Errors
    ///
    /// As [`build`](ProducerBuilder::build).
    pub fn build_incremental(self) -> Result<IncrementalProducer, Error> {
        todo!()
    }
}

impl fmt::Debug for ProducerBuilder {
    /// The configuration, without the trait objects' contents.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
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
pub struct ListenerId(u64);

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
