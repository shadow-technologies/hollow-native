// SPDX-License-Identifier: Apache-2.0

//! Describing a model: the schemas Rust types map to, and the options that
//! shape them.

use std::fmt;

use super::{Error, Field, HollowType, Mode};
use crate::schema::FieldType;

/// The options of a field, as its `#[hollow(...)]` attribute gives them:
/// what [`ObjectDescribe::field`] passes to the field's type, and what
/// [`Model::with_options`](super::Model::with_options) gives a root type.
///
/// Generated code builds them as constants with the `const` builders:
///
/// ```
/// use hollow_native::model::FieldOptions;
///
/// const AWARDS: FieldOptions = FieldOptions::new()
///     .with_type_name("Awards")
///     .with_key_type_name("AwardName")
///     .with_value_type_name("AwardYear");
/// assert_eq!(AWARDS.type_name(), Some("Awards"));
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldOptions {
    type_name: Option<&'static str>,
    element_type_name: Option<&'static str>,
    key_type_name: Option<&'static str>,
    value_type_name: Option<&'static str>,
    hash_key: Option<&'static [&'static str]>,
    shards: Option<u32>,
}

impl FieldOptions {
    /// No options: the field's type maps by default.
    pub const fn new() -> FieldOptions {
        FieldOptions {
            type_name: None,
            element_type_name: None,
            key_type_name: None,
            value_type_name: None,
            hash_key: None,
            shards: None,
        }
    }

    /// `type_name = "..."`: names the referenced type.
    pub const fn with_type_name(mut self, name: &'static str) -> FieldOptions {
        self.type_name = Some(name);
        self
    }

    /// `element_type_name = "..."`: names a list's or set's element type.
    pub const fn with_element_type_name(mut self, name: &'static str) -> FieldOptions {
        self.element_type_name = Some(name);
        self
    }

    /// `key_type_name = "..."`: names a map's key type.
    pub const fn with_key_type_name(mut self, name: &'static str) -> FieldOptions {
        self.key_type_name = Some(name);
        self
    }

    /// `value_type_name = "..."`: names a map's value type.
    pub const fn with_value_type_name(mut self, name: &'static str) -> FieldOptions {
        self.value_type_name = Some(name);
        self
    }

    /// `hash_key = "..."`: a set's or map's hash key, as field paths; an
    /// empty slice for none (hashed by ordinal).
    pub const fn with_hash_key(mut self, paths: &'static [&'static str]) -> FieldOptions {
        self.hash_key = Some(paths);
        self
    }

    /// `shards = N`: pins the referenced collection type's shard count.
    pub const fn with_shards(mut self, shards: u32) -> FieldOptions {
        self.shards = Some(shards);
        self
    }

    /// The name given to the referenced type.
    pub fn type_name(&self) -> Option<&'static str> {
        self.type_name
    }

    /// The name given to a list's or set's element type.
    pub fn element_type_name(&self) -> Option<&'static str> {
        self.element_type_name
    }

    /// The name given to a map's key type.
    pub fn key_type_name(&self) -> Option<&'static str> {
        self.key_type_name
    }

    /// The name given to a map's value type.
    pub fn value_type_name(&self) -> Option<&'static str> {
        self.value_type_name
    }

    /// The hash key declared (`Some(&[])` for none), or `None` for the
    /// default.
    pub fn hash_key(&self) -> Option<&'static [&'static str]> {
        self.hash_key
    }

    /// The pinned shard count.
    pub fn shards(&self) -> Option<u32> {
        self.shards
    }
}

/// The options of a struct, as its `#[hollow(...)]` attribute gives them:
/// what a derived [`HollowType::describe`] passes to [`Describe::object`].
/// The type's name is not among them: it is
/// [`HollowType::type_name`], which a field's `type_name` overrides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ObjectOptions {
    primary_key: &'static [&'static str],
    shards: Option<u32>,
}

impl ObjectOptions {
    /// No options.
    pub const fn new() -> ObjectOptions {
        ObjectOptions {
            primary_key: &[],
            shards: None,
        }
    }

    /// The primary key's field paths, in key order: the names of the `key`
    /// fields, or the struct's `primary_key` option.
    pub const fn with_primary_key(mut self, paths: &'static [&'static str]) -> ObjectOptions {
        self.primary_key = paths;
        self
    }

    /// `shards = N`: pins the type's shard count.
    pub const fn with_shards(mut self, shards: u32) -> ObjectOptions {
        self.shards = Some(shards);
        self
    }

    /// The primary key's field paths; empty for none.
    pub fn primary_key(&self) -> &'static [&'static str] {
        self.primary_key
    }

    /// The pinned shard count.
    pub fn shards(&self) -> Option<u32> {
        self.shards
    }
}

/// Describing one type of a model: what [`HollowType::describe`] is given.
///
/// It knows the name the type maps to here (the referencing field's
/// `type_name`, or [`HollowType::type_name`]) and the options of the field
/// that references it, and holds the model described so far: the schemas
/// of the types already described, which is how a default hash key or a key
/// path is resolved across types a derive never sees together. Exactly one
/// of [`object`](Describe::object), [`one_field`](Describe::one_field),
/// [`list`](Describe::list), [`set`](Describe::set) and
/// [`map`](Describe::map) is called.
pub struct Describe<'d> {
    inner: &'d mut DescribeInner,
}

/// The schemas described so far by name, the stack of types being described
/// (for circular references), the pinned shard counts, the mapping tree
/// built for writing and binding, and the current node. Designed by the
/// implementation.
pub(crate) struct DescribeInner {}

impl Describe<'_> {
    /// The name of the type being described.
    pub fn type_name(&self) -> &str {
        todo!()
    }

    /// The options of the field that references the type (or the options a
    /// [`Model`](super::Model) was created with).
    pub fn options(&self) -> &FieldOptions {
        todo!()
    }

    /// Starts describing an object type with `options`; its fields follow,
    /// in record order.
    pub fn object(&mut self, options: &ObjectOptions) -> ObjectDescribe<'_> {
        todo!()
    }

    /// Describes an object type with a single field: what the boxed scalar
    /// types (`Integer { int value; }`), `String`, `Date` and enums
    /// (`{ string _name; }`) are.
    ///
    /// # Errors
    ///
    /// [`Error::NameConflict`] when the name is taken by another schema, and
    /// [`Error::InvalidOption`] for collection options on the referencing
    /// field.
    pub fn one_field(&mut self, field: &str, field_type: FieldType) -> Result<(), Error> {
        todo!()
    }

    /// Describes a list type of `T` (`ListOf<T>` unless named), honouring
    /// the referencing field's `element_type_name` and `shards`.
    ///
    /// # Errors
    ///
    /// The errors of describing `T`, conflicts, and
    /// [`Error::InvalidOption`] for map or hash key options.
    pub fn list<T: HollowType>(&mut self) -> Result<(), Error> {
        todo!()
    }

    /// Describes a set type of `T` (`SetOf<T>` unless named), with the
    /// declared hash key or `T`'s default one.
    ///
    /// # Errors
    ///
    /// As [`list`](Describe::list), and [`Error::InvalidKeyPath`] for a hash
    /// key that does not resolve in `T`.
    pub fn set<T: HollowType>(&mut self) -> Result<(), Error> {
        todo!()
    }

    /// Describes a map type from `K` to `V` (`MapOf<K>To<V>` unless named),
    /// with the declared hash key or `K`'s default one.
    ///
    /// # Errors
    ///
    /// As [`set`](Describe::set), and [`Error::InvalidOption`] for
    /// `element_type_name`.
    pub fn map<K: HollowType, V: HollowType>(&mut self) -> Result<(), Error> {
        todo!()
    }
}

impl fmt::Debug for Describe<'_> {
    /// The type being described and the stack of types above it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// Describing the fields of an object type, in record order
/// ([`Describe::object`]).
pub struct ObjectDescribe<'d> {
    inner: &'d mut DescribeInner,
}

impl ObjectDescribe<'_> {
    /// Describes the next field: named `name` (its Hollow name), of the
    /// Rust type `F` mapped in mode `M`, with `options`. The field's
    /// position in the record is the number of fields described before it,
    /// which is the position [`ObjectWriter::field`](super::ObjectWriter::field)
    /// and [`ObjectBind::field`](super::ObjectBind::field) take.
    ///
    /// # Errors
    ///
    /// The errors of [`Field::describe`], and [`Error::InvalidSchema`] for
    /// a name used twice.
    pub fn field<F: Field<M>, M: Mode>(
        &mut self,
        name: &str,
        options: &FieldOptions,
    ) -> Result<(), Error> {
        todo!()
    }

    /// Ends the object type: builds its schema, with the primary key the
    /// [`ObjectOptions`] gave.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidSchema`], [`Error::NameConflict`],
    /// [`Error::ShardConflict`]. Key paths are checked once the whole model
    /// is described.
    pub fn finish(self) -> Result<(), Error> {
        todo!()
    }
}

impl fmt::Debug for ObjectDescribe<'_> {
    /// The type and the fields described so far.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// Describing one field of an object type: what [`Field::describe`] is
/// given. Exactly one of its methods but [`options`](FieldDescribe::options)
/// is called.
pub struct FieldDescribe<'d> {
    inner: &'d mut DescribeInner,
}

impl FieldDescribe<'_> {
    /// The field's options.
    pub fn options(&self) -> &FieldOptions {
        todo!()
    }

    /// The field is stored in the record, with type `field_type` (a scalar
    /// type, not a reference).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidOption`] when the options name a type, a hash key or
    /// shards, which apply to references only.
    pub fn inline(&mut self, field_type: FieldType) -> Result<(), Error> {
        todo!()
    }

    /// The field references a record of `T`, which is described (once per
    /// name and options) under the field's `type_name` or `T`'s default
    /// name, with the field's options.
    ///
    /// # Errors
    ///
    /// The errors of describing `T`.
    pub fn reference<T: HollowType>(&mut self) -> Result<(), Error> {
        todo!()
    }

    /// The field references a set of `T` that no Rust type maps to by
    /// itself: a `Vec<T>` with the `set` option ([`Set`](super::Set) mode).
    ///
    /// # Errors
    ///
    /// As [`Describe::set`].
    pub fn set_reference<T: HollowType>(&mut self) -> Result<(), Error> {
        todo!()
    }

    /// The field references a map from `K` to `V`: a `Vec<(K, V)>` with the
    /// `map` option ([`Map`](super::Map) mode).
    ///
    /// # Errors
    ///
    /// As [`Describe::map`].
    pub fn map_reference<K: HollowType, V: HollowType>(&mut self) -> Result<(), Error> {
        todo!()
    }
}

impl fmt::Debug for FieldDescribe<'_> {
    /// The object type, the field and its options.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}
