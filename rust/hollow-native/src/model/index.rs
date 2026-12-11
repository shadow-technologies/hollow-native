// SPDX-License-Identifier: Apache-2.0

//! Typed indexes: the indexes of [`crate::index`], returning handles, and
//! the consumer attachments that keep them in step with a consumer.

use std::collections::HashMap;
use std::fmt;

use super::{HollowType, Model, PrimaryKey, View};
use crate::consumer::Attach;
use crate::index::{self, Updatable};
use crate::read::{Key, ReadState, TypeState};
use crate::schema::Schema;
use crate::schema::path::{self, PathRules, Step, StepKind};

/// Finds a record of `T` by its primary key, with the key's type checked at
/// compile time: Java's generated `MoviePrimaryKeyIndex` (`findMatch(long
/// id)`), Go's `NewMoviePrimaryKeyIndex`.
///
/// `T` implements [`PrimaryKey`] when its key is made of its own `key`
/// fields, and [`find`](PrimaryKeyIndex::find) takes that key's Rust form:
/// `i64` for `#[hollow(key)] id: i64`, `(&str, i32)` for a key of a string
/// and an `int`. A key that reaches into a referenced type (declared with
/// `primary_key = "country.code, year"`) is looked up through a
/// [`UniqueIndex`] with dynamically typed keys.
///
/// It indexes the key the MODEL declares, as Java's generated index fixes
/// its field paths when it is generated, whatever key the state's schema
/// declares (the data may come from a producer whose model differs), and
/// holds a bound view of `T` over the same state, so that a record it finds
/// is read in the version it was found in. Immutable and `Send + Sync`; it
/// follows a consumer as an attachment ([`Model::primary_key_index`]):
///
/// ```ignore
/// let movies = Model::<Movie>::new()?;
/// let by_id = consumer.attach(movies.primary_key_index());
/// // per request:
/// let bundle = consumer.current();
/// if let Some(movie) = bundle.get(&by_id)?.find(6) {
///     println!("{:?}", movie.title());
/// }
/// ```
pub struct PrimaryKeyIndex<T: HollowType> {
    index: index::UniqueKeyIndex,
    view: View<T>,
}

impl<T: PrimaryKey> PrimaryKeyIndex<T> {
    /// Indexes `T`'s type in `state` by the model's primary key.
    ///
    /// # Errors
    ///
    /// As [`index::UniqueKeyIndex::new`], and
    /// [`index::Error::InvalidFieldPath`] when the state's type does not
    /// hold a key field of the model, or holds it with another type (a
    /// key of other types would find other records, or none).
    pub fn new(model: &Model<T>, state: &ReadState) -> Result<PrimaryKeyIndex<T>, index::Error> {
        let paths = model.primary_key();
        check_key_fields(model, state, paths)?;
        Ok(PrimaryKeyIndex {
            index: index::UniqueKeyIndex::new(state, model.type_name(), paths)?,
            view: model.bind(state),
        })
    }

    /// The record whose key is `key` (Java's `findMatch`), or `None`.
    /// O(1) expected; allocates nothing.
    pub fn find(&self, key: T::Key<'_>) -> Option<T::Value<'_>> {
        self.view.get(self.index.find(key)?)
    }
}

impl<T: HollowType> PrimaryKeyIndex<T> {
    /// The untyped index, for what the typed one does not wrap (its state,
    /// [`duplicate_keys`](index::UniqueKeyIndex::duplicate_keys), its
    /// size).
    pub fn index(&self) -> &index::UniqueKeyIndex {
        &self.index
    }

    /// The view the records found are read in, bound to the index's state.
    pub fn view(&self) -> &View<T> {
        &self.view
    }
}

/// Updates the index and rebinds the view for the next state, as
/// [`index::UniqueKeyIndex::updated`] and [`View::updated`](super::View::updated)
/// do.
/// The index's key fields are checked again against `next`'s schemas, as
/// [`new`](PrimaryKeyIndex::new) checks them.
impl<T: PrimaryKey> Updatable for PrimaryKeyIndex<T> {
    fn updated(&self, next: &ReadState) -> Result<PrimaryKeyIndex<T>, index::Error> {
        check_key_fields(self.view.model(), next, self.index.field_paths())?;
        Ok(PrimaryKeyIndex {
            index: self.index.updated(next)?,
            view: self.view.updated(next),
        })
    }
}

impl<T: HollowType> fmt::Debug for PrimaryKeyIndex<T> {
    /// The untyped index's summary.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.index, f)
    }
}

/// Finds a record of `T` by any field paths, with dynamically typed keys:
/// Java's `UniqueKeyIndex<T, Q>` from the generated API, Go's
/// `New<Type>UniqueKeyIndex`. Keys are any [`Key`], as for
/// [`index::UniqueKeyIndex::find`]; a key that does not fit finds nothing.
pub struct UniqueIndex<T: HollowType> {
    index: index::UniqueKeyIndex,
    view: View<T>,
}

impl<T: HollowType> UniqueIndex<T> {
    /// Indexes `T`'s type in `state` by `field_paths`, in key order, as
    /// [`index::UniqueKeyIndex::new`] does.
    ///
    /// # Errors
    ///
    /// As [`index::UniqueKeyIndex::new`].
    pub fn new<I>(model: &Model<T>, state: &ReadState, field_paths: I) -> Result<Self, index::Error>
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        Ok(UniqueIndex {
            index: index::UniqueKeyIndex::new(state, model.type_name(), field_paths)?,
            view: model.bind(state),
        })
    }

    /// Indexes `T`'s type in `state` by the primary key the state's schema
    /// declares, whatever its paths: the dynamically typed counterpart of
    /// [`PrimaryKeyIndex`].
    ///
    /// # Errors
    ///
    /// As [`index::UniqueKeyIndex::primary_key`].
    pub fn primary_key(model: &Model<T>, state: &ReadState) -> Result<Self, index::Error> {
        Ok(UniqueIndex {
            index: index::UniqueKeyIndex::primary_key(state, model.type_name())?,
            view: model.bind(state),
        })
    }

    /// The record whose key fields equal `key`, or `None`.
    pub fn find<K: Key>(&self, key: K) -> Option<T::Value<'_>> {
        self.view.get(self.index.find(key)?)
    }

    /// The untyped index.
    pub fn index(&self) -> &index::UniqueKeyIndex {
        &self.index
    }

    /// The view the records found are read in, bound to the index's state.
    pub fn view(&self) -> &View<T> {
        &self.view
    }
}

impl<T: HollowType> Updatable for UniqueIndex<T> {
    fn updated(&self, next: &ReadState) -> Result<UniqueIndex<T>, index::Error> {
        Ok(UniqueIndex {
            index: self.index.updated(next)?,
            view: self.view.updated(next),
        })
    }
}

impl<T: HollowType> fmt::Debug for UniqueIndex<T> {
    /// The untyped index's summary.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.index, f)
    }
}

/// Finds the records of `T` whose match fields equal a key, and returns
/// what each selects, as `S`: Java's `HashIndex<T, Q>` from the generated
/// API (with `HashIndexSelect`), Go's `New<Type>HashIndex`. Keys are
/// dynamically typed, as for [`index::HashIndex::find_matches`].
///
/// [`new`](HashIndex::new) returns the matching records themselves (`S`
/// is `T`); [`with_select`](HashIndex::with_select) the records a select
/// path reaches from them, as `S` (`HashIndex<Movie, Actor>` with
/// `"actors.element"`), checked when the index is built. As the untyped
/// [`index::HashIndex::new`] and [`index::HashIndex::with_select`].
pub struct HashIndex<T: HollowType, S: HollowType = T> {
    index: index::HashIndex,
    view: View<S>,
    indexed: std::marker::PhantomData<fn() -> T>,
}

impl<T: HollowType> HashIndex<T> {
    /// Indexes `T`'s type in `state` by `match_paths`, as
    /// [`index::HashIndex::new`] does: the matches are `T`'s records.
    ///
    /// # Errors
    ///
    /// As [`index::HashIndex::new`].
    pub fn new<I>(model: &Model<T>, state: &ReadState, match_paths: I) -> Result<Self, index::Error>
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        Ok(HashIndex {
            index: index::HashIndex::new(state, model.type_name(), match_paths)?,
            view: model.bind(state),
            indexed: std::marker::PhantomData,
        })
    }
}

impl<T: HollowType, S: HollowType> HashIndex<T, S> {
    /// Indexes `T`'s type in `state` by `match_paths`, selecting along
    /// `select_path`, as [`index::HashIndex::with_select`] does, and binds
    /// `S`, the type the select path leads to.
    ///
    /// # Errors
    ///
    /// As [`index::HashIndex::with_select`], and
    /// [`index::Error::InvalidFieldPath`] when the select path leads to
    /// another type than `selected`'s.
    pub fn with_select<I>(
        model: &Model<T>,
        selected: &Model<S>,
        state: &ReadState,
        select_path: &str,
        match_paths: I,
    ) -> Result<Self, index::Error>
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        let index =
            index::HashIndex::with_select(state, model.type_name(), select_path, match_paths)?;
        check_selected(&index, state, selected.type_name())?;
        Ok(HashIndex {
            index,
            view: selected.bind(state),
            indexed: std::marker::PhantomData,
        })
    }

    /// The records selected by the records whose match fields equal `key`,
    /// in ascending ordinal order (Java's `findMatches`), read as values
    /// (skipping, as [`ListRef::iter`](super::ListRef::iter) does, a
    /// selected record that cannot be read as one). Allocates nothing;
    /// `index().find_matches(key)` gives the ordinals and their count.
    pub fn find_matches<K: Key>(&self, key: K) -> impl Iterator<Item = S::Value<'_>> + '_ {
        self.index
            .find_matches(key)
            .into_iter()
            .filter_map(|ordinal| self.view.get(ordinal))
    }

    /// The untyped index.
    pub fn index(&self) -> &index::HashIndex {
        &self.index
    }

    /// The view the selected records are read in, bound to the index's
    /// state.
    pub fn view(&self) -> &View<S> {
        &self.view
    }
}

/// The select path is checked again against `next`'s schemas, as
/// [`with_select`](HashIndex::with_select) checks it.
impl<T: HollowType, S: HollowType> Updatable for HashIndex<T, S> {
    fn updated(&self, next: &ReadState) -> Result<HashIndex<T, S>, index::Error> {
        let index = self.index.updated(next)?;
        check_selected(&index, next, self.view.model().type_name())?;
        Ok(HashIndex {
            index,
            view: self.view.updated(next),
            indexed: std::marker::PhantomData,
        })
    }
}

impl<T: HollowType, S: HollowType> fmt::Debug for HashIndex<T, S> {
    /// The untyped index's summary.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.index, f)
    }
}

/// Checks that the select path of `index` leads, in `state`, to the type
/// `selected` (the indexed type itself for an empty path).
fn check_selected(
    index: &index::HashIndex,
    state: &ReadState,
    selected: &str,
) -> Result<(), index::Error> {
    let (type_name, select_path) = (index.type_name(), index.select_path());
    let selects = if select_path.is_empty() {
        Some(type_name)
    } else {
        path::resolve(
            |name: &str| state.type_state(name).map(TypeState::schema),
            state.types().len(),
            type_name,
            select_path,
            PathRules::HASH_INDEX,
        )
        .ok()
        .and_then(|steps| steps.last().and_then(Step::leads_to))
    };
    if selects == Some(selected) {
        return Ok(());
    }
    Err(index::Error::InvalidFieldPath {
        type_name: type_name.to_owned(),
        path: select_path.to_owned(),
        reason: format!(
            "the select path leads to {}, not to {selected}, the type selected",
            selects.unwrap_or("a value")
        ),
    })
}

/// Checks that each key path of `model`'s type, resolved over `state`'s
/// schemas, reads the fields it reads in the model, of the same types: a
/// state from a producer whose model differs may lack a key field, or hold
/// it with another type, and a key of the model's types would then find
/// other records, or none.
fn check_key_fields<T: HollowType>(
    model: &Model<T>,
    state: &ReadState,
    paths: &[String],
) -> Result<(), index::Error> {
    let type_name = model.type_name();
    let schemas: HashMap<&str, &Schema> = model.schemas().iter().map(|s| (s.name(), s)).collect();
    let in_model = |name: &str| schemas.get(name).copied();
    let in_state = |name: &str| state.type_state(name).map(TypeState::schema);
    for p in paths {
        let invalid = |reason: String| index::Error::InvalidFieldPath {
            type_name: type_name.to_owned(),
            path: p.clone(),
            reason,
        };
        let expected = path::resolve(in_model, schemas.len(), type_name, p, PathRules::KEY)
            .map_err(|e| invalid(e.reason().to_owned()))?;
        let found = path::resolve(in_state, state.types().len(), type_name, p, PathRules::KEY)
            .map_err(|e| invalid(format!("in the state, {}", e.reason())))?;
        let differs = expected.len() != found.len()
            || expected
                .iter()
                .zip(&found)
                .any(|(e, f)| field(e) != field(f));
        if differs {
            let describe = |steps: &[Step<'_>]| -> String {
                steps
                    .iter()
                    .filter_map(field)
                    .map(|(t, f)| format!("{t}.{} ({})", f.name(), f.field_type()))
                    .collect::<Vec<_>>()
                    .join(" -> ")
            };
            return Err(invalid(format!(
                "the model's key reads {}, the state's type {}",
                describe(&expected),
                describe(&found)
            )));
        }
    }
    Ok(())
}

/// The type and field a key path's step reads.
fn field<'s>(step: &Step<'s>) -> Option<(&'s str, &'s crate::schema::Field)> {
    match (step.schema, step.kind) {
        (Schema::Object(o), StepKind::Field(i)) => Some((o.name(), &o.fields()[i])),
        _ => None,
    }
}

/// A typed index kept in step with a consumer: what
/// [`Model::primary_key_index`], [`Model::unique_index`],
/// [`Model::hash_index`] and [`Model::hash_index_with_select`] return, for
/// [`Consumer::attach`](crate::consumer::Consumer::attach). Each version's
/// bundle holds the index over its state, built for the first version and
/// then updated from the previous version's as the index's
/// [`updated`](Updatable::updated) does (incrementally across deltas).
pub struct AttachIndex<I> {
    build: Box<Build<I>>,
}

/// What builds the index of an [`AttachIndex`] for a state.
type Build<I> = dyn Fn(&ReadState) -> Result<I, index::Error> + Send + Sync;

impl<I> AttachIndex<I> {
    fn new(build: impl Fn(&ReadState) -> Result<I, index::Error> + Send + Sync + 'static) -> Self {
        AttachIndex {
            build: Box::new(build),
        }
    }
}

impl<I: Updatable> Attach for AttachIndex<I> {
    type Value = I;
    type Error = index::Error;

    fn build(&self, state: &ReadState) -> Result<I, index::Error> {
        (self.build)(state)
    }

    fn update(&self, previous: &I, _: &ReadState, state: &ReadState) -> Result<I, index::Error> {
        previous.updated(state)
    }
}

impl<I> fmt::Debug for AttachIndex<I> {
    /// The index's type.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AttachIndex")
            .field("index", &std::any::type_name::<I>())
            .finish_non_exhaustive()
    }
}

impl<T: HollowType> Model<T> {
    /// The consumer attachment of `T`'s [`PrimaryKeyIndex`]:
    /// `consumer.attach(movies.primary_key_index())`.
    pub fn primary_key_index(&self) -> AttachIndex<PrimaryKeyIndex<T>>
    where
        T: PrimaryKey,
    {
        let model = self.clone();
        AttachIndex::new(move |state| PrimaryKeyIndex::new(&model, state))
    }

    /// The consumer attachment of a [`UniqueIndex`] of `T` by
    /// `field_paths`.
    pub fn unique_index<I>(&self, field_paths: I) -> AttachIndex<UniqueIndex<T>>
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        let model = self.clone();
        let paths = owned(field_paths);
        AttachIndex::new(move |state| UniqueIndex::new(&model, state, &paths))
    }

    /// The consumer attachment of a [`HashIndex`] of `T` by `match_paths`
    /// ([`HashIndex::new`]).
    pub fn hash_index<I>(&self, match_paths: I) -> AttachIndex<HashIndex<T>>
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        let model = self.clone();
        let paths = owned(match_paths);
        AttachIndex::new(move |state| HashIndex::new(&model, state, &paths))
    }

    /// The consumer attachment of a [`HashIndex`] of `T` by `match_paths`
    /// that selects `S` along `select_path` ([`HashIndex::with_select`]).
    pub fn hash_index_with_select<S, I>(
        &self,
        selected: &Model<S>,
        select_path: &str,
        match_paths: I,
    ) -> AttachIndex<HashIndex<T, S>>
    where
        S: HollowType,
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        let (model, selected) = (self.clone(), selected.clone());
        let (select_path, paths) = (select_path.to_owned(), owned(match_paths));
        AttachIndex::new(move |state| {
            HashIndex::with_select(&model, &selected, state, &select_path, &paths)
        })
    }
}

fn owned<I>(paths: I) -> Vec<String>
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    paths.into_iter().map(|p| p.as_ref().to_owned()).collect()
}
