// SPDX-License-Identifier: Apache-2.0

//! `#[derive(Hollow)]`: Rust structs and enums mapped to
//! [Netflix Hollow](https://github.com/Netflix/hollow) types, for the
//! [`hollow-native`](https://docs.rs/hollow-native) crate.
//!
//! An application does not depend on this crate: it enables the `derive`
//! feature of `hollow-native`, which re-exports the macro, and writes
//!
//! ```ignore
//! use hollow_native::Hollow;
//!
//! #[derive(Hollow)]
//! struct Movie {
//!     #[hollow(key)]
//!     id: i64,
//!     #[hollow(inline)]
//!     title: String,
//!     release_year: i32,
//! }
//! ```
//!
//! The mapping itself (which Rust type maps to which Hollow type, how types
//! and fields are named, what is null) is the runtime's, and is documented
//! with runnable examples in the `model` module of `hollow-native`
//! (<https://docs.rs/hollow-native/latest/hollow_native/model/>): the examples
//! cannot run here, because a procedural macro crate cannot use its own
//! macro on the runtime it generates calls to. This page says what the
//! derive accepts and what it generates.
//!
//! # What it applies to
//!
//! A struct with named fields (none at all is allowed: `struct Empty {}` is
//! an object type without fields) and an enum whose variants have no fields.
//! Generic parameters, lifetimes, tuple structs, unit structs, unions and
//! enum variants with fields are refused, with a message saying so.
//!
//! # Options
//!
//! Options are written in `#[hollow(...)]` attributes, separated by commas,
//! in as many attributes as wanted. Values are string literals, except
//! `shards`, an integer literal, the nested options of `element`, `map_key`
//! and `map_value`, in parentheses, and field paths, which are either one
//! string with commas (`"a, b.c"`, each path trimmed) or a list of strings
//! (`["a", "b.c"]`, each taken as written, for names with commas or
//! spaces).
//!
//! On a struct:
//!
//! | Option | Java | Effect |
//! | --- | --- | --- |
//! | `name = "Name"` | `@HollowTypeName` on the class | Names the type (default: the struct's identifier). |
//! | `primary_key = "a, b.c"` | `@HollowPrimaryKey(fields = ...)` | The primary key as field paths; excludes field-level `key`. |
//! | `shards = N` | `@HollowShardLargeType(numShards = N)` | Pins the type's shard count, a power of two. |
//! | `handle = "Ident"` | | Names the handle type (default: the identifier followed by `Ref`). |
//! | `crate = "path"` | | The path of `hollow_native` in the expansion (default `::hollow_native`). |
//!
//! On a field:
//!
//! | Option | Java | Effect |
//! | --- | --- | --- |
//! | `name = "field"` | the Java field's name | Names the field (default: the Rust name in lower camel case, `release_year` is `releaseYear`). |
//! | `key` | `@HollowPrimaryKey` | Part of the primary key, in field order; the struct gets a typed key (at most twelve `key` fields). |
//! | `inline` | `@HollowInline` | Stores a string or an `Option` of a scalar in the record. |
//! | `type_name = "Name"` | `@HollowTypeName` on a field | Names the referenced type. |
//! | `element_type_name = "Name"` | `@HollowCollectionTypeName` | Names a list's or set's element type. |
//! | `key_type_name`, `value_type_name` | `@HollowMapTypeName` | Name a map's key and value types. |
//! | `hash_key = "a, b.c"` | `@HollowHashKey` | A set's or map's hash key; `""` for none (hashed by ordinal). |
//! | `shards = N` | `@HollowShardLargeType` on a field | Pins the referenced collection type's shard count. |
//! | `element(...)` | | The options of a list's or set's element type, when it is itself a collection: `type_name`, `hash_key`, ... and further `element(...)`, `map_key(...)`, `map_value(...)`. |
//! | `map_key(...)`, `map_value(...)` | | The same, for a map's key and value types. |
//! | `skip` | `transient`, `@HollowTransient` | Not mapped; read back as `Default::default()`. |
//!
//! On an enum: `name` and `crate`. On a variant: `name = "VALUE"`, the
//! `_name` it is written as (default: the variant's identifier).
//!
//! The nested options make every data model expressible: `element(...)`
//! shapes a collection nested in a collection, which the flat options
//! cannot reach (`Vec<SetOf<Tag>>` whose sets are named `TagSet` and hashed
//! by ordinal is `#[hollow(element(type_name = "TagSet", hash_key = ""))]`).
//! `element_type_name = "X"` is `element(type_name = "X")` written short;
//! giving both is refused when the model is described.
//!
//! # Errors
//!
//! The derive refuses at compile time, with a message on the offending
//! option or field that says what to write instead: an unknown option, an
//! option given twice, an option where it does not apply (`key` on a struct,
//! `primary_key` on a field), a value of the wrong form, an empty name,
//! `shards` that is not a power of two, `inline` with an option of a
//! referenced type, `skip` with any other option, `key` fields together
//! with `primary_key`, more than twelve `key` fields (the typed key is a
//! tuple of up to twelve: declare a longer key with `primary_key`), two
//! fields (or variants) with one Hollow name, a field named `ordinal`,
//! `located` or `read_owned` (the handle's methods), a struct that refers to itself
//! (`Self`, or its own name, at any depth: Hollow data models have no
//! cycles), a `#[repr(packed)]` struct (the expansion borrows its fields),
//! and the refused shapes above.
//!
//! A cycle through other types (`A` references `B`, which references `A`)
//! is not visible to a derive, which sees one item: it fails to compile with
//! `error[E0275]: overflow evaluating the requirement` on the types'
//! views. The runtime refuses such a model when it is described, naming the
//! cycle, for hand-written implementations.
//!
//! The trait system refuses, with messages that name the option, a field
//! type that cannot be mapped with its options (`inline` on a `Vec<T>`),
//! `key` on a type without a key form, and lists or sets of `Option`s;
//! the runtime, when the model is described, refuses options that do not
//! fit the field's type (`hash_key` on a list, `type_name` on an inline
//! field), key paths that do not resolve, and name and shard conflicts.
//!
//! # What it generates
//!
//! For a struct `Movie`:
//!
//! - `impl HollowType for Movie`: the schema (`describe`), the object mapper
//!   (`add`), binding to a read state (`bind`), and reading records (`get`,
//!   `all`, `read_owned`);
//! - `impl Field for Movie`: a field of type `Movie` is a non-null reference
//!   to `Movie`'s type;
//! - `impl PrimaryKey for Movie` when its key is made of `key` fields, with
//!   the key type `<F as KeyField>::Key<'k>` of each key field (a tuple for
//!   several), so that `PrimaryKeyIndex<Movie>::find` takes a typed key;
//! - the handle `MovieRef<'a>`: a record read in place, `Copy`, four words
//!   (the bound view of the type and where its record is), with the struct's
//!   visibility, the methods `ordinal()`, `located()` (the same record,
//!   located once for reads of several fields) and `read_owned()`, one
//!   `#[inline(always)]` getter per mapped field, named as the field, with
//!   the field's visibility (a private field's getter is private to the
//!   module), returning `Option<<F as Field<M>>::Value<'a>>`, and `Debug`.
//!
//! For an enum (which need not be `Copy`): `impl HollowType` (a type with
//! the single field `string _name`), `impl HollowEnum` (each variant's
//! `_name`), `impl Field` and `impl KeyField` (an enum key is its `_name`);
//! its records are read as `EnumRef<'a, E>`.
//!
//! # Visibility
//!
//! The handle has the struct's visibility, each getter its field's. Every
//! mapped field's type must be at least as visible as the struct: the
//! struct's implementation of `HollowType`, a public trait, names the
//! bound view of each field's type (`<Hidden as Field>::View`), and Rust
//! refuses a less visible type there (`error[E0446]: crate-private type
//! `Hidden` in public interface`, reported on the derive). Make the field's
//! type as visible as the struct, or leave the field out of the mapping
//! with `#[hollow(skip)]`.
//!
//! # Deep data models
//!
//! The bound views nest as the types reference one another, and the
//! compiler checks them recursively: with Rust's default recursion limit
//! (128), a chain of about 30 references through structs, or 60 through
//! collections, fails with `error[E0275]: overflow evaluating the
//! requirement`. `#![recursion_limit = "256"]` at the crate root about
//! doubles both.
//!
//! The implementations are in a `const _: () = { ... };` block that imports
//! only the runtime module, so that a module with its own `Result` alias, or
//! types named `Inline` or `Ordinal`, compiles; every other item is named by
//! its full path, and every method of a trait is called by path
//! (`::core::iter::Iterator::map(...)`, `MovieRef::title(value)`), so that a
//! module under `#![no_implicit_prelude]` compiles, and a field named after
//! a trait method (`clone`, `fmt`, `into`, ...) reads the field. Every
//! generated public item is documented, so that a crate with
//! `#![deny(missing_docs)]` accepts it; names reach the documentation as
//! code spans that render any name as text. `deprecated` is allowed in
//! the expansion: deprecated fields, variants and types do not warn from
//! it.

#![deny(unsafe_code)]

use proc_macro::TokenStream;

mod attr;
mod expand;
mod item;
#[cfg(test)]
mod tests;

/// Derives the Hollow mapping of a struct with named fields or a fieldless
/// enum: see the [crate] documentation for the options and what is
/// generated, and `hollow_native::model` for the mapping.
#[proc_macro_derive(Hollow, attributes(hollow))]
pub fn derive_hollow(input: TokenStream) -> TokenStream {
    derive(input.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// The derive as a function over token streams: parse, validate, expand.
/// What the macro runs, and what the unit tests call without a compiler.
fn derive(input: proc_macro2::TokenStream) -> syn::Result<proc_macro2::TokenStream> {
    let input: syn::DeriveInput = syn::parse2(input)?;
    let item = item::Item::parse(&input)?;
    Ok(expand::expand(&item))
}
