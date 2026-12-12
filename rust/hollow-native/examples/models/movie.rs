// SPDX-License-Identifier: Apache-2.0

//! The documentation's movie model: the model the producer and consumer
//! examples share.
//!
//! It maps to these schemas:
//!
//! ```text
//! Actor @PrimaryKey(actorId) { long actorId; string actorName; }
//! SetOfActor Set<Actor> @HashKey(actorId);
//! Movie @PrimaryKey(id) { long id; string title; int releaseYear; SetOfActor actors; }
//! ```
//!
//! `#[derive(Hollow)]` generates the handles `ActorRef<'a>` and
//! `MovieRef<'a>`, with the structs' visibility (`pub(crate)` here, in an
//! example's private module) and one getter per field. It never looks at
//! another type: `SetOfActor` is named, and hashed by `actorId`, when the
//! model is described, from `Actor`'s own description; `MovieRef::actors`
//! returns `<HashSet<Actor> as Field>::Value`, a `SetRef` of `Actor`'s
//! handles.

#![allow(dead_code, reason = "each example uses part of the shared model")]

use std::collections::HashSet;

use hollow_native::Hollow;

/// An actor: Java's `Actor` class.
#[derive(Hollow, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Actor {
    /// The actor's id, the primary key.
    #[hollow(key)]
    pub(crate) actor_id: i64,
    /// The actor's name, stored in the record.
    #[hollow(inline)]
    pub(crate) actor_name: String,
}

/// A movie: Java's `Movie` class.
#[derive(Hollow, Clone, Debug, PartialEq)]
pub(crate) struct Movie {
    /// The movie's id, the primary key.
    #[hollow(key)]
    pub(crate) id: i64,
    /// The title, stored in the record.
    #[hollow(inline)]
    pub(crate) title: String,
    /// The year of release.
    pub(crate) release_year: i32,
    /// The cast: a reference to a `SetOfActor`.
    pub(crate) actors: HashSet<Actor>,
}
