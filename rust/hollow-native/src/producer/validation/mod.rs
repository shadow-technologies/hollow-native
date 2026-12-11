// SPDX-License-Identifier: Apache-2.0

//! Validating a state before it is announced: the [`Validator`] trait,
//! Java's result model, and the validators Java's producer ships (Java's
//! package `com.netflix.hollow.api.producer.validation`).
//!
//! Validators run after a cycle's blobs are published and its integrity
//! checked, and before the version is announced, in registration order;
//! every one runs even after one has failed, so that a cycle reports all
//! its problems at once. A result that is not [passed](Outcome::Passed)
//! fails the cycle with [`Error::Validation`](super::Error::Validation),
//! which holds every result.
//!
//! # Writing a validator
//!
//! ```no_run
//! use hollow_native::producer::ProducedState;
//! use hollow_native::producer::validation::{ValidationResult, Validator};
//!
//! /// Fails a cycle whose state has no `Movie` at all.
//! struct HasMovies;
//!
//! impl Validator for HasMovies {
//!     fn name(&self) -> &str {
//!         "HasMovies"
//!     }
//!
//!     fn validate(&self, produced: &ProducedState<'_>) -> ValidationResult {
//!         let result = ValidationResult::builder(self.name());
//!         match produced.state.type_state("Movie") {
//!             Some(movies) if !movies.populated_ordinals().is_empty() => result
//!                 .detail("count", movies.populated_ordinals().len())
//!                 .passed(),
//!             _ => result.failed("no movies"),
//!         }
//!     }
//! }
//! ```
//!
//! A validator that panics is reported as an [`Outcome::Error`] result
//! holding the panic's message, as Java reports a validator that throws
//! (when the program unwinds on panic).
//!
//! # The shipped validators
//!
//! They pass and fail where Java's do and report the same names, messages
//! and details, so alerts keyed on them work for either implementation.
//!
//! | Validator | Fails a cycle when |
//! | --- | --- |
//! | [`DuplicateDataDetectionValidator`] | Two or more records of a type share a primary key (or the values of given field paths). |
//! | [`NullPrimaryKeyFieldValidator`] | A record has a null primary key field, or a null reference on the way to one. |
//! | [`MinimumRecordCountValidator`] | A type has fewer records than a threshold. |
//! | [`RecordCountVarianceValidator`] | A type's record count changes by more than a percentage since the previous cycle. |
//! | [`RecordCountPercentChangeValidator`] | The records a cycle adds, removes or updates exceed fractions of the previous count. |
//! | [`ObjectModificationValidator`] | A function rejects the previous and new versions of a modified record. |
//!
//! The validators that compare a state with the previous one pass on the
//! first cycle of a delta chain, when there is nothing to compare with.
//! Thresholds given as functions are called at every validation, on the
//! cycle's thread, so that they can come from live configuration.
//!
//! # Coming from Java
//!
//! | Java | Rust |
//! | --- | --- |
//! | `ValidatorListener` (`getName`, `onValidate`) | [`Validator`] (`name`, `validate`) |
//! | `ValidationResult`, `ValidationResult.from(v)...passed()` | [`ValidationResult`], [`ValidationResult::builder`] |
//! | `ValidationResultType` | [`Outcome`] |
//! | `ValidationStatus`, `ValidationStatusException` | [`ValidationStatus`], [`Error::Validation`](super::Error::Validation) |
//! | `ValidationStatusListener` | [`Listener::validation_started`], [`Listener::validation_completed`] |
//! | a validator that also implements listener interfaces | [`Validator::listener`] |

use std::collections::BTreeMap;
use std::sync::Arc;
use std::{error, fmt};

use super::{Listener, ProducedState};

mod javafmt;
mod shipped;
#[cfg(test)]
mod tests;

pub use shipped::{
    DuplicateDataDetectionValidator, MinimumRecordCountValidator, NullPrimaryKeyFieldValidator,
    ObjectModificationValidator, PercentChangeThreshold, RecordCountPercentChangeValidator,
    RecordCountVarianceValidator,
};

/// Checks a state before it is announced: Java's `ValidatorListener`.
///
/// Register one with [`ProducerBuilder::validator`](super::ProducerBuilder::validator)
/// or [`Producer::add_validator`](super::Producer::add_validator). It runs
/// on the cycle's thread, after the validators registered before it. The
/// state it is given is the producer's: it may clone it (a read state is a
/// cheap, immutable value) but sees the next cycle's only in the next call.
pub trait Validator: Send + Sync {
    /// The validator's name, which its results carry: it should identify
    /// the validator and what it checks, so that two instances for two
    /// types report different names (Java's `getName`).
    fn name(&self) -> &str;

    /// Checks `produced`, the state the cycle produced, and says whether it
    /// may be announced (Java's `onValidate`).
    fn validate(&self, produced: &ProducedState<'_>) -> ValidationResult;

    /// The listener this validator also is, if any: the producer tells it
    /// of every stage, as Java tells a validator that implements listener
    /// interfaces. A validator that keeps state between cycles (the
    /// duplicate detector's incremental mode) follows the cycles this way.
    /// The default is none.
    fn listener(&self) -> Option<&dyn Listener> {
        None
    }
}

/// A shared validator is a validator.
impl<V: Validator + ?Sized> Validator for Arc<V> {
    fn name(&self) -> &str {
        (**self).name()
    }

    fn validate(&self, produced: &ProducedState<'_>) -> ValidationResult {
        (**self).validate(produced)
    }

    fn listener(&self) -> Option<&dyn Listener> {
        (**self).listener()
    }
}

/// A validator from a function: named `name`, it passes when `check`
/// returns `Ok` and fails with the error's text as its message otherwise
/// (Go's `NamedValidator`).
///
/// ```no_run
/// use hollow_native::producer::validation;
///
/// let has_movies = validation::from_fn("HasMovies", |produced| {
///     match produced.state.type_state("Movie") {
///         Some(movies) if !movies.populated_ordinals().is_empty() => Ok(()),
///         _ => Err("no movies"),
///     }
/// });
/// ```
pub fn from_fn<F, E>(name: impl Into<String>, check: F) -> impl Validator
where
    F: Fn(&ProducedState<'_>) -> Result<(), E> + Send + Sync,
    E: fmt::Display,
{
    FnValidator {
        name: name.into(),
        check,
    }
}

/// The validator [`from_fn`] returns.
struct FnValidator<F> {
    name: String,
    check: F,
}

impl<F, E> Validator for FnValidator<F>
where
    F: Fn(&ProducedState<'_>) -> Result<(), E> + Send + Sync,
    E: fmt::Display,
{
    fn name(&self) -> &str {
        &self.name
    }

    fn validate(&self, produced: &ProducedState<'_>) -> ValidationResult {
        match (self.check)(produced) {
            Ok(()) => ValidationResult::builder(&*self.name).passed(),
            Err(err) => ValidationResult::builder(&*self.name).failed(err.to_string()),
        }
    }
}

/// Whether a validation passed (Java's `ValidationResultType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Outcome {
    /// The state passed the check.
    Passed,
    /// The state failed the check.
    Failed,
    /// The validator could not perform its check (it hit an unexpected
    /// error, or panicked).
    Error,
}

impl fmt::Display for Outcome {
    /// Java's name: `PASSED`, `FAILED` or `ERROR`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Outcome::Passed => "PASSED",
            Outcome::Failed => "FAILED",
            Outcome::Error => "ERROR",
        })
    }
}

/// The result of one validator: Java's `ValidationResult`. Build one with
/// [`ValidationResult::builder`].
#[derive(Clone, Debug)]
pub struct ValidationResult {
    outcome: Outcome,
    name: String,
    message: Option<String>,
    details: BTreeMap<String, String>,
    error: Option<Arc<dyn error::Error + Send + Sync>>,
}

impl ValidationResult {
    /// Starts a result for the validator named `name` (Java's
    /// `ValidationResult.from(name)`).
    pub fn builder(name: impl Into<String>) -> ValidationResultBuilder {
        ValidationResultBuilder {
            name: name.into(),
            details: BTreeMap::new(),
        }
    }

    /// Whether the validation passed, failed, or could not be performed.
    pub fn outcome(&self) -> Outcome {
        self.outcome
    }

    /// Whether the validation passed (Java's `isPassed`).
    pub fn is_passed(&self) -> bool {
        self.outcome == Outcome::Passed
    }

    /// The validator's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The message, if any; a pass may have none (Java's `null`).
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    /// Named values that help whoever investigates the result, by name.
    pub fn details(&self) -> &BTreeMap<String, String> {
        &self.details
    }

    /// The error of a result that could not be performed (Java's
    /// `getThrowable`).
    pub fn error(&self) -> Option<&(dyn error::Error + Send + Sync + 'static)> {
        self.error.as_deref()
    }
}

impl fmt::Display for ValidationResult {
    /// As Java's `ValidationResult.toString`, details in name order:
    /// `ValidationResult[name="..." result=FAILED message="..." details={...} throwable=null ]`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "ValidationResult[name=\"{}\" result={} ",
            self.name, self.outcome
        )?;
        match &self.message {
            Some(message) => write!(f, "message=\"{message}\" ")?,
            None => f.write_str("message=null ")?,
        }
        f.write_str("details={")?;
        for (i, (name, value)) in self.details.iter().enumerate() {
            if i > 0 {
                f.write_str(", ")?;
            }
            write!(f, "{name}={value}")?;
        }
        f.write_str("} throwable=")?;
        match &self.error {
            Some(err) => write!(f, "{err}")?,
            None => f.write_str("null")?,
        }
        f.write_str(" ]")
    }
}

/// Builds a [`ValidationResult`] (Java's `ValidationResultBuilder`): add
/// details, then finish with [`passed`](ValidationResultBuilder::passed),
/// [`failed`](ValidationResultBuilder::failed) or
/// [`error`](ValidationResultBuilder::error).
#[derive(Clone, Debug)]
#[must_use = "a builder does nothing until passed, failed or error is called"]
pub struct ValidationResultBuilder {
    name: String,
    details: BTreeMap<String, String>,
}

impl ValidationResultBuilder {
    /// Adds a named value (Java's `detail`), written with its `Display`.
    pub fn detail(mut self, name: impl Into<String>, value: impl fmt::Display) -> Self {
        self.details.insert(name.into(), value.to_string());
        self
    }

    /// A passed result without a message (Java's `passed()`).
    pub fn passed(self) -> ValidationResult {
        self.finish(Outcome::Passed, None, None)
    }

    /// A passed result with a message (Java's `passed(message)`).
    pub fn passed_with(self, message: impl Into<String>) -> ValidationResult {
        self.finish(Outcome::Passed, Some(message.into()), None)
    }

    /// A failed result (Java's `failed(message)`).
    pub fn failed(self, message: impl Into<String>) -> ValidationResult {
        self.finish(Outcome::Failed, Some(message.into()), None)
    }

    /// A result of a validator that could not perform its check (Java's
    /// `error(throwable)`); the message is the error's.
    pub fn error(self, error: impl Into<Box<dyn error::Error + Send + Sync>>) -> ValidationResult {
        let error: Arc<dyn error::Error + Send + Sync> = Arc::from(error.into());
        let message = error.to_string();
        self.finish(Outcome::Error, Some(message), Some(error))
    }

    fn finish(
        self,
        outcome: Outcome,
        message: Option<String>,
        error: Option<Arc<dyn error::Error + Send + Sync>>,
    ) -> ValidationResult {
        ValidationResult {
            outcome,
            name: self.name,
            message,
            details: self.details,
            error,
        }
    }
}

/// The results of every validator of a cycle (Java's `ValidationStatus`),
/// in registration order: what
/// [`Listener::validation_completed`]
/// receives, and what [`Error::Validation`](super::Error::Validation)
/// holds.
#[derive(Clone, Debug, Default)]
pub struct ValidationStatus {
    results: Vec<ValidationResult>,
}

impl ValidationStatus {
    /// A status of `results`.
    pub fn new(results: Vec<ValidationResult>) -> ValidationStatus {
        ValidationStatus { results }
    }

    /// Whether every result passed (Java's `passed`); a status without
    /// results passes.
    pub fn passed(&self) -> bool {
        self.results.iter().all(ValidationResult::is_passed)
    }

    /// The results, in the order the validators ran.
    pub fn results(&self) -> &[ValidationResult] {
        &self.results
    }
}

impl fmt::Display for ValidationStatus {
    /// Java's `ValidationStatusException` message: the results that did not
    /// pass, one per line.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("one or more validations failed")?;
        for result in self.results.iter().filter(|r| !r.is_passed()) {
            write!(f, "\n{result}")?;
        }
        Ok(())
    }
}

/// A failed status is the error of the cycle it failed (Java's
/// `ValidationStatusException`).
impl error::Error for ValidationStatus {}
