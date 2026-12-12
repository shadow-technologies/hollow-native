// SPDX-License-Identifier: Apache-2.0

//! What a consumer publishes per version, and the values attached to it.

use std::any::Any;
use std::error;
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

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
    /// Indexed by a registration's slot; `None` where no attachment was
    /// built (a slot free when the bundle was published).
    attachments: Box<[Option<Slot>]>,
}

/// The value of one attachment in a bundle: the registration it belongs
/// to, and the value or the error of building it. Values are shared, so
/// that a bundle republished for the same version (an attachment added)
/// carries the others' values without rebuilding them.
#[derive(Clone)]
pub(super) struct Slot {
    pub(super) registration: u64,
    pub(super) value: SlotValue,
}

/// A built value, or why building it failed.
pub(super) type SlotValue = Result<Arc<dyn Any + Send + Sync>, Arc<dyn error::Error + Send + Sync>>;

impl Bundle {
    /// A bundle of `state` at `version` with `attachments`.
    pub(super) fn new(
        version: Option<i64>,
        state: ReadState,
        attachments: Box<[Option<Slot>]>,
    ) -> Bundle {
        Bundle {
            version,
            state,
            attachments,
        }
    }

    /// The values attached, by slot.
    pub(super) fn slots(&self) -> &[Option<Slot>] {
        &self.attachments
    }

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
        let registration = &attachment.registration;
        match self.attachments.get(registration.slot) {
            Some(Some(slot)) if slot.registration == registration.id => match &slot.value {
                Ok(value) => value.downcast_ref::<T>().ok_or(Error::NotAttached),
                Err(err) => Err(Error::AttachmentFailed {
                    version: self.version,
                    source: Arc::clone(err),
                }),
            },
            _ => Err(Error::NotAttached),
        }
    }
}

impl fmt::Debug for Bundle {
    /// The version, the state's summary and the number of attachments.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Bundle")
            .field("version", &self.version)
            .field("state", &self.state)
            .field("attachments", &self.attachments.iter().flatten().count())
            .finish()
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
/// seen weakly by the consumer: dropping the last handle drops it, and the
/// consumer stops building the value.
pub(super) struct Registration {
    /// Unique across every consumer of the process, so that a handle never
    /// reads the value of another registration that took its slot after it
    /// was dropped, or a slot of another consumer.
    pub(super) id: u64,
    /// The index of the value in every bundle that carries it.
    pub(super) slot: usize,
    pub(super) attach: Box<dyn ErasedAttach>,
}

impl Registration {
    /// A registration of `attach` in `slot`, with a new id.
    pub(super) fn new(slot: usize, attach: Box<dyn ErasedAttach>) -> Registration {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        Registration {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            slot,
            attach,
        }
    }
}

impl<T> Attachment<T> {
    /// The handle of `registration`.
    pub(super) fn new(registration: Arc<Registration>) -> Attachment<T> {
        Attachment {
            registration,
            value: PhantomData,
        }
    }
}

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
        f.debug_struct("Attachment")
            .field("registration", &self.registration.id)
            .field("value", &std::any::type_name::<T>())
            .finish()
    }
}

/// How to build a value from a state, and update it from one version to
/// the next: what [`Consumer::attach`](super::Consumer::attach) registers.
///
/// The consumer calls [`build`](Attach::build) for the first version it
/// publishes after the value is attached, and for any version whose
/// previous bundle has no value of it (the previous build failed); for
/// every other version it calls [`update`](Attach::update) with the
/// previous version's value. Both run before the bundle is published: on
/// the refreshing thread, and, when several values are attached, in
/// parallel on scoped threads the refresh starts and joins, in no
/// particular order. Neither may call back into the consumer's refresh or
/// attach methods (they panic).
///
/// An error is the value's result for that version (see
/// [`Attach::Error`]); a panic is not: it propagates out of the refresh
/// call, as a [`RefreshListener`](super::RefreshListener)'s does. The
/// version is not published, the refresh lock is released as the panic
/// unwinds, and the consumer stays on the bundle it had.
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
/// use hollow_native::read::{Column, ObjectState, ReadState};
///
/// type Error = Box<dyn std::error::Error + Send + Sync>;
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
///     type Error = Error;
///
///     fn build(&self, state: &ReadState) -> Result<MovieView, Error> {
///         let movies = state.object_type("Movie").ok_or("the state has no type Movie")?;
///         Ok(MovieView { movies: Arc::clone(movies), title: Column::new(movies, "title")? })
///     }
///
///     fn update(&self, previous: &MovieView, _: &ReadState, state: &ReadState) -> Result<MovieView, Error> {
///         match state.object_type("Movie") {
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
    #[allow(
        unused_variables,
        reason = "the parameters are named for the documentation"
    )]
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

/// An [`Attach`] with its value type erased: what a [`Registration`]
/// holds.
pub(super) trait ErasedAttach: Send + Sync {
    /// [`Attach::build`].
    fn build_erased(&self, state: &ReadState) -> SlotValue;

    /// [`Attach::update`], or a build when `previous` is not of the value
    /// type (it always is: a slot is read only by its registration).
    fn update_erased(
        &self,
        previous: &(dyn Any + Send + Sync),
        previous_state: &ReadState,
        state: &ReadState,
    ) -> SlotValue;
}

impl<A: Attach> ErasedAttach for A {
    fn build_erased(&self, state: &ReadState) -> SlotValue {
        erase(self.build(state))
    }

    fn update_erased(
        &self,
        previous: &(dyn Any + Send + Sync),
        previous_state: &ReadState,
        state: &ReadState,
    ) -> SlotValue {
        match previous.downcast_ref::<A::Value>() {
            Some(previous) => erase(self.update(previous, previous_state, state)),
            None => erase(self.build(state)),
        }
    }
}

fn erase<T, E>(result: Result<T, E>) -> SlotValue
where
    T: Send + Sync + 'static,
    E: Into<Box<dyn error::Error + Send + Sync>>,
{
    match result {
        Ok(value) => Ok(Arc::new(value)),
        Err(err) => Err(Arc::from(err.into())),
    }
}
