// SPDX-License-Identifier: Apache-2.0

//! The data model of the parity suite's performance comparison
//! (`scenario.CatalogModel()` in `go/parity/scenario/model.go`) as Rust
//! types, derived: the model the parity driver's `bench --workload
//! read-all-typed` reads, to compare a typed read with a read by position.
//!
//! A `String` field could be a Rust `String` (its getter then returns the
//! text); `HString` maps to the same schema, `String { string value; }`,
//! and its getter returns the record's handle, whose ordinal the `read-all`
//! digest folds, as Java's generated API returns an `HString`. Nullable
//! scalars are `Option`s stored inline (`int year;`, not `Integer year;`).

#![allow(dead_code, reason = "each user reads part of the model")]

use std::collections::{HashMap, HashSet};

use hollow_native::Hollow;

/// A `String` record, read as a handle: Java's generated `HString`.
#[derive(Hollow, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[hollow(name = "String")]
pub(crate) struct HString {
    #[hollow(inline)]
    pub(crate) value: String,
}

/// A title of the catalog.
#[derive(Hollow, Clone, Debug, PartialEq)]
pub(crate) struct Title {
    #[hollow(key)]
    pub(crate) id: i64,
    pub(crate) name: HString,
    #[hollow(inline)]
    pub(crate) year: Option<i32>,
    #[hollow(inline)]
    pub(crate) rating: Option<f32>,
    #[hollow(inline)]
    pub(crate) score: Option<f64>,
    #[hollow(inline)]
    pub(crate) released: Option<bool>,
    pub(crate) studio: Option<Studio>,
    pub(crate) credits: Option<Vec<Credit>>,
    pub(crate) genres: Option<HashSet<HString>>,
    pub(crate) attributes: Option<HashMap<HString, HString>>,
    pub(crate) artwork: Option<Vec<u8>>,
}

/// A person's part in a title.
#[derive(Hollow, Clone, Debug, PartialEq)]
pub(crate) struct Credit {
    pub(crate) person: Person,
    pub(crate) role: Option<HString>,
    #[hollow(inline)]
    pub(crate) billing: Option<i32>,
}

/// A person.
#[derive(Hollow, Clone, Debug, PartialEq)]
pub(crate) struct Person {
    pub(crate) name: HString,
    #[hollow(inline)]
    pub(crate) born: Option<i32>,
}

/// A studio.
#[derive(Hollow, Clone, Debug, PartialEq)]
pub(crate) struct Studio {
    pub(crate) name: HString,
    pub(crate) country: Option<HString>,
}
