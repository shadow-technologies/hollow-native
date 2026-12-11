// SPDX-License-Identifier: Apache-2.0

//! Generating Rust structs from schemas, at build time: Java's
//! `HollowAPIGenerator`, for consumers of a data model that exists only as
//! schemas (a Java producer's, say).
//!
//! [`generate`] turns schemas into Rust source: one struct per object type,
//! annotated for `#[derive(Hollow)]`, whose fields reference the structs of
//! the types they reference, with lists, sets and maps as `Vec`s. The
//! derive is then the single implementation of the mapping, the typed read
//! API included ([`crate::model`]), and the output round-trips: the
//! generated structs map back to exactly the schemas they were generated
//! from (checked by [`Model::schemas`](crate::model::Model::schemas)).
//!
//! **API draft.** The items of this module are declared and documented but
//! not implemented yet: their bodies panic with `todo!()`.
//!
//! # Use
//!
//! From a build script, with the schema text in the crate:
//!
//! ```no_run
//! // build.rs
//! use hollow_native::{codegen, schema};
//!
//! let text = std::fs::read_to_string("movies.hollow")?;
//! let source = codegen::generate(&schema::parse_all(&text)?, &codegen::Config::new())?;
//! let out = std::path::Path::new(&std::env::var("OUT_DIR")?).join("movies.rs");
//! std::fs::write(out, source)?;
//! println!("cargo::rerun-if-changed=movies.hollow");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! ```ignore
//! // src/movies.rs
//! include!(concat!(env!("OUT_DIR"), "/movies.rs"));
//! ```
//!
//! The crate then depends on `hollow-native` and `hollow-native-derive`.
//! The output is a module body: it names the prelude types (`Option`,
//! `Vec`, `String`) and the derive and this crate by path
//! ([`Config::derive_path`], [`Config::crate_path`]).
//!
//! # What is generated
//!
//! For the schemas
//!
//! ```text
//! Movie @PrimaryKey(id) { long id; string title; String tagline; Actor lead; CastList cast; SetOfTag tags; }
//! Actor @PrimaryKey(actorId) { long actorId; string actorName; }
//! CastList List<Actor>;
//! SetOfTag Set<Tag> @HashKey(name);
//! Tag { String name; }
//! String { string value; }
//! ```
//!
//! it generates, in type name order:
//!
//! ```ignore
//! #[derive(Clone, Debug, PartialEq, ::hollow_native_derive::Hollow)]
//! #[hollow(crate = "::hollow_native")]
//! pub struct Actor {
//!     #[hollow(key, inline)]
//!     pub actor_id: Option<i64>,
//!     #[hollow(inline)]
//!     pub actor_name: Option<String>,
//! }
//!
//! #[derive(Clone, Debug, PartialEq, ::hollow_native_derive::Hollow)]
//! #[hollow(crate = "::hollow_native", name = "String")]
//! pub struct HString {
//!     #[hollow(inline)]
//!     pub value: Option<String>,
//! }
//!
//! #[derive(Clone, Debug, PartialEq, ::hollow_native_derive::Hollow)]
//! #[hollow(crate = "::hollow_native")]
//! pub struct Movie {
//!     #[hollow(key, inline)]
//!     pub id: Option<i64>,
//!     #[hollow(inline)]
//!     pub title: Option<String>,
//!     pub tagline: Option<HString>,
//!     pub lead: Option<Actor>,
//!     #[hollow(type_name = "CastList")]
//!     pub cast: Option<Vec<Actor>>,
//!     #[hollow(hash_key = "name")]
//!     pub tags: Option<::hollow_native::model::SetOf<Tag>>,
//! }
//!
//! #[derive(Clone, Debug, PartialEq, ::hollow_native_derive::Hollow)]
//! #[hollow(crate = "::hollow_native")]
//! pub struct Tag {
//!     pub name: Option<HString>,
//! }
//! ```
//!
//! The rules:
//!
//! - **Every object type is a struct**, the conventional one-field types
//!   (`String`, `Integer`, ...) included, so that every reference reads as a
//!   handle with its ordinal, as Java's generated API reads them (`HString`
//!   is Java's name too). A struct is named after its type, with an `H`
//!   prefix for the names of Rust's prelude and primitive types (`String`,
//!   `Option`, `Vec`, `Box`, `Result`, `i32`, ...), and with the characters a
//!   Rust identifier cannot hold replaced by `_`; `name` restores the Hollow
//!   name wherever it differs.
//! - **Every field is an `Option`**: Hollow fields can always be null.
//!   Scalars and strings are `#[hollow(inline)]` `Option`s of `i32`, `i64`,
//!   `bool`, `f32`, `f64` and `String`; `bytes` is `Option<Vec<u8>>`; a
//!   reference to an object type is an `Option` of its struct.
//! - A reference to a **list** type is an `Option<Vec<E>>`, to a **set**
//!   type an `Option<SetOf<E>>`, to a **map** type an `Option<MapOf<K, V>>`
//!   ([`SetOf`](crate::model::SetOf), [`MapOf`](crate::model::MapOf), named
//!   by path), so that no element needs `Ord` or `Hash`, and collections
//!   nest as the schemas nest (`Vec<SetOf<Tag>>`); `type_name` names the
//!   collection type when its name is not the default one, and a set's or
//!   map's `hash_key` is always given.
//! - **Field names** are the Hollow names in snake case (`releaseYear` is
//!   `release_year`), raw identifiers for Rust keywords (`r#type`), with
//!   `name` wherever the derive's default would not give the Hollow name
//!   back.
//! - **Primary keys** are `key` fields when every key path is an inline
//!   field of the type itself and the paths are in field order (so that the
//!   struct gets a typed [`PrimaryKey`](crate::model::PrimaryKey)), and the
//!   struct's `primary_key` otherwise.
//! - Shard counts are not in schemas and are not generated: a consumer does
//!   not need them.
//!
//! A schema text cannot say that a type is a Java enum (an enum's type is
//! an object type with the field `string _name`), so an enum's type is
//! generated as a struct with an inline field `_name`.
//!
//! # Limits
//!
//! Field options name the collection a field references and that
//! collection's element types, not the options of collections nested
//! inside, so [`generate`] refuses with [`Error::Unsupported`] a nested
//! collection (an element, key or value that is itself a collection) whose
//! name or hash key is not the default one. A collection type has no item
//! of its own; read all its records through a
//! [`Model`](crate::model::Model) of its Rust form
//! (`Model::<SetOf<Tag>>::with_options(FieldOptions::new().with_type_name("TagSet"))`),
//! and each through the fields that reference it.
//!
//! # Coming from Java and Go
//!
//! | Java | Go | Rust |
//! | --- | --- | --- |
//! | `HollowAPIGenerator.Builder...build().generateSourceFiles()` | `codegen.Generate`, `hollow-codegen` | [`generate`] in a build script, then `#[derive(Hollow)]` |
//! | `withPackageName`, `withAPIClassname` | `--package`, `--api` | the module the output is included in; [`View<Root>`](crate::model::View) is the API |
//! | `withHollowPrimitiveTypes`, `withErgonomicShortcuts` | the `...AsString` accessors | not generated: every type is a struct; read `value` through its handle |
//! | `setGetterPrefix`, `setUseBooleanFieldErgonomics` | `--getter-prefix`, `--boolean-is-prefix` | left out: getters are the snake-case field names |

// The bodies of this module are `todo!()` until the generator is built.
// This allowance goes away when the bodies arrive.
#![allow(unused_variables, dead_code, clippy::new_without_default)]

use std::{error, fmt};

use crate::schema::Schema;

/// How [`generate`] writes its output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    crate_path: String,
    derive_path: String,
}

impl Config {
    /// The defaults: this crate as `::hollow_native`, the derive as
    /// `::hollow_native_derive::Hollow`.
    pub fn new() -> Config {
        Config {
            crate_path: "::hollow_native".to_owned(),
            derive_path: "::hollow_native_derive::Hollow".to_owned(),
        }
    }

    /// The path of this crate in the generated code (the derive's `crate`
    /// option), for a crate renamed or re-exported.
    pub fn crate_path(mut self, path: impl Into<String>) -> Config {
        self.crate_path = path.into();
        self
    }

    /// The path of the derive macro in the generated `#[derive(...)]`.
    pub fn derive_path(mut self, path: impl Into<String>) -> Config {
        self.derive_path = path.into();
        self
    }
}

impl Default for Config {
    /// [`Config::new`].
    fn default() -> Config {
        Config::new()
    }
}

/// Generates the Rust source of the structs that map to `schemas`, as the
/// [module](self) documentation describes: formatted as `rustfmt` would, in
/// type name order, the same text for the same schemas.
///
/// # Errors
///
/// [`Error::MissingType`] when a schema references a type `schemas` does
/// not hold, [`Error::CircularReference`], [`Error::DuplicateType`] and
/// [`Error::Unsupported`].
pub fn generate(schemas: &[Schema], config: &Config) -> Result<String, Error> {
    todo!()
}

/// Why [`generate`] cannot generate a data model.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// A schema references a type that is not among the schemas.
    MissingType {
        /// The missing type.
        type_name: String,
        /// The type that references it.
        referenced_by: String,
    },
    /// Two schemas have the same name.
    DuplicateType {
        /// The name.
        type_name: String,
    },
    /// The schemas reference themselves, which Hollow does not support.
    CircularReference {
        /// The cycle, as `Type.field -> Type`.
        path: String,
    },
    /// A shape the derive's options cannot express (see the [module](self)
    /// documentation, "Limits").
    Unsupported {
        /// The type.
        type_name: String,
        /// What cannot be expressed.
        reason: &'static str,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::MissingType {
                type_name,
                referenced_by,
            } => write!(
                f,
                "type {referenced_by} references {type_name}, which is not among the schemas"
            ),
            Error::DuplicateType { type_name } => write!(f, "type {type_name} is declared twice"),
            Error::CircularReference { path } => write!(f, "circular reference {path}"),
            Error::Unsupported { type_name, reason } => {
                write!(f, "type {type_name} cannot be generated: {reason}")
            }
        }
    }
}

impl error::Error for Error {}
