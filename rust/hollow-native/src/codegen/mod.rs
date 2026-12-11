// SPDX-License-Identifier: Apache-2.0

//! Generating Rust structs from schemas, at build time: Java's
//! `HollowAPIGenerator`, for consumers of a data model that exists only as
//! schemas (a Java producer's, say).
//!
//! [`generate`] turns schemas into Rust source: one struct per object type,
//! annotated for `#[derive(Hollow)]` (the `derive` feature), whose fields
//! reference the structs of the types they reference, with lists, sets and
//! maps as `Vec`, [`SetOf`](crate::model::SetOf) and
//! [`MapOf`](crate::model::MapOf). The derive is then the single
//! implementation of the mapping, the typed read API included
//! ([`crate::model`]), and the output round-trips: the generated structs map
//! back to exactly the schemas they were generated from (names, field order
//! and types, primary keys, hash keys), which
//! [`Model::schemas`](crate::model::Model::schemas) shows. The tests check
//! it on compiled output for the repository's data models and on random
//! ones with awkward names.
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
//! The crate depends on `hollow-native` with the `derive` feature. The
//! output is a module body without `use` items, so it is best included in a
//! module of its own: it names the prelude types (`Option`, `Vec`,
//! `String`) unqualified, and this crate and the derive by path
//! ([`Config::crate_path`], [`Config::derive_path`]).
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
//! it generates, in type name order (each struct and field also gets a
//! `#[doc = "..."]` with its schema, left out here):
//!
//! ```ignore
//! #[derive(Clone, Debug, Default, PartialEq, ::hollow_native::Hollow)]
//! pub struct Actor {
//!     #[hollow(key, inline)]
//!     pub actor_id: Option<i64>,
//!     #[hollow(inline)]
//!     pub actor_name: Option<String>,
//! }
//!
//! #[derive(Clone, Debug, Default, PartialEq, ::hollow_native::Hollow)]
//! #[hollow(name = "String")]
//! pub struct HString {
//!     #[hollow(inline)]
//!     pub value: Option<String>,
//! }
//!
//! #[derive(Clone, Debug, Default, PartialEq, ::hollow_native::Hollow)]
//! pub struct Movie {
//!     #[hollow(key, inline)]
//!     pub id: Option<i64>,
//!     #[hollow(inline)]
//!     pub title: Option<String>,
//!     pub tagline: Option<HString>,
//!     pub lead: Option<Actor>,
//!     #[hollow(type_name = "CastList")]
//!     pub cast: Option<Vec<Actor>>,
//!     pub tags: Option<::hollow_native::model::SetOf<Tag>>,
//! }
//!
//! #[derive(Clone, Debug, Default, PartialEq, ::hollow_native::Hollow)]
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
//!   is Java's name too), and every record of every type can be read with
//!   its ordinal, its references' ordinals and its elements' ordinals. Read
//!   the text of a `String` reference through its handle:
//!   `movie.tagline().and_then(|t| t.value())`.
//! - **Every field is an `Option`**: Hollow fields can always be null, and
//!   a value read back with [`read_owned`](crate::model::HollowType::read_owned)
//!   is never refused for one. Scalars and strings are `#[hollow(inline)]`
//!   `Option`s of `i32`, `i64`, `bool`, `f32`, `f64` and `String`; `bytes`
//!   is `Option<Vec<u8>>`; a reference to an object type is an `Option` of
//!   its struct.
//! - A reference to a **list** type is an `Option<Vec<E>>`, to a **set**
//!   type an `Option<SetOf<E>>`, to a **map** type an `Option<MapOf<K, V>>`,
//!   so that no element needs `Ord` or `Hash`, and collections nest as the
//!   schemas nest (`Vec<SetOf<Tag>>`).
//! - **Options only where the default differs**: `type_name` when a
//!   collection's name is not the default one (`ListOf<E>`, `SetOf<E>`,
//!   `MapOf<K>To<V>` of the parts' default names), `hash_key` when a set's
//!   or map's hash key is not the default one (the element type's primary
//!   key, or its single field that is not a reference; `hash_key = ""` for
//!   one declared absent), `element_type_name`, `key_type_name` and
//!   `value_type_name` for a part whose only difference is its name, and
//!   `element(...)`, `map_key(...)`, `map_value(...)` for a nested
//!   collection with more. A conventional data model gets almost none.
//! - **Primary keys** are `key` fields when every key path is a field of
//!   the type itself stored in the record, each once, in field order, and
//!   there are at most twelve (so that the struct gets a typed
//!   [`PrimaryKey`](crate::model::PrimaryKey), a tuple of up to twelve),
//!   and the struct's `primary_key` otherwise (a path through a reference,
//!   a key not in field order, or more than twelve fields).
//! - Shard counts are not in schemas and are not generated: a consumer does
//!   not need them.
//!
//! A schema text cannot say that a type is a Java enum (an enum's type is an
//! object type with the field `string _name`), so an enum's type is
//! generated as a struct with an inline field `_name`.
//!
//! # Names
//!
//! Identifiers are derived from Hollow names, and the Hollow name is given
//! with `name = "..."` wherever the derive's default would not give it
//! back, so that any name works, including names that are not Rust
//! identifiers at all, names that differ only in case, and names of Rust's
//! prelude types.
//!
//! - A name is cut into words at every character that is not an ASCII
//!   letter or digit, and before an upper-case letter that follows a
//!   lower-case letter or a digit.
//! - A **struct** is the words, each starting upper case, the rest kept
//!   (`movie_title` and `movieTitle` are `MovieTitle`; `FOO` stays `FOO`, so
//!   that `Foo` and `FOO` stay apart); `X` before a leading digit; `Record`
//!   for a name without a letter or digit; `H` before the name of a type,
//!   trait or variant of Rust's prelude (`String` is `HString`, `Option`
//!   `HOption`, `Self` `HSelf`).
//! - A **field** is the name's leading underscores, then its words in lower
//!   case joined by underscores (`releaseYear` is `release_year`, `_name`
//!   stays `_name`); `x` before a leading digit; `field` for a name without
//!   a letter or digit; a keyword is raw (`r#type`), or takes a trailing
//!   underscore where it cannot be raw (`self_`, `crate_`, `super_`).
//! - **Collisions** are resolved by the identifier claimed later: a type
//!   takes a number (`Foo2`, `Foo3`, ...), a field trailing underscores
//!   (`foo_bar_`). Struct identifiers are claimed first, in type name
//!   order, then the handles (`<Struct>Ref`, given with `handle = "..."`
//!   when taken), in the same order; within a struct, `ordinal`, `located`
//!   and `read_owned` (the handle's methods) first, then the fields in schema
//!   order.
//!
//! Names reach the output only inside string literals, escaped (any
//! character outside printable ASCII as `\u{...}`), never in comments: the
//! documentation is `#[doc = "..."]` attributes. A schema read from an
//! untrusted blob cannot inject code. In the documentation's text, names
//! are Markdown code spans and code blocks whose fences no name can close,
//! with line breaks and control characters written as escapes: a name
//! holding backticks, Markdown or HTML renders as that text.
//!
//! # Limits
//!
//! The derive's bound views nest as the types do, and the compiler checks
//! them recursively: with Rust's default `recursion_limit` (128), a chain
//! of 30 references through structs compiles and 31 do not
//! (`error[E0275]: overflow evaluating the requirement`), a chain through
//! lists 60 (measured with Rust 1.100; `#![recursion_limit = "256"]` about
//! doubles both). [`generate`] therefore refuses, with
//! [`Error::TooDeep`], a data model with a chain of references longer than
//! [`Config::max_depth`], 24 by default: every step counts as one, a field
//! referencing a type as much as a list's element, which keeps a margin
//! for the steepest case (structs). A data model that needs more raises
//! both: `max_depth`, and the `recursion_limit` of the crate the output is
//! compiled in. It also refuses ([`Error::TooLarge`]) a reference whose
//! Rust type would nest more than 256 collections (a map of maps doubles
//! them at each level).
//!
//! The work is linear in the size of the schemas: the types are visited in
//! dependency order, without recursion, and each type's Rust form and key
//! paths are worked out once, so that schemas read from a blob cannot make
//! it overflow the stack or take quadratic time.
//!
//! # A type the schemas do not hold
//!
//! A schema that references a type the schemas do not hold is refused
//! ([`Error::MissingType`]), unless [`Config::allow_missing_types`] says
//! otherwise: a consumer's filter leaves types out, and the schemas of its
//! read state still reference them. A missing type is then generated as a
//! struct without fields, so that a reference to it still reads as a handle
//! with the referenced ordinal (its getters have nothing to read), and a key
//! path that does not resolve, through a missing type, is left out of the
//! generated type: the only difference between its schema and the schema
//! given.
//!
//! # Coming from Java and Go
//!
//! | Java | Go | Rust |
//! | --- | --- | --- |
//! | `HollowAPIGenerator.Builder...build().generateSourceFiles()` | `codegen.Generate`, `hollow-codegen` | [`generate`] in a build script, then `#[derive(Hollow)]` |
//! | `withPackageName`, `withAPIClassname` | `--package`, `--api` | the module the output is included in; [`View<Root>`](crate::model::View) is the API |
//! | `withHollowPrimitiveTypes`, `withErgonomicShortcuts` | the `...AsString` accessors | not generated: every type is a struct; read `value` through its handle |
//! | `setGetterPrefix`, `setUseBooleanFieldErgonomics` | `--getter-prefix`, `--boolean-is-prefix` | left out: getters are the snake-case field names |
//! | (the identifiers generated) | `codegen.NamesOf` | [`names`] |

use std::{error, fmt};

use crate::schema::Schema;

mod names;
mod plan;
#[cfg(test)]
mod tests;

use names::string_literal;
use plan::{KeyForm, Parts, Plan};

/// How [`generate`] writes its output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    crate_path: String,
    derive_path: String,
    visibility: String,
    header: Option<String>,
    allow_missing_types: bool,
    max_depth: usize,
}

impl Config {
    /// The default of [`max_depth`](Config::max_depth): the longest chain
    /// of references the generated source compiles with at Rust's default
    /// `recursion_limit` (128), with a margin.
    pub const DEFAULT_MAX_DEPTH: usize = 24;

    /// The defaults: this crate as `::hollow_native`, the derive as its
    /// re-export `::hollow_native::Hollow`, public structs and fields, no
    /// header, missing types refused, and chains of references at most
    /// [`DEFAULT_MAX_DEPTH`](Config::DEFAULT_MAX_DEPTH) long.
    pub fn new() -> Config {
        Config {
            crate_path: "::hollow_native".to_owned(),
            derive_path: "::hollow_native::Hollow".to_owned(),
            visibility: "pub".to_owned(),
            header: None,
            allow_missing_types: false,
            max_depth: Config::DEFAULT_MAX_DEPTH,
        }
    }

    /// The path of this crate in the generated code (`SetOf`, `MapOf`, and
    /// the derive's `crate` option when it is not `::hollow_native`), for a
    /// crate renamed or re-exported.
    pub fn crate_path(mut self, path: impl Into<String>) -> Config {
        self.crate_path = path.into();
        self
    }

    /// The path of the derive macro in the generated `#[derive(...)]`.
    pub fn derive_path(mut self, path: impl Into<String>) -> Config {
        self.derive_path = path.into();
        self
    }

    /// The visibility of the generated structs and their fields: `pub` (the
    /// default), `pub(crate)`, or `""` for private. The derive gives the
    /// handles the structs' visibility and each getter its field's.
    pub fn visibility(mut self, visibility: impl Into<String>) -> Config {
        self.visibility = visibility.into();
        self
    }

    /// Text the output starts with, each of its lines as a `//` comment: a
    /// license line, say (`"SPDX-License-Identifier: Apache-2.0"`).
    pub fn header(mut self, text: impl Into<String>) -> Config {
        self.header = Some(text.into());
        self
    }

    /// Whether a type the schemas reference but do not hold is generated as
    /// a struct without fields (see the [module](self) documentation)
    /// rather than refused with [`Error::MissingType`]: for the schemas of a
    /// filtered read state.
    pub fn allow_missing_types(mut self, allow: bool) -> Config {
        self.allow_missing_types = allow;
        self
    }

    /// The longest chain of references the data model may have, from any
    /// type (a field's reference, a collection's element, a map's key or
    /// value: one step each); a deeper one is refused with
    /// [`Error::TooDeep`]. See the [module](self) documentation, "Limits":
    /// raise it together with the `recursion_limit` of the crate that
    /// compiles the output.
    pub fn max_depth(mut self, depth: usize) -> Config {
        self.max_depth = depth;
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
/// [module](self) documentation describes: one struct per object type, in
/// type name order, the same text for the same schemas and configuration.
///
/// ```
/// use hollow_native::{codegen, schema};
///
/// let schemas = schema::parse_all(
///     "Movie @PrimaryKey(id) { long id; string title; Tags tags; }
///      Tags Set<Tag> @HashKey(name);
///      Tag { string name; long weight; }",
/// )?;
/// let source = codegen::generate(&schemas, &codegen::Config::new())?;
/// assert!(source.contains("pub struct Movie {"));
/// assert!(source.contains(
///     "    #[hollow(type_name = \"Tags\", hash_key = \"name\")]\n    pub tags: Option<::hollow_native::model::SetOf<Tag>>,"
/// ));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Errors
///
/// [`Error::DuplicateType`], [`Error::MissingType`] (unless
/// [`Config::allow_missing_types`]), [`Error::CircularReference`],
/// [`Error::InvalidKeyPath`], [`Error::TooDeep`] and [`Error::TooLarge`].
pub fn generate(schemas: &[Schema], config: &Config) -> Result<String, Error> {
    let plan = Plan::new(schemas, config)?;
    let mut out = String::new();
    if let Some(header) = &config.header {
        for line in header.split(['\n', '\r']) {
            if line.is_empty() {
                out.push_str("//\n");
            } else {
                out.push_str("// ");
                out.push_str(line);
                out.push('\n');
            }
        }
        out.push('\n');
    }
    out.push_str(
        "// Generated by `hollow_native::codegen` from Hollow schemas: do not edit, generate again.\n",
    );
    let vis = if config.visibility.is_empty() {
        String::new()
    } else {
        format!("{} ", config.visibility)
    };
    for s in &plan.structs {
        out.push('\n');
        let doc = match plan.types[s.name].shape {
            plan::Shape::Object(schema) => format!(
                "The Hollow type {}:\n\n{}",
                names::doc_code(s.name),
                names::doc_code_block(&schema.to_string())
            ),
            _ => format!(
                "{}: a type the schemas reference but do not hold (filtered out, say). Its fields are unknown, so it has none: a reference to it reads as a handle with the referenced ordinal.",
                names::doc_code(s.name)
            ),
        };
        push_doc(&mut out, "", &doc);
        if s.ident.len() > 1 && !s.ident.contains(|c: char| c.is_ascii_lowercase()) {
            // A name in capitals (`URL`) is kept as it is, so that it stays
            // apart from `Url`; clippy would have it in camel case.
            out.push_str("#[allow(clippy::upper_case_acronyms)]\n");
        }
        if s.fields.iter().any(|f| f.complex) {
            // Collections nested deep enough for clippy's taste (the
            // schemas nest them so).
            out.push_str("#[allow(clippy::type_complexity)]\n");
        }
        out.push_str(&format!(
            "#[derive(Clone, Debug, Default, PartialEq, {})]\n",
            config.derive_path
        ));
        let mut options = Vec::new();
        if s.ident != s.name {
            options.push(format!("name = {}", string_literal(s.name)));
        }
        if let KeyForm::Paths(paths) = &s.key {
            options.push(format!("primary_key = {}", paths_literal(paths)));
        }
        if let Some(handle) = &s.handle {
            options.push(format!("handle = {}", string_literal(handle)));
        }
        if config.crate_path != "::hollow_native" {
            options.push(format!("crate = {}", string_literal(&config.crate_path)));
        }
        push_options(&mut out, "", &options);
        if s.fields.is_empty() {
            out.push_str(&format!("{vis}struct {} {{}}\n", s.ident));
            continue;
        }
        out.push_str(&format!("{vis}struct {} {{\n", s.ident));
        for (i, f) in s.fields.iter().enumerate() {
            push_doc(
                &mut out,
                "    ",
                &names::doc_code(&format!("{} {}", f.field_type, f.name)),
            );
            let mut options = Vec::new();
            if f.rename {
                options.push(format!("name = {}", string_literal(f.name)));
            }
            if matches!(&s.key, KeyForm::Fields(positions) if positions.contains(&i)) {
                options.push("key".to_owned());
            }
            if f.inline {
                options.push("inline".to_owned());
            }
            push_parts(&mut options, &f.parts);
            push_options(&mut out, "    ", &options);
            out.push_str(&format!("    {vis}{}: {},\n", f.ident, f.rust_type));
        }
        out.push_str("}\n");
    }
    Ok(out)
}

/// Appends `#[hollow(...)]` with `options`, if any, indented by `indent`:
/// on one line, or one option per line when they are longer than rustfmt
/// keeps on one (70 columns, its `attr_fn_like_width`), as rustfmt writes
/// it.
fn push_options(out: &mut String, indent: &str, options: &[String]) {
    if options.is_empty() {
        return;
    }
    let joined = options.join(", ");
    let line = format!("{indent}#[hollow({joined})]");
    if joined.len() <= 70 && line.len() <= 100 {
        out.push_str(&line);
        out.push('\n');
        return;
    }
    out.push_str(indent);
    out.push_str("#[hollow(\n");
    for (i, option) in options.iter().enumerate() {
        out.push_str(indent);
        out.push_str("    ");
        out.push_str(option);
        out.push_str(if i + 1 < options.len() { ",\n" } else { "\n" });
    }
    out.push_str(indent);
    out.push_str(")]\n");
}

/// Appends `doc` as `#[doc = "..."]` attributes, one per line, indented by
/// `indent`: rustdoc joins them, and a name cannot end one early.
fn push_doc(out: &mut String, indent: &str, doc: &str) {
    for line in doc.split('\n') {
        out.push_str(indent);
        out.push_str("#[doc = ");
        out.push_str(&string_literal(line));
        out.push_str("]\n");
    }
}

/// Field paths as an option value: one string with commas when every path
/// reads back from it (no comma, no surrounding space, not empty), a list
/// of strings otherwise.
fn paths_literal(paths: &[String]) -> String {
    let plain = paths
        .iter()
        .all(|p| !p.is_empty() && !p.contains(',') && p.trim() == p);
    if plain {
        string_literal(&paths.join(", "))
    } else {
        let items: Vec<String> = paths.iter().map(|p| string_literal(p)).collect();
        format!("[{}]", items.join(", "))
    }
}

/// Appends the options of a referenced type: its name, its hash key, and
/// its parts' options, a part whose only option is its name written
/// `element_type_name = "..."` (`key_type_name`, `value_type_name`).
fn push_parts(options: &mut Vec<String>, parts: &Parts) {
    if let Some(name) = &parts.type_name {
        options.push(format!("type_name = {}", string_literal(name)));
    }
    if let Some(paths) = &parts.hash_key {
        options.push(format!("hash_key = {}", paths_literal(paths)));
    }
    let nested = [
        (&parts.element, "element_type_name", "element"),
        (&parts.map_key, "key_type_name", "map_key"),
        (&parts.map_value, "value_type_name", "map_value"),
    ];
    for (part, name_option, option) in nested {
        let Some(part) = part else { continue };
        if part.is_name_only() {
            let name = part.type_name.as_deref().unwrap_or_default();
            options.push(format!("{name_option} = {}", string_literal(name)));
        } else {
            let mut inner = Vec::new();
            push_parts(&mut inner, part);
            options.push(format!("{option}({})", inner.join(", ")));
        }
    }
}

/// The identifiers [`generate`] gives a data model: what each schema type
/// is in Rust, and how to read it, for tools that write code against
/// generated structs (the parity driver's generated-API dump does). One
/// entry per schema given, in type name order.
///
/// ```
/// use hollow_native::{codegen, schema};
///
/// let schemas = schema::parse_all(
///     "Movie { long id; string type; Tags tags; } Tags List<String>; String { string value; }",
/// )?;
/// let names = codegen::names(&schemas, &codegen::Config::new())?;
/// let movie = &names[0];
/// assert_eq!((movie.name(), movie.rust_type()), ("Movie", "Movie"));
/// assert_eq!(movie.getters(), ["id", "r#type", "tags"]);
/// assert_eq!(names[1].rust_type(), "HString");
/// assert_eq!(names[2].rust_type(), "Vec<HString>");
/// assert_eq!(
///     names[2].options(),
///     "::hollow_native::model::FieldOptions::new().with_type_name(\"Tags\")"
/// );
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Errors
///
/// As [`generate`].
pub fn names(schemas: &[Schema], config: &Config) -> Result<Vec<TypeNames>, Error> {
    let plan = Plan::new(schemas, config)?;
    let mut sorted: Vec<&Schema> = schemas.iter().collect();
    sorted.sort_by(|a, b| a.name().cmp(b.name()));
    let structs: std::collections::HashMap<&str, &plan::Struct<'_>> =
        plan.structs.iter().map(|s| (s.name, s)).collect();
    Ok(sorted
        .into_iter()
        .map(|schema| {
            let name = schema.name();
            let getters = structs
                .get(name)
                .map(|s| s.fields.iter().map(|f| f.ident.clone()).collect())
                .unwrap_or_default();
            TypeNames {
                schema: schema.clone(),
                rust_type: plan.rust_type(name),
                options: options_expr(&plan.parts(name), &config.crate_path),
                getters,
            }
        })
        .collect())
}

/// The `FieldOptions` constant expression of `parts`.
fn options_expr(parts: &Parts, crate_path: &str) -> String {
    let mut expr = format!("{crate_path}::model::FieldOptions::new()");
    if let Some(name) = &parts.type_name {
        expr.push_str(&format!(".with_type_name({})", string_literal(name)));
    }
    if let Some(paths) = &parts.hash_key {
        let items: Vec<String> = paths.iter().map(|p| string_literal(p)).collect();
        expr.push_str(&format!(".with_hash_key(&[{}])", items.join(", ")));
    }
    for (part, method) in [
        (&parts.element, "with_element"),
        (&parts.map_key, "with_map_key"),
        (&parts.map_value, "with_map_value"),
    ] {
        if let Some(part) = part {
            expr.push_str(&format!(".{method}(&{})", options_expr(part, crate_path)));
        }
    }
    expr
}

/// What [`generate`] calls one schema type in Rust ([`names`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeNames {
    schema: Schema,
    rust_type: String,
    options: String,
    getters: Vec<String>,
}

impl TypeNames {
    /// The Hollow type's name.
    pub fn name(&self) -> &str {
        self.schema.name()
    }

    /// The type's schema, as given.
    pub fn schema(&self) -> &Schema {
        &self.schema
    }

    /// The Rust type that maps to it, as written in the generated code: the
    /// struct of an object type (`Movie`, `HString`), the collection type
    /// of a list, set or map (`Vec<Actor>`,
    /// `::hollow_native::model::SetOf<Tag>`).
    pub fn rust_type(&self) -> &str {
        &self.rust_type
    }

    /// The options [`rust_type`](TypeNames::rust_type) maps to the type
    /// with, as a constant expression of
    /// [`FieldOptions`](crate::model::FieldOptions): what
    /// [`Model::with_options`](crate::model::Model::with_options) takes to
    /// read the type's records as the root of a model. No option for an
    /// object type.
    pub fn options(&self) -> &str {
        &self.options
    }

    /// The getters of an object type's handle, one per field of its
    /// [schema](TypeNames::schema), in order, as written in source
    /// (`r#type`); empty for other kinds.
    pub fn getters(&self) -> &[String] {
        &self.getters
    }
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
    /// A primary key or hash key path does not lead to a field: the
    /// generated model would be refused when it is described.
    InvalidKeyPath {
        /// The type that declares the key.
        type_name: String,
        /// The path.
        path: String,
        /// Why it does not resolve.
        reason: String,
    },
    /// A type begins a chain of references longer than
    /// [`Config::max_depth`]: the generated source would exceed the
    /// compiler's recursion limit (see the [module](self) documentation,
    /// "Limits").
    TooDeep {
        /// The first type found to begin a chain that long (the types that
        /// reference it begin longer ones).
        type_name: String,
        /// The limit.
        limit: usize,
    },
    /// A reference to the type would be written as a Rust type of more
    /// than `limit` nested collections (a map of maps doubles them at each
    /// level).
    TooLarge {
        /// The type.
        type_name: String,
        /// The limit.
        limit: usize,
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
            Error::InvalidKeyPath {
                type_name,
                path,
                reason,
            } => write!(
                f,
                "key path {path} of type {type_name} does not resolve: {reason}"
            ),
            Error::TooDeep { type_name, limit } => write!(
                f,
                "type {type_name} begins a chain of references longer than {limit}, the most the generated source compiles with"
            ),
            Error::TooLarge { type_name, limit } => write!(
                f,
                "type {type_name} would be written as a Rust type of more than {limit} nested collections"
            ),
        }
    }
}

impl error::Error for Error {}
