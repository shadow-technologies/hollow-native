// SPDX-License-Identifier: Apache-2.0

//! What a consumer publishes per version, and the values attached to it.

use std::any::Any;
use std::error;
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use super::Error;
use crate::read::ReadState;

/// One published version: its number, its state, and the value of every
/// attachment built for that state. What [`Consumer::current`](super::Consumer::current)
/// returns, in an [`Arc`].
///
/// A bundle is immutable and `Send + Sync`. A reader takes one per unit of
/// work and reads everything through it: the state and its attachments
/// always belong to the same version, however the consumer has moved on.
///
/// A bundle held keeps its version in memory (and, through its state, the
/// record of the deltas applied since, so that two bundles can be compared
/// with [`ReadState::changes_since`]). This is how a version is *held*
/// (Java's `holdVersion`): keep the `Arc` as long as the version is needed.
pub struct Bundle {
    version: Option<i64>,
    state: ReadState,
    attachments: Box<[Slot]>,
}

/// The value of one attachment in a bundle: the registration it belongs
/// to, and the value or the error of building it. Designed by the
/// implementation.
struct Slot {
    registration: u64,
    value: Result<Box<dyn Any + Send + Sync>, Arc<dyn error::Error + Send + Sync>>,
}

impl Bundle {
    /// The version, or `None` for a consumer that has loaded nothing (or
    /// refreshed to an empty announcement).
    pub fn version(&self) -> Option<i64> {
        self.version
    }

    /// The state of this version.
    pub fn state(&self) -> &ReadState {
        &self.state
    }

    /// The value of `attachment` for this version, built for
    /// [`state`](Bundle::state). O(1): an index into the bundle and a type
    /// check.
    ///
    /// # Errors
    ///
    /// - [`Error::AttachmentFailed`] when building (or updating) the value
    ///   for this version failed; the error is the builder's.
    /// - [`Error::NotAttached`] when this bundle carries no value for it:
    ///   it was published before the attachment was registered, by another
    ///   consumer, or before the consumer loaded any version.
    pub fn get<T: Send + Sync + 'static>(&self, attachment: &Attachment<T>) -> Result<&T, Error> {
        todo!()
    }
}

impl fmt::Debug for Bundle {
    /// The version, the state's summary and the number of attachments.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// The handle of a value attached to a consumer ([`Consumer::attach`](super::Consumer::attach)),
/// typed by the value: [`Bundle::get`] returns a `&T`.
///
/// A handle is cheap to clone and `Send + Sync`; keep it where the code
/// that reads bundles can reach it, typically next to the consumer. When
/// every clone is dropped, the consumer stops building the value (Java's
/// `detachFromDeltaUpdates`); bundles already published keep theirs.
pub struct Attachment<T> {
    registration: Arc<Registration>,
    value: PhantomData<fn() -> T>,
}

/// What a consumer needs to build an attachment, owned by the handles and
/// seen weakly by the consumer. Designed by the implementation.
struct Registration {}

impl<T> Clone for Attachment<T> {
    fn clone(&self) -> Attachment<T> {
        Attachment {
            registration: Arc::clone(&self.registration),
            value: PhantomData,
        }
    }
}

impl<T> fmt::Debug for Attachment<T> {
    /// The registration's identity and the value's type name.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// How to build a value from a state, and update it from one version to
/// the next: what [`Consumer::attach`](super::Consumer::attach) registers.
///
/// The consumer calls [`build`](Attach::build) for the first version it
/// publishes after the value is attached, and for any version whose
/// previous bundle has no value of it (the previous build failed); for
/// every other version it calls [`update`](Attach::update) with the
/// previous version's value. Both run on the refreshing thread, before the
/// bundle is published, in the order attachments were registered; neither
/// may call back into the consumer's refresh methods.
///
/// Any `Fn(&ReadState) -> Result<T, E>` closure implements it, building
/// from scratch every time. Implement it on a type of your own to update
/// incrementally; the typed views a derive macro generates do, reusing the
/// parts of the previous view whose types did not change
/// ([`TypeState::ptr_eq`](crate::read::TypeState::ptr_eq)).
///
/// ```no_run
/// use std::sync::Arc;
///
/// use hollow_native::consumer::Attach;
/// use hollow_native::read::{self, Column, ObjectState, ReadState};
///
/// /// The columns of `Movie` that requests read.
/// struct MovieView {
///     movies: Arc<ObjectState>,
///     title: Column<str>,
/// }
///
/// struct Movies;
///
/// impl Attach for Movies {
///     type Value = MovieView;
///     type Error = read::Error;
///
///     fn build(&self, state: &ReadState) -> Result<MovieView, read::Error> {
///         let movies = state.type_state("Movie").and_then(|t| t.as_object()).ok_or(
///             read::Error::NoSuchField { type_name: "Movie".into(), field: "title".into() },
///         )?;
///         Ok(MovieView { movies: Arc::clone(movies), title: Column::new(movies, "title")? })
///     }
///
///     fn update(&self, previous: &MovieView, _: &ReadState, state: &ReadState) -> Result<MovieView, read::Error> {
///         match state.type_state("Movie").and_then(|t| t.as_object()) {
///             // Movie did not change: keep the columns.
///             Some(movies) if Arc::ptr_eq(movies, &previous.movies) => Ok(MovieView {
///                 movies: Arc::clone(movies),
///                 title: previous.title.clone(),
///             }),
///             _ => self.build(state),
///         }
///     }
/// }
/// ```
pub trait Attach: Send + Sync + 'static {
    /// The value attached: what [`Bundle::get`] returns.
    type Value: Send + Sync + 'static;
    /// Why the value could not be built. A bundle keeps it, shared, for
    /// [`Bundle::get`] to return in [`Error::AttachmentFailed`].
    type Error: Into<Box<dyn error::Error + Send + Sync>>;

    /// Builds the value for `state`.
    ///
    /// # Errors
    ///
    /// Any: the version is published without the value, and
    /// [`Bundle::get`] reports the error for it.
    fn build(&self, state: &ReadState) -> Result<Self::Value, Self::Error>;

    /// Builds the value for `state` from `previous`, the value built for
    /// `previous_state`, the state of the bundle published before. The
    /// default builds from scratch.
    ///
    /// `state` usually descends from `previous_state` by deltas
    /// ([`ReadState::changes_since`] says what changed), but after a double
    /// snapshot it does not, and the two states' ordinals are unrelated.
    ///
    /// # Errors
    ///
    /// As [`build`](Attach::build).
    fn update(
        &self,
        previous: &Self::Value,
        previous_state: &ReadState,
        state: &ReadState,
    ) -> Result<Self::Value, Self::Error> {
        self.build(state)
    }
}

impl<F, T, E> Attach for F
where
    F: Fn(&ReadState) -> Result<T, E> + Send + Sync + 'static,
    T: Send + Sync + 'static,
    E: Into<Box<dyn error::Error + Send + Sync>>,
{
    type Value = T;
    type Error = E;

    fn build(&self, state: &ReadState) -> Result<T, E> {
        self(state)
    }
}
