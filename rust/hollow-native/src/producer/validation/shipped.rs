// SPDX-License-Identifier: Apache-2.0

//! The validators Java's producer ships.

use std::fmt;

use super::{ValidationResult, Validator};
use crate::model::{HollowType, Model};
use crate::producer::{Listener, ProducedState, Producer};

/// Fails a cycle in which two or more records of a type share a primary key
/// (or the values of given field paths): Java's
/// `DuplicateDataDetectionValidator`, named
/// `com.netflix.hollow.api.producer.validation.DuplicateDataDetectionValidator_<type>`.
///
/// It reports at most ten duplicate keys, with their counts, in ordinal
/// order. By default it indexes the whole type every cycle; in
/// [incremental](DuplicateDataDetectionValidator::incremental) mode it
/// keeps an index between cycles (following them as a
/// [`Listener`]) and checks only the records a cycle adds.
pub struct DuplicateDataDetectionValidator {
    inner: DuplicateInner,
}

/// The type, the field paths, the incremental switch and index. Designed
/// by the implementation.
struct DuplicateInner {}

impl DuplicateDataDetectionValidator {
    /// Checks `type_name` by the primary key its schema declares (Java's
    /// constructor with a type name).
    pub fn new(type_name: impl Into<String>) -> Self {
        todo!()
    }

    /// Checks by `field_paths` instead of the primary key (Java's
    /// constructor with field paths).
    pub fn field_paths<I>(self, field_paths: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<String>,
    {
        todo!()
    }

    /// Keeps an index between cycles when `enabled` returns `true`
    /// (consulted at the start of every cycle), so that a cycle costs time
    /// in proportion to its changes rather than to the type (Go's
    /// `WithIncremental`).
    pub fn incremental(self, enabled: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        todo!()
    }

    /// Registers a validator for every type of the producer's data model
    /// that declares a primary key (Java's
    /// `addValidatorsForSchemaWithPrimaryKey`), and returns how many.
    pub fn add_for_primary_keys(producer: &mut Producer) -> usize {
        todo!()
    }
}

impl Validator for DuplicateDataDetectionValidator {
    fn name(&self) -> &str {
        todo!()
    }

    fn validate(&self, produced: &ProducedState<'_>) -> super::ValidationResult {
        todo!()
    }

    /// Itself, in incremental mode, to keep its index in step with the
    /// announced state.
    fn listener(&self) -> Option<&dyn Listener> {
        todo!()
    }
}

impl Listener for DuplicateDataDetectionValidator {}

impl fmt::Debug for DuplicateDataDetectionValidator {
    /// The type and the field paths.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// Fails a cycle in which a record has a null primary key field, or a null
/// reference on the way to one, so that it cannot be found by its key:
/// Java's `NullPrimaryKeyFieldValidator`, named
/// `com.netflix.hollow.api.producer.validation.NullPrimaryKeyFieldValidator_<type>`.
/// It reports at most a hundred records.
#[derive(Debug)]
pub struct NullPrimaryKeyFieldValidator {
    type_name: String,
    name: String,
}

impl NullPrimaryKeyFieldValidator {
    /// Checks `type_name`, by the primary key its schema declares.
    pub fn new(type_name: impl Into<String>) -> Self {
        todo!()
    }
}

impl Validator for NullPrimaryKeyFieldValidator {
    fn name(&self) -> &str {
        &self.name
    }

    fn validate(&self, produced: &ProducedState<'_>) -> ValidationResult {
        todo!()
    }
}

/// Fails a cycle in which a type has fewer records than a threshold: Java's
/// `MinimumRecordCountValidator`, named
/// `MinimumRecordCountValidator_<type>`.
pub struct MinimumRecordCountValidator {
    inner: ThresholdInner<usize>,
}

/// A type name and a threshold, fixed or read at every validation.
/// Designed by the implementation.
struct ThresholdInner<T> {
    threshold: std::marker::PhantomData<T>,
}

impl MinimumRecordCountValidator {
    /// Fails when `type_name` has fewer than `minimum` records.
    pub fn new(type_name: impl Into<String>, minimum: usize) -> Self {
        todo!()
    }

    /// Reads the minimum from `minimum` at every validation; `None` skips
    /// the check (Go's `NewDynamicMinimumRecordCountValidator`, Java's
    /// `Supplier` constructor).
    pub fn dynamic(
        type_name: impl Into<String>,
        minimum: impl Fn() -> Option<usize> + Send + Sync + 'static,
    ) -> Self {
        todo!()
    }
}

impl Validator for MinimumRecordCountValidator {
    fn name(&self) -> &str {
        todo!()
    }

    fn validate(&self, produced: &ProducedState<'_>) -> ValidationResult {
        todo!()
    }
}

impl fmt::Debug for MinimumRecordCountValidator {
    /// The type.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// Fails a cycle in which a type's record count changed, either way, by
/// more than a percentage of the previous count: Java's
/// `RecordCountVarianceValidator`, named
/// `com.netflix.hollow.api.producer.validation.RecordCountVarianceValidator_<type>`.
/// It passes on the first cycle of a delta chain.
pub struct RecordCountVarianceValidator {
    inner: ThresholdInner<f32>,
}

impl RecordCountVarianceValidator {
    /// Fails when `type_name`'s count changes by more than
    /// `allowable_variance_percent` percent (`50.0` for half).
    pub fn new(type_name: impl Into<String>, allowable_variance_percent: f32) -> Self {
        todo!()
    }

    /// Reads the percentage from `allowable_variance_percent` at every
    /// validation; `None` skips the check.
    pub fn dynamic(
        type_name: impl Into<String>,
        allowable_variance_percent: impl Fn() -> Option<f32> + Send + Sync + 'static,
    ) -> Self {
        todo!()
    }
}

impl Validator for RecordCountVarianceValidator {
    fn name(&self) -> &str {
        todo!()
    }

    fn validate(&self, produced: &ProducedState<'_>) -> ValidationResult {
        todo!()
    }
}

impl fmt::Debug for RecordCountVarianceValidator {
    /// The type.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// The largest fractions of a type's previous record count a cycle may
/// remove, add and update, each exclusive, read at every validation (Java's
/// `RecordCountPercentChangeValidator.Threshold`): `0.01` is 1%. A
/// threshold not set is not checked.
#[derive(Default)]
#[must_use]
pub struct PercentChangeThreshold {
    removed: Option<Box<dyn Fn() -> f32 + Send + Sync>>,
    added: Option<Box<dyn Fn() -> f32 + Send + Sync>>,
    updated: Option<Box<dyn Fn() -> f32 + Send + Sync>>,
}

impl PercentChangeThreshold {
    /// No threshold.
    pub fn new() -> Self {
        PercentChangeThreshold::default()
    }

    /// The fraction of records a cycle may remove, between 0 and 1.
    pub fn removed(mut self, fraction: impl Fn() -> f32 + Send + Sync + 'static) -> Self {
        self.removed = Some(Box::new(fraction));
        self
    }

    /// The fraction of records a cycle may add, at least 0.
    pub fn added(mut self, fraction: impl Fn() -> f32 + Send + Sync + 'static) -> Self {
        self.added = Some(Box::new(fraction));
        self
    }

    /// The fraction of records a cycle may update (remove and add with the
    /// same primary key), between 0 and 1.
    pub fn updated(mut self, fraction: impl Fn() -> f32 + Send + Sync + 'static) -> Self {
        self.updated = Some(Box::new(fraction));
        self
    }
}

impl fmt::Debug for PercentChangeThreshold {
    /// Which thresholds are set, and their current values.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// Fails a cycle whose added, removed or updated records of a type make up
/// as large a fraction of the previous count as a threshold, or more:
/// Java's `RecordCountPercentChangeValidator`, named
/// `com.netflix.hollow.api.producer.validation.RecordCountPercentChangeValidator_<type>`.
/// A record is updated when the cycle removed one and added one with the
/// same primary key; it then counts as neither added nor removed. The type
/// must have a primary key. It passes when the previous cycle had no record
/// of the type.
#[derive(Debug)]
pub struct RecordCountPercentChangeValidator {
    type_name: String,
    threshold: PercentChangeThreshold,
}

impl RecordCountPercentChangeValidator {
    /// Checks `type_name` against `threshold`.
    ///
    /// # Errors
    ///
    /// When a threshold's current value is out of range, as Java's
    /// `Threshold` builder refuses it; the message is Java's.
    pub fn new(
        type_name: impl Into<String>,
        threshold: PercentChangeThreshold,
    ) -> Result<Self, String> {
        todo!()
    }
}

impl Validator for RecordCountPercentChangeValidator {
    fn name(&self) -> &str {
        todo!()
    }

    fn validate(&self, produced: &ProducedState<'_>) -> ValidationResult {
        todo!()
    }
}

/// Runs a function on the previous and new versions of every record of `T`
/// that a cycle modified (removed and added again with the same primary
/// key), and fails the cycle when it returns `false` for one: Java's
/// `ObjectModificationValidator`, named `ObjectModificationValidator_<type>`.
///
/// The records are read through `T`'s typed view, bound to the previous and
/// the new state: the function compares two handles.
///
/// ```ignore
/// let year_unchanged = ObjectModificationValidator::new(
///     Model::<Movie>::new()?,
///     |old: MovieRef<'_>, new: MovieRef<'_>| old.release_year() == new.release_year(),
/// );
/// ```
pub struct ObjectModificationValidator<T: HollowType, F> {
    model: Model<T>,
    filter: F,
    name: String,
}

impl<T, F> ObjectModificationValidator<T, F>
where
    T: HollowType,
    F: for<'a> Fn(T::Value<'a>, T::Value<'a>) -> bool + Send + Sync,
{
    /// Validates the modified records of `model`'s type with `filter`, which
    /// returns whether a modification is acceptable.
    pub fn new(model: Model<T>, filter: F) -> Self {
        todo!()
    }
}

impl<T, F> Validator for ObjectModificationValidator<T, F>
where
    T: HollowType,
    F: for<'a> Fn(T::Value<'a>, T::Value<'a>) -> bool + Send + Sync,
{
    fn name(&self) -> &str {
        &self.name
    }

    fn validate(&self, produced: &ProducedState<'_>) -> ValidationResult {
        todo!()
    }
}

impl<T: HollowType, F> fmt::Debug for ObjectModificationValidator<T, F> {
    /// The validator's name.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ObjectModificationValidator")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}
