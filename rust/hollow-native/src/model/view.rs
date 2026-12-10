// SPDX-License-Identifier: Apache-2.0

//! A described model, and a model bound to one version.

use std::convert::Infallible;
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use super::{Error, FieldOptions, HollowType};
use crate::consumer::Attach;
use crate::read::{Ordinal, ReadState};
use crate::schema::Schema;

/// The mapping of a Rust type to its Hollow types, described and checked
/// once: the schemas, the pinned shard counts, and what binding needs.
///
/// A model is the starting point of the typed read API: it binds to a read
/// state ([`bind`](Model::bind)), it is the [`Attach`] that keeps a
/// [`View`] in step with a consumer, and typed indexes are built from it.
/// The write side describes the same mapping on first use
/// ([`Writer::add`](crate::write::Writer::add)); a producer's
/// [`initialize_data_model_for`](crate::producer::Producer::initialize_data_model_for)
/// registers it.
///
/// Cheap to clone (a reference count), immutable, `Send + Sync`.
///
/// ```ignore
/// let movies = Model::<Movie>::new()?;
/// for schema in movies.schemas() {
///     println!("{schema}");
/// }
/// let view = movies.bind(&state);
/// for movie in view.all() {
///     println!("{:?}", movie.title());
/// }
/// ```
pub struct Model<T: HollowType> {
    inner: Arc<ModelInner>,
    root: PhantomData<fn() -> T>,
}

/// The described mapping tree (one node per type and options), the schemas
/// in dependency order and the shard pins. Designed by the implementation.
struct ModelInner {}

impl<T: HollowType> Model<T> {
    /// Describes `T` and every type it references, and checks the result:
    /// names, options, key paths, shard pins, circular references (Java's
    /// `HollowObjectMapper.initializeTypeState`, without a write state; Go's
    /// `write.StructSchemas`).
    ///
    /// # Errors
    ///
    /// The [`Error`]s of describing.
    pub fn new() -> Result<Model<T>, Error> {
        Model::with_options(FieldOptions::new())
    }

    /// Describes `T` as the target of a field with `options`: a root type
    /// under another name (`FieldOptions::new().with_type_name("CastList")`
    /// for a `Vec<Actor>` the schemas name `CastList`), or a collection with
    /// a declared hash key.
    ///
    /// # Errors
    ///
    /// As [`new`](Model::new).
    pub fn with_options(options: FieldOptions) -> Result<Model<T>, Error> {
        todo!()
    }

    /// The name of the Hollow type `T` maps to.
    pub fn type_name(&self) -> &str {
        todo!()
    }

    /// The schemas of the model: `T`'s type and every type it references,
    /// each once, each after the types it references.
    pub fn schemas(&self) -> &[Schema] {
        todo!()
    }

    /// The shard counts the model pins (`shards` options), by type name.
    pub fn shard_counts(&self) -> impl Iterator<Item = (&str, u32)> + '_ {
        std::iter::from_fn(|| -> Option<(&str, u32)> { todo!() })
    }

    /// Binds the model to `state`: finds each type's state and resolves
    /// each field's position and type, once. Never fails (see the
    /// [module](super) documentation, "Typed reads"). O(types + fields of
    /// the model).
    pub fn bind(&self, state: &ReadState) -> View<T> {
        todo!()
    }
}

impl<T: HollowType> Clone for Model<T> {
    fn clone(&self) -> Self {
        Model {
            inner: Arc::clone(&self.inner),
            root: PhantomData,
        }
    }
}

impl<T: HollowType> fmt::Debug for Model<T> {
    /// The schemas.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// A model is a consumer attachment: every bundle the consumer publishes
/// carries a [`View`] bound to its state, built from the previous bundle's
/// with [`View::updated`]. Binding never fails.
///
/// ```ignore
/// let movies = consumer.attach(Model::<Movie>::new()?);
/// // per request:
/// let bundle = consumer.current();
/// let view = bundle.get(&movies)?;
/// ```
impl<T: HollowType> Attach for Model<T> {
    type Value = View<T>;
    type Error = Infallible;

    fn build(&self, state: &ReadState) -> Result<View<T>, Infallible> {
        Ok(self.bind(state))
    }

    fn update(
        &self,
        previous: &View<T>,
        _previous_state: &ReadState,
        state: &ReadState,
    ) -> Result<View<T>, Infallible> {
        Ok(previous.updated(state))
    }
}

/// A model bound to one version: Java's generated `MovieAPI` over a state
/// engine, for the types reachable from `T`.
///
/// It holds the read state and the bound view of every type of the model,
/// each type state found and each field position resolved once, and hands
/// out `T`'s records as [`Value`](HollowType::Value)s (handles, for a
/// struct), from which every referenced record is reached without a
/// lookup. Immutable and `Send + Sync`; it reads its version, however a
/// consumer moves on, for as long as it is held.
pub struct View<T: HollowType> {
    state: ReadState,
    model: Model<T>,
    root: Arc<T::TypeView>,
}

impl<T: HollowType> View<T> {
    /// The read state the view reads.
    pub fn state(&self) -> &ReadState {
        &self.state
    }

    /// The model the view was bound from.
    pub fn model(&self) -> &Model<T> {
        &self.model
    }

    /// The bound view of `T`'s type: what `T`'s handles refer to, and what
    /// [`HollowType::get`] reads from.
    pub fn type_view(&self) -> &T::TypeView {
        &self.root
    }

    /// The record of `T` at `ordinal` (Java's `getMovie(ordinal)`): a
    /// handle for a struct, `None` for a one-field type whose value is null
    /// or absent (see [`HollowType::get`]).
    pub fn get(&self, ordinal: Ordinal) -> Option<T::Value<'_>> {
        T::get(&self.root, ordinal)
    }

    /// Every record of `T`, in ascending ordinal order (Java's
    /// `getAllMovie()`). Allocates nothing.
    pub fn all(&self) -> impl Iterator<Item = T::Value<'_>> + '_ {
        T::populated_ordinals(&self.root)
            .into_iter()
            .flat_map(|ordinals| ordinals.iter())
            .filter_map(|ordinal| T::get(&self.root, ordinal))
    }

    /// The number of records of `T` (Java's `getAllMovie().size()`).
    pub fn len(&self) -> usize {
        T::populated_ordinals(&self.root).map_or(0, |ordinals| ordinals.len())
    }

    /// Whether the state holds no record of `T`.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The view of `next`, reusing the bound view of every type whose state,
    /// and whose referenced types' states, are the same in `next`
    /// ([`TypeState::ptr_eq`](crate::read::TypeState::ptr_eq)): a delta that
    /// changed one type rebinds that type and the types that reference it,
    /// not the others. `self` is unchanged.
    pub fn updated(&self, next: &ReadState) -> View<T> {
        todo!()
    }
}

impl<T: HollowType> Clone for View<T> {
    /// A cheap copy: the same state and bound views.
    fn clone(&self) -> Self {
        View {
            state: self.state.clone(),
            model: self.model.clone(),
            root: Arc::clone(&self.root),
        }
    }
}

impl<T: HollowType> fmt::Debug for View<T> {
    /// The model's type and the state's summary.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}
