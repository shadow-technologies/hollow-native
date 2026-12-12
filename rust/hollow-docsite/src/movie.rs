// SPDX-License-Identifier: Apache-2.0

//! The data model the documentation uses throughout: movies and the actors
//! who play in them (`movie.hollow` is its schema text).

use std::collections::HashSet;

use hollow_native::Hollow;

/// A movie. `#[hollow(key)]` makes `id` the primary key, and
/// `#[hollow(inline)]` stores the title in the record rather than as a
/// reference to a shared `String` record.
#[derive(Hollow, Clone, Debug, PartialEq)]
pub struct Movie {
    /// The movie's id, its primary key.
    #[hollow(key)]
    pub id: i64,
    /// The title, stored in the record.
    #[hollow(inline)]
    pub title: String,
    /// The year of release.
    pub release_year: i32,
    /// The cast: a reference to a set of `Actor` records.
    pub actors: HashSet<Actor>,
}

/// An actor, referenced by `Movie`. A `HashSet` is added in the order of
/// its elements sorted by `Ord`, so that the same values always give the
/// same blobs: its element type derives `Ord`.
#[derive(Hollow, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Actor {
    /// The actor's id, its primary key.
    #[hollow(key)]
    pub actor_id: i64,
    /// The actor's name, stored in the record.
    #[hollow(inline)]
    pub actor_name: String,
}
