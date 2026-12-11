// SPDX-License-Identifier: Apache-2.0

//! Typed indexes: the indexes of [`crate::index`], returning handles.

use std::fmt;

use super::{HollowType, Model, PrimaryKey, View};
use crate::index::{self, Updatable};
use crate::read::path::{self, PathRules};
use crate::read::{Key, ReadState};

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
/// It wraps an [`index::UniqueKeyIndex`] over the type's schema key and a
/// bound view of `T` over the same state, so that a record it finds is read
/// in the version it was found in. Immutable and `Send + Sync`; it follows
/// a consumer as an attachment:
///
/// ```ignore
/// let movies = Model::<Movie>::new()?;
/// let by_id = consumer.attach_index({
///     let movies = movies.clone();
///     move |state| PrimaryKeyIndex::new(&movies, state)
/// });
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
    /// Indexes `T`'s type in `state` by its primary key.
    ///
    /// # Errors
    ///
    /// As [`index::UniqueKeyIndex::primary_key`]: the state's schema of the
    /// type must declare the key (the state may come from a producer whose
    /// model differs).
    pub fn new(model: &Model<T>, state: &ReadState) -> Result<PrimaryKeyIndex<T>, index::Error> {
        Ok(PrimaryKeyIndex {
            index: index::UniqueKeyIndex::primary_key(state, model.type_name())?,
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
impl<T: PrimaryKey> Updatable for PrimaryKeyIndex<T> {
    fn updated(&self, next: &ReadState) -> Result<PrimaryKeyIndex<T>, index::Error> {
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
/// `S` is `T` for a select path of `""`; otherwise the Rust type of what the
/// select path reaches (`HashIndex<Movie, Actor>` with `"actors.element"`),
/// checked when the index is built.
pub struct HashIndex<T: HollowType, S: HollowType = T> {
    index: index::HashIndex,
    view: View<S>,
    model: Model<T>,
}

impl<T: HollowType, S: HollowType> HashIndex<T, S> {
    /// Indexes `T`'s type in `state` by `match_paths`, selecting along
    /// `select_path`, as [`index::HashIndex::new`] does, and binds `S`.
    ///
    /// # Errors
    ///
    /// As [`index::HashIndex::new`], and
    /// [`index::Error::InvalidFieldPath`] when the select path leads to
    /// another type than `selected`'s.
    pub fn new<I>(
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
        let selects = if select_path.is_empty() {
            Some(model.type_name())
        } else {
            path::resolve(
                state.types(),
                model.type_name(),
                select_path,
                PathRules::HASH_INDEX,
            )
            .ok()
            .and_then(|segments| segments.last().and_then(|s| s.leads_to()))
        };
        if selects != Some(selected.type_name()) {
            return Err(index::Error::InvalidFieldPath {
                type_name: model.type_name().to_owned(),
                path: select_path.to_owned(),
                reason: format!(
                    "the select path leads to {}, not to {}, the type selected",
                    selects.unwrap_or("a value"),
                    selected.type_name()
                ),
            });
        }
        Ok(HashIndex {
            index,
            view: selected.bind(state),
            model: model.clone(),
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

    /// The model of the indexed type.
    pub fn model(&self) -> &Model<T> {
        &self.model
    }

    /// The view the selected records are read in, bound to the index's
    /// state.
    pub fn view(&self) -> &View<S> {
        &self.view
    }
}

impl<T: HollowType, S: HollowType> Updatable for HashIndex<T, S> {
    fn updated(&self, next: &ReadState) -> Result<HashIndex<T, S>, index::Error> {
        Ok(HashIndex {
            index: self.index.updated(next)?,
            view: self.view.updated(next),
            model: self.model.clone(),
        })
    }
}

impl<T: HollowType, S: HollowType> fmt::Debug for HashIndex<T, S> {
    /// The untyped index's summary.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.index, f)
    }
}
