// SPDX-License-Identifier: Apache-2.0

//! The data model of the parity suite's performance comparison
//! (`scenario.CatalogModel()` in `go/parity/scenario/model.go`) as Rust
//! types, and what `#[derive(Hollow)]` expands them to, through
//! `derived_struct!` (`models/derived_struct.rs`): the model the parity
//! driver's `bench --workload read-all-typed` reads, to compare a typed read
//! with a read by position.
//!
//! The model, as an application writes it:
//!
//! ```ignore
//! /// Java's generated `HString`: a `String` record read as a handle, with
//! /// its ordinal.
//! #[derive(Hollow, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
//! #[hollow(name = "String")]
//! pub(crate) struct HString {
//!     #[hollow(inline)]
//!     pub(crate) value: String,
//! }
//!
//! #[derive(Hollow, Clone, Debug, PartialEq)]
//! pub(crate) struct Title {
//!     #[hollow(key)]
//!     pub(crate) id: i64,
//!     pub(crate) name: HString,
//!     #[hollow(inline)]
//!     pub(crate) year: Option<i32>,
//!     #[hollow(inline)]
//!     pub(crate) rating: Option<f32>,
//!     #[hollow(inline)]
//!     pub(crate) score: Option<f64>,
//!     #[hollow(inline)]
//!     pub(crate) released: Option<bool>,
//!     pub(crate) studio: Option<Studio>,
//!     pub(crate) credits: Option<Vec<Credit>>,
//!     pub(crate) genres: Option<HashSet<HString>>,
//!     pub(crate) attributes: Option<HashMap<HString, HString>>,
//!     pub(crate) artwork: Option<Vec<u8>>,
//! }
//!
//! #[derive(Hollow, Clone, Debug, PartialEq)]
//! pub(crate) struct Credit {
//!     pub(crate) person: Person,
//!     pub(crate) role: Option<HString>,
//!     #[hollow(inline)]
//!     pub(crate) billing: Option<i32>,
//! }
//!
//! #[derive(Hollow, Clone, Debug, PartialEq)]
//! pub(crate) struct Person {
//!     pub(crate) name: HString,
//!     #[hollow(inline)]
//!     pub(crate) born: Option<i32>,
//! }
//!
//! #[derive(Hollow, Clone, Debug, PartialEq)]
//! pub(crate) struct Studio {
//!     pub(crate) name: HString,
//!     pub(crate) country: Option<HString>,
//! }
//! ```
//!
//! A `String` field could be a Rust `String` (its getter then returns the
//! text); `HString` maps to the same schema, `String { string value; }`,
//! and its getter returns the record's handle, whose ordinal the `read-all`
//! digest folds, as Java's generated API returns an `HString`. Nullable
//! scalars are `Option`s stored inline (`int year;`, not `Integer year;`).

#![allow(dead_code, reason = "each user reads part of the model")]

use std::collections::{HashMap, HashSet};

/// A `String` record, read as a handle.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct HString {
    pub(crate) value: String,
}

/// A title of the catalog.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Title {
    pub(crate) id: i64,
    pub(crate) name: HString,
    pub(crate) year: Option<i32>,
    pub(crate) rating: Option<f32>,
    pub(crate) score: Option<f64>,
    pub(crate) released: Option<bool>,
    pub(crate) studio: Option<Studio>,
    pub(crate) credits: Option<Vec<Credit>>,
    pub(crate) genres: Option<HashSet<HString>>,
    pub(crate) attributes: Option<HashMap<HString, HString>>,
    pub(crate) artwork: Option<Vec<u8>>,
}

/// A person's part in a title.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Credit {
    pub(crate) person: Person,
    pub(crate) role: Option<HString>,
    pub(crate) billing: Option<i32>,
}

/// A person.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Person {
    pub(crate) name: HString,
    pub(crate) born: Option<i32>,
}

/// A studio.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Studio {
    pub(crate) name: HString,
    pub(crate) country: Option<HString>,
}

include!("derived_struct.rs");

derived_struct! {
    HString, handle HStringRef, type "String",
    __model::ObjectOptions::new(),
    primary key,
    fields {
        0 => value: String as Inline, "value", __model::FieldOptions::new();
    }
}

derived_struct! {
    Title, handle TitleRef, type "Title",
    __model::ObjectOptions::new().with_primary_key(&["id"]),
    primary key <i64 as __model::KeyField>::Key<'k>,
    fields {
        0 => id: i64 as Standard, "id", __model::FieldOptions::new();
        1 => name: HString as Standard, "name", __model::FieldOptions::new();
        2 => year: Option<i32> as Inline, "year", __model::FieldOptions::new();
        3 => rating: Option<f32> as Inline, "rating", __model::FieldOptions::new();
        4 => score: Option<f64> as Inline, "score", __model::FieldOptions::new();
        5 => released: Option<bool> as Inline, "released", __model::FieldOptions::new();
        6 => studio: Option<Studio> as Standard, "studio", __model::FieldOptions::new();
        7 => credits: Option<Vec<Credit>> as Standard, "credits", __model::FieldOptions::new();
        8 => genres: Option<HashSet<HString>> as Standard, "genres", __model::FieldOptions::new();
        9 => attributes: Option<HashMap<HString, HString>> as Standard, "attributes",
            __model::FieldOptions::new();
        10 => artwork: Option<Vec<u8>> as Standard, "artwork", __model::FieldOptions::new();
    }
}

derived_struct! {
    Credit, handle CreditRef, type "Credit",
    __model::ObjectOptions::new(),
    primary key,
    fields {
        0 => person: Person as Standard, "person", __model::FieldOptions::new();
        1 => role: Option<HString> as Standard, "role", __model::FieldOptions::new();
        2 => billing: Option<i32> as Inline, "billing", __model::FieldOptions::new();
    }
}

derived_struct! {
    Person, handle PersonRef, type "Person",
    __model::ObjectOptions::new(),
    primary key,
    fields {
        0 => name: HString as Standard, "name", __model::FieldOptions::new();
        1 => born: Option<i32> as Inline, "born", __model::FieldOptions::new();
    }
}

derived_struct! {
    Studio, handle StudioRef, type "Studio",
    __model::ObjectOptions::new(),
    primary key,
    fields {
        0 => name: HString as Standard, "name", __model::FieldOptions::new();
        1 => country: Option<HString> as Standard, "country", __model::FieldOptions::new();
    }
}
