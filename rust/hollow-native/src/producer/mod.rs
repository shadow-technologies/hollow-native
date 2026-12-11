// SPDX-License-Identifier: Apache-2.0

//! Producing a Hollow data set: Java's `HollowProducer`.
//!
//! A [`Producer`] turns each new version of a source of truth into blobs,
//! checks and validates them, publishes them to a blob store and announces
//! the version to consumers. An [`IncrementalProducer`] does the same from
//! changes keyed by primary key rather than complete states.
//!
//! **API draft.** The items of this module are declared and documented but
//! not implemented yet: their bodies panic with `todo!()`.
//!
//! # Starting points
//!
//! ```no_run
//! use hollow_native::producer::{FilesystemAnnouncer, FilesystemPublisher, Producer};
//! use hollow_native::schema;
//!
//! let mut producer = Producer::builder(FilesystemPublisher::new("/data/movies"))
//!     .announcer(FilesystemAnnouncer::new("/data/movies"))
//!     .build()?;
//! producer.initialize_data_model(&schema::parse_all("Movie @PrimaryKey(id) { long id; string title; }")?)?;
//! let movie = producer.write_state().object_type("Movie")?;
//! let version = producer.run_cycle(|cycle| {
//!     let mut writer = cycle.writer();
//!     writer.object(&movie).set_long(0, 1).set_str(1, "The Matrix").add()?;
//!     Ok::<(), hollow_native::write::Error>(())
//! })?;
//! println!("announced {version:?}");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! - [`Producer::builder`] takes a [`Publisher`], the interface to the blob
//!   store; [`FilesystemPublisher`] writes Hollow's filesystem layout and
//!   [`InMemoryPublisher`] keeps blobs in memory for tests. An
//!   [`Announcer`] tells consumers about new versions
//!   ([`FilesystemAnnouncer`]). Implement the traits for any other store.
//! - The data model is registered once: from schemas
//!   ([`initialize_data_model`](Producer::initialize_data_model)) or from
//!   Rust types that derive `Hollow`
//!   ([`initialize_data_model_for`](Producer::initialize_data_model_for)).
//! - A producer that restarts [restores](Producer::restore) the last
//!   announced version before its first cycle, so that consumers keep
//!   applying deltas rather than loading a new snapshot.
//! - [`Producer::run_cycle`] runs a cycle; its closure adds the complete new
//!   state through [`Cycle::writer`], from as many threads as it likes.
//! - [`Listener`]s are told of every stage; [`validation::Validator`]s
//!   decide whether a state may be announced.
//!
//! # A cycle
//!
//! A cycle runs Java's stages in order:
//!
//! 1. **Populate.** The [`VersionMinter`] mints the version, and the
//!    populate closure adds every record of the new state (an incremental
//!    cycle applies its changes to the previous state instead). When the
//!    state equals the previous one, the cycle ends here: nothing is
//!    published ("no delta"), and `run_cycle` returns the last announced
//!    version.
//! 2. **Publish.** The producer writes the state's header tags
//!    ([`header_tags`]), then stages ([`BlobStager`]), compresses
//!    ([`Compressor`](crate::blob::Compressor)) and publishes a header, the
//!    delta and reverse delta from the previous state, and a snapshot when
//!    one is due ([`ProducerBuilder::num_states_between_snapshots`]).
//! 3. **Integrity check.** It reads the new state back, applies the
//!    reverse delta to it, and checks by checksum that the delta leads from
//!    the previous state to the new one and the reverse delta back
//!    ([`ProducerBuilder::integrity_check`]).
//! 4. **Validate.** Each validator checks the new state.
//! 5. **Announce.** The [`Announcer`] makes the version available.
//!
//! When a stage fails, the cycle fails: the producer discards the cycle's
//! records, withdraws the blobs it published ([`Publisher::withdraw`])
//! unless announcing failed, and stays on the last announced state, from
//! which the next cycle continues the delta chain. Consumers never see a
//! failed cycle's version announced.
//!
//! # Threading
//!
//! Cycle-level methods take `&mut self`, so cycles, restores and
//! compactions run one at a time, and listeners and validators cannot call
//! back into the producer that runs them. The populate closure receives a
//! [`Cycle`] that is `Sync`: it may add from scoped threads, each through a
//! writer of its own, and they have all finished when it returns. Every
//! trait object the producer holds is `Send + Sync`, and so is the
//! producer.
//!
//! # Synchronous by design
//!
//! Blob I/O is [`std::io`], and cycles block the calling thread; there is
//! no async runtime and no hidden thread. An async program runs cycles on a
//! blocking thread, and adapts an async storage client by blocking on its
//! runtime inside the publisher.
//!
//! # Coming from Java
//!
//! | Java | Rust |
//! | --- | --- |
//! | `HollowProducer.withPublisher(p)...build()` | [`Producer::builder`]`(p)...`[`build()`](ProducerBuilder::build); see [`ProducerBuilder`] for every option |
//! | `...buildIncremental()`, `HollowProducer.Incremental` | [`build_incremental()`](ProducerBuilder::build_incremental), [`IncrementalProducer`] |
//! | `runCycle(state -> ...)`, `Populator`, `WriteState` | [`Producer::run_cycle`] with a closure over a [`Cycle`] |
//! | `WriteState.add(o)`, `getObjectMapper()` | [`Cycle::writer`] then [`Writer::add`](crate::write::Writer::add) |
//! | `WriteState.getStateEngine()`, `getPriorState()`, `getVersion()` | [`Cycle::state`], [`Cycle::prior_state`], [`Cycle::version`] |
//! | `initializeDataModel(Class...)`, `initializeDataModel(HollowSchema...)` | [`Producer::initialize_data_model_for`], [`Producer::initialize_data_model`] |
//! | `restore(version, retriever)` | [`Producer::restore`] (fails unless the store reaches the version), [`Producer::restore_from_state`] |
//! | `runCompactionCycle(CompactionConfig)` | [`Producer::run_compaction_cycle`] |
//! | `getWriteEngine()`, `getMetrics()` | [`Producer::write_state`], [`Producer::metrics`] |
//! | `addListener`, `removeListener` | [`Producer::add_listener`], [`Producer::add_validator`], [`Producer::remove_listener`] |
//! | `Incremental.runIncrementalCycle`, `IncrementalWriteState` | [`IncrementalProducer::run_cycle`], [`IncrementalCycle`] |
//! | `addOrModify`, `addIfAbsent`, `delete(obj)`, `delete(RecordPrimaryKey)` | [`Mutations`](crate::write::Mutations)' methods of the same names, and [`delete_key`](crate::write::Mutations::delete_key) |
//! | `Publisher`, `HollowFilesystemPublisher` | [`Publisher`], [`FilesystemPublisher`] |
//! | (none: Java leaves a failed cycle's blobs) | [`Publisher::withdraw`] |
//! | `Announcer`, `HollowFilesystemAnnouncer` | [`Announcer`], [`FilesystemAnnouncer`] |
//! | `BlobStager`, `HollowFilesystemBlobStager`, `HollowInMemoryBlobStager` | [`BlobStager`], [`FilesystemBlobStager`], [`InMemoryBlobStager`] |
//! | `HollowProducer.Blob`, `PublishArtifact`, `HeaderBlob` | [`StagedBlob`], identified by a [`Blob`](crate::blob::Blob) |
//! | `BlobCompressor` | [`Compressor`](crate::blob::Compressor) |
//! | `VersionMinter`, `VersionMinterWithCounter` | [`VersionMinter`], [`VersionMinterWithCounter`] |
//! | `HollowProducerListener`, `AbstractHollowProducerListener` and the stage listener interfaces | [`Listener`], whose methods all have empty defaults |
//! | `Status`, `ProducerStatus`, `RestoreStatus` | [`Status`], [`BlobStatus`], [`RestoreStatus`] |
//! | `HollowProducer.ReadState` | [`ProducedState`] |
//! | `ValidatorListener`, `ValidationResult`, `ValidationStatus`, the shipped validators | [`validation`] |
//! | `ChecksumValidationException`, `ValidationStatusException` | [`Error::IntegrityCheck`], [`Error::Validation`] |
//! | `HollowProducerMetrics`, `withMetricsCollector` | [`Metrics`], [`MetricsCollector`] |
//! | `VetoableListener`, `CycleSkipReason`, `SingleProducerEnforcer` | not ported: validators veto; one producer per namespace |

// The bodies of this module are `todo!()` until the producer is built:
// parameters and private fields are unused until then. This allowance goes
// away when the bodies arrive.
#![allow(
    unused_variables,
    dead_code,
    clippy::needless_pass_by_value,
    clippy::new_without_default
)]

mod cycle;
mod error;
mod incremental;
mod listener;
mod publish;
mod run;
pub mod validation;

pub use cycle::{
    Cycle, ListenerId, Metrics, MetricsCollector, ProducedState, Producer, ProducerBuilder,
};
pub use error::Error;
pub use incremental::{IncrementalCycle, IncrementalProducer};
pub use listener::{BlobStatus, Listener, RestoreStatus, Status};
pub use publish::{
    Announcer, BlobStager, FilesystemAnnouncer, FilesystemBlobStager, FilesystemPublisher,
    InMemoryBlobStager, InMemoryPublisher, Publisher, StagedBlob, VersionMinter,
    VersionMinterWithCounter,
};

/// The header tags a producer writes into every state it publishes, with
/// the names Java's `HollowStateEngine` and `HollowProducer` use. Consumers
/// read them with [`ReadState::header_tags`](crate::read::ReadState::header_tags).
pub mod header_tags {
    /// The state's version, in decimal.
    pub const TO_VERSION: &str = "hollow.blob.to.version";
    /// When the cycle started, in milliseconds since the Unix epoch.
    pub const CYCLE_START: &str = "hollow.metric.cycle.start";
    /// A hash of the data model's schemas, which a consumer compares to
    /// load a snapshot on a schema change
    /// ([`DoubleSnapshotConfig::double_snapshot_on_schema_change`](crate::consumer::DoubleSnapshotConfig::double_snapshot_on_schema_change)).
    pub const SCHEMA_HASH: &str = "hollow.schema.hash";
    /// `true` in the first state whose data model differs from the previous
    /// state's, absent otherwise.
    pub const SCHEMA_CHANGE: &str = "hollow.schema.changedFromPriorVersion";
    /// The number of the state in its delta chain, from 1 for the state that
    /// starts it.
    pub const DELTA_CHAIN_COUNTER: &str = "hollow.delta.chain.version.counter";
    /// Always `false`: Java's partitioned ordinal map is not ported.
    pub const PARTITIONED_ORDINAL_MAP: &str = "hollow.partitioned.ordinal.map";
    /// The types a resharding cycle resharded, with their shard counts
    /// before and after: `Movie:(2,4) Actor:(8,4)`.
    pub const TYPE_RESHARDING_INVOKED: &str = "hollow.type.resharding.invoked";
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod send_sync {
    use super::*;

    /// The producer and everything it holds or hands out is `Send + Sync`,
    /// and the traits are object safe.
    #[test]
    fn types_are_send_and_sync() {
        fn check<T: Send + Sync + ?Sized>() {}
        check::<Producer>();
        check::<IncrementalProducer>();
        check::<Cycle<'static>>();
        check::<IncrementalCycle<'static>>();
        check::<Error>();
        check::<dyn Publisher>();
        check::<dyn Announcer>();
        check::<dyn BlobStager>();
        check::<dyn StagedBlob>();
        check::<dyn VersionMinter>();
        check::<dyn Listener>();
        check::<dyn MetricsCollector>();
        check::<dyn validation::Validator>();
        check::<validation::ValidationStatus>();
        check::<InMemoryPublisher>();
    }
}
