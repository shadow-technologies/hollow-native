// SPDX-License-Identifier: Apache-2.0

//! A described model, and a model bound to one version.

use std::convert::Infallible;
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use super::bind::{BoundViews, bind_root};
use super::describe::Described;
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
/// ```
/// use hollow_native::model::Model;
/// use hollow_native::read::ReadState;
///
/// // `Vec<String>` maps to `ListOfString List<String>` and
/// // `String { string value; }`.
/// let model = Model::<Vec<String>>::new()?;
/// let schemas: Vec<String> = model.schemas().iter().map(|s| s.name().to_owned()).collect();
/// assert_eq!(schemas, ["String", "ListOfString"]);
///
/// // A state without the types binds to an empty view.
/// let view = model.bind(&ReadState::empty());
/// assert_eq!(view.len(), 0);
/// # Ok::<(), hollow_native::model::Error>(())
/// ```
pub struct Model<T: HollowType> {
    inner: Arc<Described>,
    root: PhantomData<fn() -> T>,
}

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
    /// Such a model reads (it binds and hands out records of the type the
    /// options name); the write side maps a root with its default name and
    /// options ([`Writer::add`](crate::write::Writer::add),
    /// [`WriteState::register`](crate::write::WriteState::register)). A
    /// root that needs options is written as a field of a struct, whose
    /// field options are these, or through the low-level writer.
    ///
    /// # Errors
    ///
    /// As [`new`](Model::new).
    pub fn with_options(options: FieldOptions) -> Result<Model<T>, Error> {
        Ok(Model {
            inner: Arc::new(Described::of::<T>(options)?),
            root: PhantomData,
        })
    }

    /// The name of the Hollow type `T` maps to.
    pub fn type_name(&self) -> &str {
        &self.inner.nodes[self.inner.root].name
    }

    /// The schemas of the model: `T`'s type and every type it references,
    /// each once, each after the types it references.
    pub fn schemas(&self) -> &[Schema] {
        &self.inner.schemas
    }

    /// The shard counts the model pins (`shards` options), by type name in
    /// ascending order.
    pub fn shard_counts(&self) -> impl Iterator<Item = (&str, u32)> + '_ {
        self.inner
            .shards
            .iter()
            .map(|(name, shards)| (name.as_str(), *shards))
    }

    /// The primary key the model declares for `T`'s type: its key paths,
    /// empty for none.
    pub(crate) fn primary_key(&self) -> &[String] {
        match &self.inner.nodes[self.inner.root].schema {
            Some(Schema::Object(o)) => o.primary_key().unwrap_or_default(),
            _ => &[],
        }
    }

    /// The described model, for the write side.
    pub(crate) fn described(&self) -> &Arc<Described> {
        &self.inner
    }

    /// Binds the model to `state`: finds each type's state and resolves
    /// each field's position and type, once. Never fails (see the
    /// [module](super) documentation, "Typed reads"). O(types + fields of
    /// the model).
    pub fn bind(&self, state: &ReadState) -> View<T> {
        let (root, bound) = bind_root::<T>(&self.inner, state, None);
        View {
            state: state.clone(),
            model: self.clone(),
            root,
            bound,
        }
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
        f.debug_struct("Model")
            .field("type_name", &self.type_name())
            .field("schemas", &self.inner.schemas)
            .field("shard_counts", &self.inner.shards)
            .finish()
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
    /// Every type's view, for [`updated`](View::updated) to keep.
    bound: Arc<BoundViews>,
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
        T::all(&self.root)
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
        let (root, bound) =
            bind_root::<T>(&self.model.inner, next, Some((&self.state, &self.bound)));
        View {
            state: next.clone(),
            model: self.model.clone(),
            root,
            bound,
        }
    }
}

impl<T: HollowType> Clone for View<T> {
    /// A cheap copy: the same state and bound views.
    fn clone(&self) -> Self {
        View {
            state: self.state.clone(),
            model: self.model.clone(),
            root: Arc::clone(&self.root),
            bound: Arc::clone(&self.bound),
        }
    }
}

impl<T: HollowType> fmt::Debug for View<T> {
    /// The model's type and the state's summary.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("View")
            .field("type_name", &self.model.type_name())
            .field("len", &self.len())
            .field("state", &self.state)
            .finish()
    }
}
