// SPDX-License-Identifier: Apache-2.0

//! The typed layer: Rust types mapped to Hollow types, written through the
//! object mapper and read through zero-copy typed handles.
//!
//! `#[derive(Hollow)]` (the `derive` feature, which re-exports the macro of
//! the crate `hollow-native-derive` as `hollow_native::Hollow`) on a struct or a
//! fieldless enum implements the traits of this module, and that single
//! implementation gives three things:
//!
//! - **the schemas** the type maps to, with Java's mapping rules, so that the
//!   same model gives the same schemas in Java, Go and Rust ([`Model::schemas`],
//!   [`WriteState::register`](crate::write::WriteState::register));
//! - **the object mapper**: [`Writer::add`](crate::write::Writer::add) adds a
//!   value and every record it references, depth first, and returns its
//!   ordinal (Java's `HollowObjectMapper.add`);
//! - **the typed read API**: a [`View`] binds the type to one
//!   [`ReadState`](crate::read::ReadState) and hands out `Copy` handles (`MovieRef<'a>`) whose
//!   getters read fields in place (Java's generated `MovieAPI` and `Movie`),
//!   [typed indexes](PrimaryKeyIndex) return handles, and
//!   [`read_owned`](HollowType::read_owned) turns a handle back into a value
//!   (Java's `HollowObjectMapper.readHollowRecord`).
//!
//! For a data model that exists only as schemas (a Java producer's, say),
//! [`crate::codegen`] turns the schema text into Rust structs annotated for
//! the derive, at build time; the derive is then the only implementation of
//! the mapping, and the generated structs map back to the same schemas.
//!
//! The examples `derive_movie.rs` and `derive_mapped.rs` use it end to
//! end (`cargo run --example derive_movie --features derive -- DIR`).
//!
//! # What an application uses, and what the derive calls
//!
//! An application names the traits in `#[derive(Hollow)]` and its bounds,
//! and uses:
//!
//! - [`Model`] (describe once, bind to a state), [`View`] (a model bound to
//!   one version, a consumer attachment), and the handles the derive
//!   generates (`MovieRef<'a>`) with [`ListRef`], [`SetRef`], [`MapRef`] and
//!   [`EnumRef`];
//! - the typed indexes [`PrimaryKeyIndex`], [`UniqueIndex`], [`HashIndex`],
//!   and their consumer attachments, which a model gives
//!   ([`Model::primary_key_index`], [`Model::unique_index`],
//!   [`Model::hash_index`], [`Model::hash_index_with_select`], each an
//!   [`AttachIndex`]): `consumer.attach(movies.primary_key_index())`;
//! - [`SetOf`] and [`MapOf`] for collections without a total order, and
//!   [`Error`];
//! - [`Writer::add`](crate::write::Writer::add) and
//!   [`WriteState::register`](crate::write::WriteState::register) on the
//!   write side.
//!
//! The rest is the runtime that generated code calls, documented for the
//! reader of an expansion: [`Describe`], [`ObjectDescribe`],
//! [`FieldDescribe`], [`FieldOptions`] and [`ObjectOptions`] (describing);
//! [`AddContext`], [`ObjectWriter`] and [`FieldWriter`] (adding);
//! [`BindContext`], [`ObjectBind`], [`FieldBind`] and the bound views
//! [`ObjectView`], [`InlineView`], [`RefView`], [`BoxedView`],
//! [`EnumView`], [`ListView`], [`SetView`], [`MapView`] with [`RecordAt`]
//! (reading); and
//! the modes [`Standard`] and [`Inline`]. An application need not name them.
//!
//! # A first example
//!
//! ```ignore
//! use std::collections::HashSet;
//!
//! use hollow_native::Hollow;
//!
//! #[derive(Hollow)]
//! struct Movie {
//!     #[hollow(key)]
//!     id: i64,
//!     #[hollow(inline)]
//!     title: String,
//!     release_year: i32,
//!     actors: HashSet<Actor>,
//! }
//!
//! #[derive(Hollow, PartialEq, Eq, Hash, PartialOrd, Ord)]
//! struct Actor {
//!     #[hollow(key)]
//!     actor_id: i64,
//!     #[hollow(inline)]
//!     actor_name: String,
//! }
//! ```
//!
//! maps to the schemas of the documentation's movie model:
//!
//! ```text
//! Actor @PrimaryKey(actorId) { long actorId; string actorName; }
//! SetOfActor Set<Actor> @HashKey(actorId);
//! Movie @PrimaryKey(id) { long id; string title; int releaseYear; SetOfActor actors; }
//! ```
//!
//! and generates a handle `MovieRef<'a>` with one getter per field
//! (`id() -> Option<i64>`, `title() -> Option<HollowStr<'a>>`,
//! `release_year() -> Option<i32>`, `actors() -> Option<SetRef<'a, Actor>>`)
//! and a typed primary key (`PrimaryKey::Key<'k> = i64`). With the `derive`
//! feature, the section [Examples](#examples) below runs this model end to
//! end.
//!
//! # The mapping
//!
//! The defaults are Java's `HollowObjectMapper`'s, which Go's struct mapping
//! follows too: a Rust type maps as the corresponding Java type does.
//!
//! ## Object fields
//!
//! | Rust field type | Java | Hollow field (default) | Null |
//! | --- | --- | --- | --- |
//! | `bool` | `boolean` | `boolean` | never |
//! | `i32`, `i16`, `i8`, `u16` | `int`, `short`, `byte`, `char` | `int` | never |
//! | `u8` | (none) | `int` | never |
//! | `i64` | `long` | `long` | never |
//! | `u32`, `u64` | (none) | `long` | never |
//! | `f32`, `f64` | `float`, `double` | `float`, `double` | never |
//! | `Vec<u8>` | `byte[]` | `bytes` | never |
//! | `Option<Vec<u8>>` | `byte[]` | `bytes` | `None` |
//! | `String` | `String` | reference to `String { string value; }` | never |
//! | `Option<String>` | `String` | reference to `String` | `None` |
//! | `Option<i32>`, `Option<u8>` | `Integer` | reference to `Integer { int value; }` | `None` |
//! | `Option<i64>`, `Option<u32>`, `Option<u64>` | `Long` | reference to `Long { long value; }` | `None` |
//! | `Option<i16>`, `Option<i8>`, `Option<u16>` | `Short`, `Byte`, `Character` | reference to `Short`, `Byte`, `Character` (`{ int value; }`) | `None` |
//! | `Option<bool>`, `Option<f32>`, `Option<f64>` | `Boolean`, `Float`, `Double` | reference to `Boolean`, `Float`, `Double` | `None` |
//! | `SystemTime` | `Date` | reference to `Date { long value; }`, milliseconds since the epoch | never |
//! | a derived struct `T` | a class | reference to `T`'s type | never |
//! | a derived enum `E` | an `enum` | reference to `E { string _name; }` | never |
//! | `Vec<T>` | `List<T>` | reference to `ListOf<T> List<T>` | never |
//! | `HashSet<T>`, `BTreeSet<T>` | `Set<T>` | reference to `SetOf<T> Set<T>` | never |
//! | `HashMap<K, V>`, `BTreeMap<K, V>` | `Map<K, V>` | reference to `MapOf<K>To<V> Map<K, V>` | never |
//! | [`SetOf<T>`], [`MapOf<K, V>`] | `Set<T>`, `Map<K, V>` | as a set or map, added in `Vec` order | never |
//! | `Option<T>` of any of these | | as `T` | `None` |
//! | `Box<T>`, `Arc<T>` | | as `T` | as `T` |
//!
//! `#[hollow(inline)]` stores a `String`, `Option<String>` or an `Option` of
//! a scalar in the record (Java's `@HollowInline`): `string`, or the
//! scalar's field type, null when `None`.
//!
//! A field that is not an `Option` is never null when written. Every typed
//! read still returns an `Option`, since the data may come from another
//! producer, or from a data model with a field this one lacks.
//!
//! `usize`, `isize` (their width depends on the platform), `char` (Java's
//! `char` is a UTF-16 code unit: use `u16`), `&str`, tuples, arrays and
//! `Rc` are refused, as types that do not implement [`Field`].
//!
//! ## Elements, keys and values
//!
//! A list or set element, and a map key or value, is a record of its own
//! type ([`HollowType`]): scalars are referenced as their boxed types
//! (`Vec<i32>` is `ListOfInteger List<Integer>`; `i16` is `Short`, `u16`
//! `Character`, `u32` and `u64` `Long`), `String` as `String`, `SystemTime`
//! as `Date`, structs, enums and collections as themselves. Elements are
//! never null: `Option` elements, and `u8` elements (`Vec<u8>` is `bytes`),
//! are refused.
//!
//! ## Type names
//!
//! A struct or enum is named by its Rust identifier (without `r#`), or by
//! its `name` option (Java's `@HollowTypeName` on a class). A scalar is named after its
//! boxed type (`Integer`, `Long`, `Short`, `Byte`, `Character`, `Boolean`,
//! `Float`, `Double`), `String` and `SystemTime` (`Date`) after theirs. A
//! collection is named after the names of its element types by default:
//! `ListOf<E>`, `SetOf<E>`, `MapOf<K>To<V>`, with the element's default name
//! (a struct's `name` option counts, a field's `element_type_name` does not),
//! as Java names them. A field's `type_name` names the type it references
//! (Java's `@HollowTypeName` on a field), `element_type_name` the elements of
//! a list or set (`@HollowCollectionTypeName`), `key_type_name` and
//! `value_type_name` those of a map (`@HollowMapTypeName`). A collection
//! nested in a collection is named, and hashed, by the part options:
//! `Vec<SetOf<Tag>>` with `#[hollow(element(type_name = "TagSet",
//! hash_key = ""))]` is a list of sets named `TagSet`, hashed by ordinal
//! (`element_type_name = "X"` is `element(type_name = "X")` written
//! short; giving both is refused when the model is described). Java's
//! annotations cannot shape a nested collection; schemas can, and
//! [`crate::codegen`] uses these options to express any of them.
//!
//! Two different schemas must not share a name: describing a model whose
//! types map two schemas to one name is an [`Error::NameConflict`]. Two Rust
//! types that map to the same schema may (`i32` and `u8` elements are both
//! `Integer`).
//!
//! A field is named by its `name` option, or by its Rust name in lower camel
//! case, Java's convention: `release_year` is `releaseYear`. The rule:
//! without the `r#` of a raw identifier, leading underscores are kept, the
//! rest is split at underscores, empty parts are dropped, and every part
//! after the first starts with its first character in upper case (`_name`,
//! `crew_by_name` → `crewByName`, `x2_y` → `x2Y`, `type_` → `type`).
//!
//! ## Primary keys and hash keys
//!
//! The `key` option makes a field part of the type's primary key, in field
//! order (Java's `@HollowPrimaryKey`); `primary_key = "country.code, year"`
//! on the struct declares it as field paths instead, for a key that reaches
//! into referenced types or is not in field order. A key made of `key`
//! fields gets a compile-time checked key type ([`PrimaryKey`]); `key` is
//! therefore allowed on fields whose type has a key form ([`KeyField`]:
//! scalars, strings, bytes, enums and dates, and their `Option`s), and a key
//! through a reference is declared with `primary_key`, whose indexes take
//! dynamically typed keys. Keys are not enforced: add the
//! [duplicate](crate::producer::validation::DuplicateDataDetectionValidator)
//! and [null key](crate::producer::validation::NullPrimaryKeyFieldValidator)
//! validators.
//!
//! A set (a map) whose elements (keys) map to an object type is hashed by
//! default by that type's primary key or, for a type with a single field
//! that is not a reference (the boxed types, `Date`, enums), by that field:
//! Java's default hash key. `hash_key = "a, b.c"` declares another,
//! `hash_key = ""` none (hashed by ordinal).
//!
//! ## Shards
//!
//! `shards = N` on a struct pins the shard count of its type, on a
//! collection field that of the collection type (Java's
//! `@HollowShardLargeType`); `N` is a positive power of two. Two pins of one
//! type that differ are an [`Error::ShardConflict`].
//!
//! ## Determinism
//!
//! The same values always give the same blobs: a list is added in order, a
//! `BTreeSet` or `BTreeMap` in its order, and a `HashSet` or `HashMap` in the
//! order of its elements (keys) sorted by [`Ord`], which their mapping
//! therefore requires (where Java and Go follow the hash table's iteration
//! order, which varies). Element types without a total order, such as
//! structs with float fields, go in a [`SetOf<T>`] (a set added in the
//! order of its `Vec`), map entries in a [`MapOf<K, V>`]; both nest at any
//! depth, as any collection does (`Vec<SetOf<Tag>>` is
//! `ListOfSetOfTag List<SetOfTag>`).
//!
//! ## What is null, and values that are refused
//!
//! Only `None` is written as null. Values Hollow would read back as
//! something else are refused with [`write::Error::Value`]
//! rather than stored:
//!
//! - `i32::MIN` in any field, element, key or value stored as an `int`, and
//!   `i64::MIN` in one stored as a `long`: Hollow reads them as null (Java's
//!   mapper stores null silently);
//! - a `u64` above `i64::MAX`, which a `long` cannot hold;
//! - a `SystemTime` with a part below the millisecond, or beyond `i64`
//!   milliseconds from the epoch: a `Date` holds milliseconds.
//!
//! NaN is stored as Java's canonical NaN, a value, and `i16::MIN`, `i8::MIN`
//! and `0u16` as themselves (Java's mapper stores null for all of these,
//! Go's as Rust's).
//!
//! ## Circular references
//!
//! Hollow has none, and a derived type that references itself, directly or
//! through others (`struct Node { next: Option<Box<Node>> }`), does not
//! compile: its bound view would contain itself (`error[E0275]: overflow
//! evaluating the requirement <Node as HollowType>::TypeView == _`). An
//! implementation of [`HollowType`] that is not derived and references
//! itself is refused when it is described, with an
//! [`Error::CircularReference`] naming the cycle.
//!
//! The same recursion bounds how deep a data model compiles: with Rust's
//! default `recursion_limit` (128), a chain of about 30 references through
//! structs, or 60 through collections, fails with `error[E0275]`;
//! `#![recursion_limit = "256"]` at the crate root about doubles both
//! ([`crate::codegen`] refuses chains longer than 24).
//!
//! # The derive's attributes
//!
//! `#[derive(Hollow)]` applies to a struct with named fields and no generic
//! parameters or lifetimes, and to an enum whose variants have no fields.
//! Options are given in `#[hollow(...)]` attributes, separated by commas,
//! in any number of attributes; values are string literals except `shards`,
//! an integer literal, and the part options `element(...)`, `map_key(...)`
//! and `map_value(...)`, whose options are in parentheses. Field paths
//! (`primary_key`, `hash_key`) are one string with commas (`"a, b.c"`, each
//! path trimmed) or a list of strings (`["a", "b.c"]`, each taken as
//! written, for field names with commas or spaces).
//!
//! ## On a struct
//!
//! | Option | Java | Effect |
//! | --- | --- | --- |
//! | `name = "Name"` | `@HollowTypeName(name = "Name")` on the class | Names the type. |
//! | `primary_key = "a, b.c"` | `@HollowPrimaryKey(fields = {"a", "b.c"})` | Declares the primary key as field paths; excludes field-level `key`. |
//! | `shards = N` | `@HollowShardLargeType(numShards = N)` | Pins the type's shard count. |
//! | `handle = "Ident"` | | Names the generated handle type (default: the struct's identifier followed by `Ref`). |
//! | `crate = "path"` | | The path of this crate in the expansion (default `::hollow_native`), for a crate renamed or re-exported. |
//!
//! ## On a field
//!
//! | Option | Java | Applies to | Effect |
//! | --- | --- | --- | --- |
//! | `name = "field"` | the Java field's name | any field | Names the field. |
//! | `key` | `@HollowPrimaryKey` | [`KeyField`] types | Part of the primary key, in field order. |
//! | `inline` | `@HollowInline` | strings, `Option`s of scalars (no effect on scalars) | Stored in the record ([`Field<Inline>`](mode::Inline)). |
//! | `type_name = "Name"` | `@HollowTypeName` on a field | referenced fields | Names the referenced type. |
//! | `element_type_name = "Name"` | `@HollowCollectionTypeName(elementTypeName)` | lists, sets | Names the element type. |
//! | `key_type_name = "Name"` | `@HollowMapTypeName(keyTypeName)` | maps | Names the key type. |
//! | `value_type_name = "Name"` | `@HollowMapTypeName(valueTypeName)` | maps | Names the value type. |
//! | `hash_key = "a, b.c"` | `@HollowHashKey(fields)` | sets, maps | The hash key; `""` for none. |
//! | `shards = N` | `@HollowShardLargeType` on a field | lists, sets, maps | Pins the collection type's shard count. |
//! | `element(...)` | | lists and sets of collections | The options of the element type: `type_name`, `hash_key`, `shards`, and its own `element_type_name`, `element(...)`, ... ([`FieldOptions::with_element`]). |
//! | `map_key(...)`, `map_value(...)` | | maps | The same, for a map's key and value types. |
//! | `skip` | `transient`, `@HollowTransient` | any field | Not mapped; [`read_owned`](HollowType::read_owned) fills it with `Default::default()`. |
//!
//! ## On an enum and its variants
//!
//! `name` and `crate` on the enum, as on a struct; `name = "VALUE"` on a
//! variant gives the `_name` it is written as (default: the variant's
//! identifier; Java's is the constant's name, so a model shared with Java
//! names its variants `#[hollow(name = "DRAMA")] Drama`).
//!
//! ## Errors
//!
//! The derive refuses, at compile time, with a message on the offending
//! option or field that says what to write instead: an unknown option, an
//! option given twice, an option on an item it does not apply to (`key` on
//! an enum, `primary_key` on a field), a value of the wrong form, `inline`
//! together with `type_name` or the collection options, `skip` with any
//! other option, `key` with the struct's `primary_key`, an empty name,
//! `shards` that is not a power of two, more than twelve `key` fields (a
//! typed key is a tuple of up to twelve), two fields (or variants) with
//! one name, a field named `ordinal`, `located` or `read_owned` (the
//! handle's methods), a struct that names itself in a field's type (`Self`, or its
//! identifier, at any depth), generic parameters, lifetimes, tuple, unit
//! and `#[repr(packed)]` structs, unions, and enum variants with fields.
//!
//! The trait system refuses, at compile time, a field type that does not
//! implement [`Field`] in the mode its options select (`inline` on a
//! `Vec<T>`, an unsupported type), and `key` on a type without a key form
//! ([`KeyField`]), with a message that names the option (with the `derive`
//! feature, the section [Examples](#examples) pins each message with real
//! derive input).
//!
//! Describing the model ([`Model::new`], the first add of the type)
//! refuses, with an [`Error`]: `type_name` on an inline field,
//! `element_type_name` on a map, `key_type_name` or `value_type_name` on a
//! list or set, `hash_key` on a list, `shards` on a field that is not a
//! collection, key paths that do not resolve, name and shard conflicts,
//! and circular references.
//!
//! # What the derive expands to
//!
//! A derive sees one item at a time, so everything that needs another
//! type's definition goes through trait items and is resolved when the
//! model is described or bound, never by the macro looking at other types:
//!
//! - a collection's name and an element's name come from
//!   [`HollowType::type_name`] of the element types, at run time;
//! - a default hash key comes from the element type's schema, which the
//!   [`Describe`] context holds once the element type is described;
//! - key paths are checked against the described schemas;
//! - the handle type of a referenced field is `<F as Field<M>>::Value<'a>`,
//!   an associated type of the field's type;
//! - a handle built from a reference keeps its ordinal even when the state
//!   does not hold the referenced type (filtered out): its getters read
//!   `None`, as Java's generated API reads a missing type;
//! - the key type of a primary key is built from `<F as KeyField>::Key<'k>`
//!   of the key fields.
//!
//! For a struct, the derive generates `impl HollowType` (with
//! [`all`](HollowType::all), which hands out handles whose records are
//! located), `impl Field` (a non-null reference), `impl PrimaryKey` when its
//! key is made of `key` fields, and the handle struct (the bound view and a
//! [`RecordAt`]) with one `#[inline(always)]` getter per field and
//! `read_owned`; for an enum, `impl HollowType`, `impl Field`,
//! `impl HollowEnum` and `impl KeyField`. Generated code calls only the
//! items of this module (`cargo expand` shows the expansion of a model).
//!
//! The expansion is hygienic: inside the `const _: () = { ... };` block
//! that holds the implementations, it imports nothing but this module as
//! `__model`, names `Result`, `Option`, `Cow` and `Default` by their full
//! paths, and calls trait methods and getters by path, so that a model
//! module with its own `Result` alias, types named `Inline` or `Ordinal`,
//! fields named after trait methods (`clone`, `fmt`, `into`), or
//! `#![no_implicit_prelude]`, compiles. The field types are the user's
//! tokens, resolved where the struct is. The handle has the struct's
//! visibility and each getter its field's; every mapped field's type must
//! be at least as visible as the struct (the struct's `HollowType`
//! implementation names its view; a less visible one is
//! `error[E0446]`: make the type as visible, or `skip` the field).
//!
//! # Typed reads
//!
//! A [`View`] binds a type, and every type it references, to one
//! [`ReadState`](crate::read::ReadState) once: it finds each type state and
//! resolves each field's position and type. A handle is then a reference to
//! its type's bound view and where its record is ([`RecordAt`], `Copy`,
//! four words for a struct): the record located by the iteration that
//! handed it out ([`View::all`]), so that each getter is one by-position
//! read with no lookup, no allocation and no type check; or, for a handle
//! a reference field returned, the referenced ordinal, located when a
//! getter reads it, so that following a reference to read only its ordinal
//! costs nothing more. Collections iterate typed values. A type the state
//! does not hold binds to nothing and reads as having no records; a field
//! it does not hold, or holds with another type, reads as null, and a
//! collection type it holds with other element, key or value types reads
//! as absent (its handles empty): Java's missing-type behaviour. Binding
//! never fails.
//!
//! A handle that holds an ordinal (from a reference, a collection,
//! [`View::get`] or an index) locates its record at each getter; the
//! derive's `located()` (`movie.located()`, [`ObjectView::locate`]) returns
//! the same handle with its record located once, for reads of several
//! fields: measured on a referenced struct of six fields, `read_owned`,
//! which uses it, is 12% faster.
//!
//! A [`PrimaryKeyIndex`] indexes the key the model declares, as Java's
//! generated index does, whatever key the state's schema declares: a
//! state whose type lacks a key field of the model, or holds it with
//! another type, cannot be indexed ([`index::Error::InvalidFieldPath`](crate::index::Error::InvalidFieldPath)).
//! [`UniqueIndex::primary_key`] indexes the key the state declares.
//!
//! Measured on the parity suite's performance dataset (40,000 records of
//! its catalog model), reading every field of every record through
//! handles costs no more than reading them by position (see the driver's
//! `bench --workload read-all-typed`).
//!
//! | Rust field type | Its getter returns |
//! | --- | --- |
//! | `bool` | `Option<bool>` |
//! | `i32`, `i16`, `i8`, `u16`, `u8` | `Option<i32>`, the stored `int` |
//! | `i64`, `u32`, `u64` | `Option<i64>`, the stored `long` |
//! | `f32`, `f64` | `Option<f32>`, `Option<f64>` |
//! | `Vec<u8>` | `Option<&'a [u8]>` |
//! | `String` | `Option<HollowStr<'a>>` (through the `String` record, or inline) |
//! | `SystemTime` | `Option<SystemTime>` |
//! | a struct `T` | `Option<TRef<'a>>`, its handle |
//! | an enum `E` | `Option<EnumRef<'a, E>>` |
//! | `Vec<T>` | `Option<ListRef<'a, T>>` |
//! | `HashSet<T>`, `BTreeSet<T>`, `SetOf<T>` | `Option<SetRef<'a, T>>` |
//! | `HashMap<K, V>`, `BTreeMap<K, V>`, `MapOf<K, V>` | `Option<MapRef<'a, K, V>>` |
//! | `Option<X>`, `Box<X>`, `Arc<X>` | as `X` |
//!
//! Getters return the stored value; [`read_owned`](HollowType::read_owned)
//! converts it back to the Rust type, with range checks (an `int` that does
//! not fit an `i16` is an [`Error::OutOfRange`]) and with
//! [`Error::Null`] for a null in a field that is not an `Option`. It
//! allocates the strings, vectors and collections it returns.
//!
//! A [`View`] is immutable and reads exactly one version. It is a consumer
//! attachment: `consumer.attach(Model::<Movie>::new()?)` keeps one bound to
//! every version the consumer publishes, and updating it for the next
//! version reuses the bound view of every type whose state, and whose
//! referenced types' states, the delta did not change.
//!
//! # Coming from Java and Go
//!
//! | Java | Go | Rust |
//! | --- | --- | --- |
//! | `HollowObjectMapper.add(o)` | `write.AddStruct`, `WriteState.Add` | [`Writer::add`](crate::write::Writer::add) |
//! | `initializeTypeState(Class)`, `initializeDataModel(Class...)` | `RegisterStructTypes`, `InitializeDataModelFromStructs` | [`WriteState::register`](crate::write::WriteState::register), [`Producer::initialize_data_model_for`](crate::producer::Producer::initialize_data_model_for) |
//! | (the schemas of a class) | `write.StructSchemas` | [`Model::schemas`] |
//! | `readHollowRecord(record)` | (none) | [`HollowType::read_owned`] |
//! | `HollowAPIGenerator` | `hollow-codegen` | [`crate::codegen`] and the derive |
//! | `MovieAPI`, `new MovieAPI(engine)` | `movieapi.NewMovieAPI` | [`View`], [`Model::bind`] |
//! | `withGeneratedAPIClass`, `getAPI()` | `BindMovieAPI`, `Current()` | `consumer.attach(model)`, `bundle.get(&attachment)` |
//! | `getMovie(ordinal)`, `getAllMovie()` | `Movie(ordinal)`, `AllMovie()` | [`View::get`], [`View::all`] |
//! | `movie.getTitle()` returning null | `movie.Title()` returning `(v, ok)` | `movie.title()` returning `Option` |
//! | `HollowList`, `HollowSet`, `HollowMap` | generated list, set and map types | [`ListRef`], [`SetRef`], [`MapRef`] |
//! | `MoviePrimaryKeyIndex`, `UniqueKeyIndex`, `HashIndex` | `NewMoviePrimaryKeyIndex`, ... | [`PrimaryKeyIndex`], [`UniqueIndex`], [`HashIndex`]; attached with [`Model::primary_key_index`], [`Model::unique_index`], [`Model::hash_index`] |
#![cfg_attr(feature = "derive", doc = include_str!("examples.md"))]

use std::borrow::Cow;

use crate::read::{HollowStr, Key, ObjectRecord, Ordinal, OrdinalSet};
use crate::write;

mod add;
mod bind;
mod describe;
mod error;
mod handles;
mod impls;
mod index;
mod view;

pub use add::{AddContext, FieldWriter, ObjectWriter};
pub use bind::{
    BindContext, BoxedView, EnumView, FieldBind, InlineView, ListView, MapView, ObjectBind,
    ObjectView, RecordAt, RefView, SetView,
};
pub use describe::{Describe, FieldDescribe, FieldOptions, ObjectDescribe, ObjectOptions};
pub(crate) use describe::{Described, Shape};
pub use error::Error;
pub use handles::{EnumRef, ListRef, MapRef, SetRef};
pub use index::{AttachIndex, HashIndex, PrimaryKeyIndex, UniqueIndex};
pub use mode::{Inline, Mode, Standard};
pub use view::{Model, View};

/// A Rust type that maps to a Hollow type of its own: a record of it can be
/// added, referenced, and read back. Implemented by `#[derive(Hollow)]` for
/// structs and enums, and by this crate for the scalars, `String`,
/// `SystemTime`, the collections, `Box` and `Arc` (see the
/// [module](self) documentation for the mapping).
///
/// Its items are the three faces of the mapping, each called by this
/// crate's runtime, never per record by name:
///
/// - schema: [`type_name`](HollowType::type_name) and
///   [`describe`](HollowType::describe), run once per model;
/// - write: [`add`](HollowType::add), run per record;
/// - read: [`bind`](HollowType::bind) once per version, then
///   [`get`](HollowType::get) per record, and
///   [`read_owned`](HollowType::read_owned) on request.
#[diagnostic::on_unimplemented(
    message = "`{Self}` does not map to a Hollow type",
    label = "not a Hollow type",
    note = "derive `Hollow` for a struct or enum; elements of lists and sets, and keys and values of maps, cannot be `Option`s or `u8`"
)]
pub trait HollowType: Sized + 'static {
    /// The type bound to one read state: the type state and the resolved
    /// positions of its fields, with the bound views of the types it
    /// references. What a handle refers to.
    type TypeView: Send + Sync + 'static;

    /// What reading one record of the type yields: the generated handle for
    /// a struct, [`HollowStr`] for `String`, the value for a scalar,
    /// [`ListRef`], [`SetRef`] or [`MapRef`] for a collection, [`EnumRef`]
    /// for an enum.
    type Value<'a>: Copy;

    /// The type's name when no field option names it: a struct's identifier
    /// or `name` option, a scalar's boxed type, `ListOf<E>` for a list of
    /// `E`, ... (see the [module](self) documentation). Computed when the
    /// model is described.
    fn type_name() -> Cow<'static, str>;

    /// Describes the type's schema, named and configured as `cx` says, and
    /// the types it references: a struct calls [`Describe::object`] and then
    /// [`ObjectDescribe::field`] per field in declaration order.
    ///
    /// # Errors
    ///
    /// The [`Error`]s of describing: invalid options, name and shard
    /// conflicts, circular references.
    fn describe(cx: &mut Describe<'_>) -> Result<(), Error>;

    /// Adds the record of `self`, after the records it references, through
    /// `cx`, and returns its ordinal. A struct calls [`AddContext::object`],
    /// then [`Field::write`] for each field in declaration order, and
    /// [`ObjectWriter::add`].
    ///
    /// # Errors
    ///
    /// The errors of [`Writer::add`](crate::write::Writer::add).
    fn add(&self, cx: &mut AddContext<'_, '_>) -> Result<Ordinal, write::Error>;

    /// Binds the type to the read state `cx` holds. Never fails: a type the
    /// state lacks binds to nothing, a field it lacks to a null column.
    fn bind(cx: &mut BindContext<'_>) -> Self::TypeView;

    /// The ordinals of the type's records in the bound state; `None` when
    /// the state does not hold the type.
    fn populated_ordinals(view: &Self::TypeView) -> Option<&OrdinalSet>;

    /// Reads the record at `ordinal`. For a struct, an enum or a
    /// collection, the handle, which reads nothing yet: always `Some`, with
    /// the ordinal, and read as absent (getters `None`, collections empty)
    /// when `ordinal` holds no record or the state does not hold the type,
    /// as Java's generated API reads a reference to a missing type. For a
    /// one-field type such as `String`, the value, `None` when it is null
    /// or `ordinal` holds no record.
    fn get(view: &Self::TypeView, ordinal: Ordinal) -> Option<Self::Value<'_>>;

    /// Every record of the type, in ascending ordinal order: what
    /// [`View::all`] iterates. The default reads each populated ordinal
    /// with [`get`](HollowType::get); structs and collections override it to
    /// hand out handles whose records are located as the state's records
    /// are iterated, so that their reads locate nothing again.
    fn all(view: &Self::TypeView) -> impl Iterator<Item = Self::Value<'_>> + '_ {
        bind::maybe(Self::populated_ordinals(view).map(OrdinalSet::iter))
            .filter_map(move |ordinal| Self::get(view, ordinal))
    }

    /// Deserialises a record into an owned value (Java's
    /// `HollowObjectMapper.readHollowRecord`): allocates what the value
    /// owns, converts stored values with range checks, and fills `skip`
    /// fields with `Default::default()`.
    ///
    /// # Errors
    ///
    /// [`Error::Null`] for a null in a field that is not an `Option`,
    /// [`Error::OutOfRange`], [`Error::UnknownEnumName`], each wrapped in
    /// [`Error::Field`] naming where it was found.
    fn read_owned(value: Self::Value<'_>) -> Result<Self, Error>;
}

/// A Rust type that can be a field of a derived struct, in the mapping mode
/// `M` its options select: [`Standard`] by default, [`Inline`] with
/// `inline`.
///
/// Implemented by this crate for the field types of the
/// [mapping](self#object-fields), and by `#[derive(Hollow)]` for each
/// derived type (a non-null reference). A field is either stored in the
/// record (an inline scalar) or a reference to a record of another type;
/// the implementation decides which in [`describe`](Field::describe), and
/// the derive need not know.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be a Hollow field in mode `{M}`",
    label = "unsupported field type for these options",
    note = "`inline` applies to strings and `Option`s of scalars; see the mapping table of `hollow_native::model`"
)]
pub trait Field<M: Mode = Standard>: Sized {
    /// The field bound to one read state: its column, and for a reference
    /// the bound view of the referenced type.
    type View: Send + Sync + 'static;

    /// What the field's getter returns, inside an `Option` (see the
    /// [table](self#typed-reads)).
    type Value<'a>: Copy;

    /// Describes the field's type: [`FieldDescribe::inline`] for a scalar
    /// stored in the record, [`FieldDescribe::reference`] (and its set and
    /// map forms) for a reference, which describes the referenced type.
    ///
    /// # Errors
    ///
    /// As [`HollowType::describe`], and [`Error::InvalidOption`] for a
    /// field option that does not apply to the field's type.
    fn describe(cx: &mut FieldDescribe<'_>) -> Result<(), Error>;

    /// Writes the field of a record being added: sets an inline value, or
    /// adds the referenced records and sets the reference.
    ///
    /// # Errors
    ///
    /// [`write::Error::Value`] for a value the
    /// mapping refuses, and the errors of adding referenced records.
    fn write(&self, out: &mut FieldWriter<'_, '_>) -> Result<(), write::Error>;

    /// Binds the field to the read state of the object type that holds it.
    fn bind(cx: &mut FieldBind<'_>) -> Self::View;

    /// Reads the field of `record`, a record of the object type that holds
    /// it, located once by the handle's getter
    /// ([`ObjectView::record`]): `None` when the field is null or not in
    /// the state, or when the referenced record cannot be read.
    fn get<'a>(view: &'a Self::View, record: ObjectRecord<'a>) -> Option<Self::Value<'a>>;

    /// Converts what [`get`](Field::get) read back to the field's Rust type:
    /// `None` is `Ok(None)` for an `Option` and [`Error::Null`] otherwise.
    ///
    /// # Errors
    ///
    /// As [`HollowType::read_owned`].
    fn read_owned(value: Option<Self::Value<'_>>) -> Result<Self, Error>;
}

/// The mapping modes of a field, selected by its options. Sealed.
pub mod mode {
    /// A mapping mode: the second parameter of [`Field`](super::Field).
    pub trait Mode: sealed::Sealed + Send + Sync + 'static {}

    /// The default mapping of a field's type.
    #[derive(Debug)]
    pub enum Standard {}

    /// `#[hollow(inline)]`: a string, or an `Option` of a scalar, stored in
    /// the record (Java's `@HollowInline`).
    #[derive(Debug)]
    pub enum Inline {}

    impl Mode for Standard {}
    impl Mode for Inline {}

    /// The sealed-trait pattern: [`Mode`] cannot be implemented outside this
    /// crate.
    mod sealed {
        #[allow(
            unreachable_pub,
            reason = "sealed trait: public so that a public trait can extend it, unreachable by design"
        )]
        pub trait Sealed {}
        impl Sealed for super::Standard {}
        impl Sealed for super::Inline {}
    }
}

/// A field type with a key form: the Rust type a key value of the field is
/// given as, in a typed index lookup ([`PrimaryKey::Key`]). Implemented for
/// scalars (`i32` for `int` fields, `i64` for `long` fields, the type itself
/// otherwise), `String` (`&str`, inline or referenced), `Vec<u8>`
/// (`&[u8]`), `SystemTime` (`i64` milliseconds, the `Date` record's field),
/// derived enums (`&str`, the `_name`), and their `Option`s, `Box`es and
/// `Arc`s.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be a `#[hollow(key)]` field",
    note = "a key through a reference is declared with `#[hollow(primary_key = \"field.path\")]` on the struct"
)]
pub trait KeyField {
    /// The key form of the field's values.
    type Key<'k>: Key;
}

/// A type whose primary key is made of its own `key` fields, with the key
/// type checked at compile time: what [`PrimaryKeyIndex::find`] takes.
/// Implemented by `#[derive(Hollow)]` for such structs: the key form of the
/// single key field, or a tuple of them in key order (`(i64, &'k str)`).
pub trait PrimaryKey: HollowType {
    /// The key, as looked up.
    type Key<'k>: Key;
}

/// A fieldless enum mapped as Java maps an `enum`: to a type with the single
/// field `string _name`, holding the variant's name. Implemented by
/// `#[derive(Hollow)]`; the enum need not be `Copy` or `Clone`.
pub trait HollowEnum: HollowType {
    /// The `_name` each variant is written as, in declaration order: the
    /// variant at index `i` is written as `NAMES[i]`.
    const NAMES: &'static [&'static str];

    /// The variant at `index` in declaration order, `None` past the last.
    fn from_index(index: usize) -> Option<Self>;

    /// The `_name` the variant is written as.
    fn name(&self) -> &'static str;

    /// The variant written as `name`, or `None` for a name no variant has
    /// (a newer producer's).
    fn from_name(name: HollowStr<'_>) -> Option<Self> {
        Self::NAMES
            .iter()
            .position(|n| name == *n)
            .and_then(Self::from_index)
    }
}

/// A set whose elements are added in the order of the `Vec`: Java's
/// `Set<T>` for element types without a total order (structs with float
/// fields), which `HashSet` and `BTreeSet` need. It maps to
/// `SetOf<T> Set<T>` with `T`'s default hash key, as a field, an element, a
/// key or a value, and as the root of a [`Model`]. Elements given twice are
/// stored once; read back, they come in the set's bucket order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SetOf<T>(pub Vec<T>);

/// A map whose entries are added in the order of the `Vec`: Java's
/// `Map<K, V>` for key types without a total order, as [`SetOf`] is for
/// sets. It maps to `MapOf<K>To<V> Map<K, V>` with `K`'s default hash key.
/// Give each key once; read back, entries come in the map's bucket order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MapOf<K, V>(pub Vec<(K, V)>);

#[cfg(test)]
mod tests {
    use super::*;

    /// What readers share between threads is `Send + Sync`.
    #[test]
    fn types_are_send_and_sync() {
        fn check<T: Send + Sync>() {}
        check::<Model<String>>();
        check::<View<String>>();
        check::<View<Vec<i64>>>();
        check::<View<SetOf<f64>>>();
        check::<View<MapOf<String, f32>>>();
        check::<ListRef<'static, String>>();
        check::<SetRef<'static, i32>>();
        check::<MapRef<'static, String, i64>>();
        check::<PrimaryKeyIndex<String>>();
        check::<Error>();
    }
}
