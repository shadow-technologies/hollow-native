// SPDX-License-Identifier: Apache-2.0

//! Describing a model: the schemas Rust types map to, and the options that
//! shape them.
//!
//! A model is described once, by walking the Rust types from the root: each
//! type's [`HollowType::describe`] tells the [`Describe`] context what it
//! maps to, describing the types it references on the way. The result is a
//! graph of *nodes*, one per Rust type and set of options of the field that
//! references it (so `HashSet<Person>` with and without a `type_name` are two
//! nodes, sharing the `Person` node), which writing and binding then walk in
//! the same order the derived code calls them in, by position, without
//! looking anything up by name.

use std::any::TypeId;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::fmt;

use super::{Error, Field, HollowType, Mode};
use crate::schema::{FieldType, ListSchema, MapSchema, ObjectSchema, Schema, SetSchema};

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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FieldOptions {
    type_name: Option<&'static str>,
    element_type_name: Option<&'static str>,
    key_type_name: Option<&'static str>,
    value_type_name: Option<&'static str>,
    hash_key: Option<&'static [&'static str]>,
    shards: Option<u32>,
    element: Option<&'static FieldOptions>,
    map_key: Option<&'static FieldOptions>,
    map_value: Option<&'static FieldOptions>,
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
            element: None,
            map_key: None,
            map_value: None,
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

    /// `element(...)`: the options of a list's or set's element type, for
    /// an element that is itself a collection (its name, hash key, shards
    /// and parts); `element_type_name` is `element(type_name = ...)` written
    /// short. Generated code builds the part's options as a constant of
    /// their own:
    ///
    /// ```
    /// use hollow_native::model::FieldOptions;
    ///
    /// // `#[hollow(element(type_name = "TagSet", hash_key = ""))]` on a
    /// // `Vec<SetOf<Tag>>`: sets named `TagSet`, hashed by ordinal.
    /// const ELEMENT: FieldOptions = FieldOptions::new().with_type_name("TagSet").with_hash_key(&[]);
    /// const FIELD: FieldOptions = FieldOptions::new().with_element(&ELEMENT);
    /// assert_eq!(FIELD.element(), Some(&ELEMENT));
    /// ```
    pub const fn with_element(mut self, options: &'static FieldOptions) -> FieldOptions {
        self.element = Some(options);
        self
    }

    /// `map_key(...)`: the options of a map's key type, as
    /// [`with_element`](FieldOptions::with_element) for an element.
    pub const fn with_map_key(mut self, options: &'static FieldOptions) -> FieldOptions {
        self.map_key = Some(options);
        self
    }

    /// `map_value(...)`: the options of a map's value type, as
    /// [`with_element`](FieldOptions::with_element) for an element.
    pub const fn with_map_value(mut self, options: &'static FieldOptions) -> FieldOptions {
        self.map_value = Some(options);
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

    /// The options of a list's or set's element type.
    pub fn element(&self) -> Option<&'static FieldOptions> {
        self.element
    }

    /// The options of a map's key type.
    pub fn map_key(&self) -> Option<&'static FieldOptions> {
        self.map_key
    }

    /// The options of a map's value type.
    pub fn map_value(&self) -> Option<&'static FieldOptions> {
        self.map_value
    }

    /// The options that select a mapping: all but `shards`, which pins the
    /// shard count of whatever the mapping is.
    fn mapping(self) -> FieldOptions {
        FieldOptions {
            shards: None,
            ..self
        }
    }

    /// Whether any option of a collection is set: the options a type that
    /// is not a collection refuses.
    fn has_collection_options(&self) -> bool {
        self.element_type_name.is_some()
            || self.key_type_name.is_some()
            || self.value_type_name.is_some()
            || self.hash_key.is_some()
            || self.element.is_some()
            || self.map_key.is_some()
            || self.map_value.is_some()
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

// -------------------------------------------------------------------- //
// The described model

/// One type of a described model: a Rust type, mapped with the options of
/// the field that references it.
pub(crate) struct Node {
    /// The Hollow type's name.
    pub(crate) name: String,
    pub(crate) shape: Shape,
    /// The schema, once the type is described.
    pub(crate) schema: Option<Schema>,
}

/// What a node maps to, and the nodes it references.
pub(crate) enum Shape {
    /// Being described: a node met again in this state is a circular
    /// reference.
    Pending,
    /// An object type; `boxed` for a one-field type (a boxed scalar,
    /// `String`, `Date`, an enum) described by [`Describe::one_field`].
    Object {
        fields: Box<[NodeField]>,
        boxed: bool,
    },
    List {
        element: usize,
    },
    Set {
        element: usize,
    },
    Map {
        key: usize,
        value: usize,
    },
}

impl Shape {
    fn is_collection(&self) -> bool {
        matches!(
            self,
            Shape::List { .. } | Shape::Set { .. } | Shape::Map { .. }
        )
    }

    /// The nodes this one references, in schema order.
    pub(crate) fn children(&self) -> impl Iterator<Item = usize> + '_ {
        let (fields, pair): (&[NodeField], [Option<usize>; 2]) = match self {
            Shape::Pending => (&[], [None, None]),
            Shape::Object { fields, .. } => (fields, [None, None]),
            Shape::List { element } | Shape::Set { element } => (&[], [Some(*element), None]),
            Shape::Map { key, value } => (&[], [Some(*key), Some(*value)]),
        };
        fields
            .iter()
            .filter_map(|f| f.target)
            .chain(pair.into_iter().flatten())
    }
}

/// A field of an object node.
pub(crate) struct NodeField {
    /// The field's Hollow name.
    pub(crate) name: String,
    /// The node a reference field references; `None` for an inline field.
    pub(crate) target: Option<usize>,
}

/// A described model: its nodes, the root, the schemas in dependency order
/// and the shard pins.
pub(crate) struct Described {
    pub(crate) nodes: Box<[Node]>,
    pub(crate) root: usize,
    pub(crate) schemas: Box<[Schema]>,
    pub(crate) shards: Box<[(String, u32)]>,
}

impl Described {
    /// Describes `T` as the target of a field with `options`, and checks the
    /// key paths of the result.
    pub(crate) fn of<T: HollowType>(options: FieldOptions) -> Result<Described, Error> {
        let mut inner = DescribeInner {
            nodes: Vec::new(),
            memo: HashMap::new(),
            names: HashMap::new(),
            shards: BTreeMap::new(),
            frames: Vec::new(),
        };
        let root = inner.describe_type::<T>(options)?;
        if let Some(shards) = options.shards {
            let name = inner.nodes[root].name.clone();
            inner.pin_field_shards(root, shards, &name, "")?;
        }
        inner.check_keys()?;
        let schemas = inner.schemas_from(root);
        Ok(Described {
            nodes: inner.nodes.into_boxed_slice(),
            root,
            schemas,
            shards: inner.shards.into_iter().collect(),
        })
    }
}

/// The state of a description in progress: the nodes so far, by Rust type
/// and options, the schemas by name, the shard pins, and the fields being
/// described (for circular references and error messages).
pub(crate) struct DescribeInner {
    nodes: Vec<Node>,
    memo: HashMap<(TypeId, FieldOptions), usize>,
    /// The first node registered under each name.
    names: HashMap<String, usize>,
    shards: BTreeMap<String, u32>,
    /// The fields (and collection elements) being described, outermost
    /// first: the node that holds each and its name.
    frames: Vec<(usize, String)>,
}

impl DescribeInner {
    /// The node of `T` mapped with `options`: found, or described now.
    fn describe_type<T: HollowType>(&mut self, options: FieldOptions) -> Result<usize, Error> {
        let options = options.mapping();
        let key = (TypeId::of::<T>(), options);
        if let Some(&node) = self.memo.get(&key) {
            if matches!(self.nodes[node].shape, Shape::Pending) {
                return Err(self.circular(node));
            }
            return Ok(node);
        }
        let name = match options.type_name {
            Some(name) => Cow::Borrowed(name),
            None => T::type_name(),
        };
        let node = self.nodes.len();
        self.nodes.push(Node {
            name: name.into_owned(),
            shape: Shape::Pending,
            schema: None,
        });
        self.memo.insert(key, node);
        T::describe(&mut Describe {
            inner: self,
            node,
            options,
        })?;
        assert!(
            !matches!(self.nodes[node].shape, Shape::Pending),
            "{}::describe described nothing: it must call one of Describe's methods",
            std::any::type_name::<T>(),
        );
        Ok(node)
    }

    /// The error of a reference back to `node`, which is being described.
    fn circular(&self, node: usize) -> Error {
        let start = self
            .frames
            .iter()
            .position(|(n, _)| *n == node)
            .unwrap_or(0);
        let mut path = String::new();
        for (n, field) in &self.frames[start..] {
            path.push_str(&self.nodes[*n].name);
            path.push('.');
            path.push_str(field);
            path.push_str(" -> ");
        }
        path.push_str(&self.nodes[node].name);
        Error::CircularReference { path }
    }

    /// The object type and field that reference the type being described,
    /// for an [`Error::InvalidOption`]: the innermost frame, or the type
    /// itself when it is the root.
    fn invalid_option(&self, node: usize, reason: &'static str) -> Error {
        let (type_name, field) = match self.frames.last() {
            Some((owner, field)) => (self.nodes[*owner].name.clone(), field.clone()),
            None => (self.nodes[node].name.clone(), String::new()),
        };
        Error::InvalidOption {
            type_name,
            field,
            reason,
        }
    }

    /// Describes an element, key or value of the collection `node`, with
    /// the part's options (`element(...)`, `map_key(...)`,
    /// `map_value(...)`) and its name (`element_type_name`, ...), and pins
    /// its shard count when the part's options give one.
    fn describe_part<T: HollowType>(
        &mut self,
        node: usize,
        part: &'static str,
        name: Option<&'static str>,
        nested: Option<&'static FieldOptions>,
    ) -> Result<usize, Error> {
        let mut options = nested.copied().unwrap_or_default();
        if let Some(name) = name {
            if options.type_name.is_some() {
                return Err(self.invalid_option(
                    node,
                    "a part's name is given twice, as `..._type_name` and in the part's options; give one",
                ));
            }
            options.type_name = Some(name);
        }
        self.frames.push((node, part.to_owned()));
        let result = self.describe_type::<T>(options).and_then(|target| {
            if let Some(shards) = options.shards {
                let owner = self.nodes[node].name.clone();
                self.pin_field_shards(target, shards, &owner, part)?;
            }
            Ok(target)
        });
        self.frames.pop();
        result
    }

    /// Ends the description of `node`: registers its schema under its name,
    /// refusing another schema under the same name.
    fn finish(&mut self, node: usize, shape: Shape, schema: Schema) -> Result<(), Error> {
        match self.names.get(schema.name()) {
            Some(&first) => {
                let registered = self.nodes[first]
                    .schema
                    .as_ref()
                    .expect("a registered node has a schema");
                if *registered != schema {
                    return Err(Error::NameConflict {
                        type_name: schema.name().to_owned(),
                        first: Box::new(registered.clone()),
                        second: Box::new(schema),
                    });
                }
            }
            None => {
                self.names.insert(schema.name().to_owned(), node);
            }
        }
        let n = &mut self.nodes[node];
        n.shape = shape;
        n.schema = Some(schema);
        Ok(())
    }

    /// Pins the shard count of the type `name`.
    fn pin(&mut self, name: &str, shards: u32) -> Result<(), Error> {
        if !shards.is_power_of_two() {
            return Err(Error::ShardConflict {
                type_name: name.to_owned(),
                first: shards,
                second: shards,
            });
        }
        match self.shards.get(name) {
            Some(&first) if first != shards => Err(Error::ShardConflict {
                type_name: name.to_owned(),
                first,
                second: shards,
            }),
            Some(_) => Ok(()),
            None => {
                self.shards.insert(name.to_owned(), shards);
                Ok(())
            }
        }
    }

    /// Applies a field's `shards` option to the type it references, which
    /// must be a collection (as Java's `@HollowShardLargeType` on a field).
    fn pin_field_shards(
        &mut self,
        target: usize,
        shards: u32,
        owner: &str,
        field: &str,
    ) -> Result<(), Error> {
        if !self.nodes[target].shape.is_collection() {
            return Err(Error::InvalidOption {
                type_name: owner.to_owned(),
                field: field.to_owned(),
                reason: "shards on a field applies to lists, sets and maps; pin an object type's shard count with `shards` on the struct",
            });
        }
        let name = self.nodes[target].name.clone();
        self.pin(&name, shards)
    }

    /// Checks that every primary key and hash key path of the model leads to
    /// a field.
    fn check_keys(&self) -> Result<(), Error> {
        let lookup = |name: &str| {
            self.names
                .get(name)
                .and_then(|&n| self.nodes[n].schema.as_ref())
        };
        // Each name once, in the order the types were met.
        for (node, n) in self.nodes.iter().enumerate() {
            if self.names.get(&n.name) != Some(&node) {
                continue;
            }
            let Some(schema) = &n.schema else {
                continue;
            };
            let (owner, paths) = match schema {
                Schema::Object(o) => (o.name(), o.primary_key()),
                Schema::Set(s) => (s.element_type(), s.hash_key()),
                Schema::Map(m) => (m.key_type(), m.hash_key()),
                Schema::List(_) => continue,
            };
            for path in paths.unwrap_or_default() {
                check_key_path(&lookup, owner, path).map_err(|reason| Error::InvalidKeyPath {
                    type_name: owner.to_owned(),
                    path: path.clone(),
                    reason,
                })?;
            }
        }
        Ok(())
    }

    /// The schemas of `root` and of every node it reaches, each after the
    /// ones it references and each name once.
    fn schemas_from(&self, root: usize) -> Box<[Schema]> {
        fn visit(
            inner: &DescribeInner,
            node: usize,
            seen: &mut [bool],
            emitted: &mut std::collections::HashSet<String>,
            out: &mut Vec<Schema>,
        ) {
            if std::mem::replace(&mut seen[node], true) {
                return;
            }
            let n = &inner.nodes[node];
            for child in n.shape.children() {
                visit(inner, child, seen, emitted, out);
            }
            if let Some(schema) = &n.schema {
                if emitted.insert(schema.name().to_owned()) {
                    out.push(schema.clone());
                }
            }
        }
        let mut seen = vec![false; self.nodes.len()];
        let mut out = Vec::new();
        visit(
            self,
            root,
            &mut seen,
            &mut std::collections::HashSet::new(),
            &mut out,
        );
        out.into_boxed_slice()
    }
}

/// Checks that the key path `path` leads from the type `owner` to a field,
/// as Java binds key paths (`FieldPaths.createFieldPathForPrimaryKey`): each
/// segment but the last names a reference field, and a path that ends at a
/// reference is expanded into the referenced type's only field or its
/// single-field primary key, unless it ends in `!`. Returns why not.
fn check_key_path<'s>(
    lookup: &impl Fn(&str) -> Option<&'s Schema>,
    owner: &str,
    path: &str,
) -> Result<(), String> {
    let (path, expand) = match path.strip_suffix('!') {
        Some(path) => (path, false),
        None => (path, true),
    };
    if path.is_empty() {
        return Err("the path is empty".to_owned());
    }
    let object = |name: &str| -> Result<&'s ObjectSchema, String> {
        match lookup(name) {
            Some(Schema::Object(o)) => Ok(o),
            Some(_) => Err(format!("{name} is not an object type")),
            None => Err(format!("{name} is not a type of the model")),
        }
    };
    let mut current = owner.to_owned();
    let mut last: Option<&'s FieldType> = None;
    let segments: Vec<&str> = path.split('.').collect();
    for (i, segment) in segments.iter().enumerate() {
        let schema = object(&current)?;
        let Some(field) = schema.fields().iter().find(|f| f.name() == *segment) else {
            return Err(format!("no field {segment} in {current}"));
        };
        last = Some(field.field_type());
        match field.field_type().referenced_type() {
            Some(target) => current = target.to_owned(),
            None if i + 1 < segments.len() => {
                return Err(format!("field {segment} of {current} is not a reference"));
            }
            None => {}
        }
    }
    // The expansion steps into a new type each time; a model has no
    // cycles, so it ends within as many steps as there are types.
    while expand && matches!(last, Some(FieldType::Reference(_))) {
        let schema = object(&current)?;
        match (schema.fields(), schema.primary_key()) {
            ([only], _) => {
                last = Some(only.field_type());
                if let Some(target) = only.field_type().referenced_type() {
                    current = target.to_owned();
                }
            }
            (_, Some([key])) => return check_key_path(lookup, &current, key),
            _ => {
                return Err(format!(
                    "the path ends at a reference to {current}, which has neither a single field nor a single-field primary key; end the path at a field, or with `!`"
                ));
            }
        }
    }
    Ok(())
}

/// The default hash key of a set or map whose elements (keys) are the
/// type `schema` (Java's `getDefaultElementHashKey`): its primary key, or
/// for a type with a single field that is not a reference, that field.
fn default_hash_key(schema: Option<&Schema>) -> Vec<&str> {
    let Some(Schema::Object(o)) = schema else {
        return Vec::new();
    };
    if let Some(key) = o.primary_key() {
        return key.iter().map(String::as_str).collect();
    }
    match o.fields() {
        [only] if only.field_type().referenced_type().is_none() => vec![only.name()],
        _ => Vec::new(),
    }
}

// -------------------------------------------------------------------- //
// The contexts derived code is given

/// Describing one type of a model: what [`HollowType::describe`] is given.
///
/// It knows the name the type maps to here (the referencing field's
/// `type_name`, or [`HollowType::type_name`]) and the options of the field
/// that references it, and holds the model described so far: the schemas
/// of the types already described, which is how a default hash key or a key
/// path is resolved across types a derive never sees together. Exactly one
/// of [`object`](Describe::object), [`one_field`](Describe::one_field),
/// [`list`](Describe::list), [`set`](Describe::set) and
/// [`map`](Describe::map) is called; describing a type that calls none of
/// them panics, naming the type.
pub struct Describe<'d> {
    inner: &'d mut DescribeInner,
    node: usize,
    options: FieldOptions,
}

impl Describe<'_> {
    /// The name of the type being described.
    pub fn type_name(&self) -> &str {
        &self.inner.nodes[self.node].name
    }

    /// The options of the field that references the type (or the options a
    /// [`Model`](super::Model) was created with).
    pub fn options(&self) -> &FieldOptions {
        &self.options
    }

    /// The error of collection options on a type that is not a collection.
    fn check_not_collection(&self) -> Result<(), Error> {
        let o = &self.options;
        let reason = if o.element_type_name.is_some() || o.element.is_some() {
            "element_type_name and element(...) apply to lists and sets"
        } else if o.key_type_name.is_some()
            || o.value_type_name.is_some()
            || o.map_key.is_some()
            || o.map_value.is_some()
        {
            "key_type_name, value_type_name, map_key(...) and map_value(...) apply to maps"
        } else if o.hash_key.is_some() {
            "hash_key applies to sets and maps"
        } else {
            return Ok(());
        };
        Err(self.inner.invalid_option(self.node, reason))
    }

    /// Starts describing an object type with `options`; its fields follow,
    /// in record order. An option of the referencing field that does not
    /// apply to an object type is reported by the first
    /// [`ObjectDescribe::field`] or by [`ObjectDescribe::finish`].
    pub fn object(&mut self, options: &ObjectOptions) -> ObjectDescribe<'_> {
        let pending = self.check_not_collection().err();
        ObjectDescribe {
            node: self.node,
            options: *options,
            fields: Vec::new(),
            node_fields: Vec::new(),
            pending,
            inner: self.inner,
        }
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
        self.check_not_collection()?;
        let name = self.type_name().to_owned();
        let schema = ObjectSchema::new(
            name,
            vec![crate::schema::Field::new(field, field_type)],
            &[],
        )?;
        let shape = Shape::Object {
            fields: Box::new([NodeField {
                name: field.to_owned(),
                target: None,
            }]),
            boxed: true,
        };
        self.inner.finish(self.node, shape, schema.into())
    }

    /// Describes a list type of `T` (`ListOf<T>` unless named), honouring
    /// the referencing field's `element_type_name` and `shards`.
    ///
    /// # Errors
    ///
    /// The errors of describing `T`, conflicts, and
    /// [`Error::InvalidOption`] for map or hash key options.
    pub fn list<T: HollowType>(&mut self) -> Result<(), Error> {
        let o = self.options;
        if o.key_type_name.is_some()
            || o.value_type_name.is_some()
            || o.map_key.is_some()
            || o.map_value.is_some()
        {
            return Err(self.inner.invalid_option(
                self.node,
                "key_type_name, value_type_name, map_key(...) and map_value(...) apply to maps",
            ));
        }
        if o.hash_key.is_some() {
            return Err(self
                .inner
                .invalid_option(self.node, "hash_key applies to sets and maps"));
        }
        let element =
            self.inner
                .describe_part::<T>(self.node, "element", o.element_type_name, o.element)?;
        let schema = ListSchema::new(
            self.type_name().to_owned(),
            self.inner.nodes[element].name.clone(),
        )?;
        self.inner
            .finish(self.node, Shape::List { element }, schema.into())
    }

    /// Describes a set type of `T` (`SetOf<T>` unless named), with the
    /// declared hash key or `T`'s default one.
    ///
    /// # Errors
    ///
    /// As [`list`](Describe::list), and [`Error::InvalidKeyPath`] for a hash
    /// key that does not resolve in `T` (reported once the whole model is
    /// described).
    pub fn set<T: HollowType>(&mut self) -> Result<(), Error> {
        let o = self.options;
        if o.key_type_name.is_some()
            || o.value_type_name.is_some()
            || o.map_key.is_some()
            || o.map_value.is_some()
        {
            return Err(self.inner.invalid_option(
                self.node,
                "key_type_name, value_type_name, map_key(...) and map_value(...) apply to maps",
            ));
        }
        let element =
            self.inner
                .describe_part::<T>(self.node, "element", o.element_type_name, o.element)?;
        let element_node = &self.inner.nodes[element];
        let hash_key = match o.hash_key {
            Some(paths) => paths.to_vec(),
            None => default_hash_key(element_node.schema.as_ref()),
        };
        let schema = SetSchema::new(
            self.type_name().to_owned(),
            element_node.name.clone(),
            &hash_key,
        )?;
        self.inner
            .finish(self.node, Shape::Set { element }, schema.into())
    }

    /// Describes a map type from `K` to `V` (`MapOf<K>To<V>` unless named),
    /// with the declared hash key or `K`'s default one.
    ///
    /// # Errors
    ///
    /// As [`set`](Describe::set), and [`Error::InvalidOption`] for
    /// `element_type_name`.
    pub fn map<K: HollowType, V: HollowType>(&mut self) -> Result<(), Error> {
        let o = self.options;
        if o.element_type_name.is_some() || o.element.is_some() {
            return Err(self.inner.invalid_option(
                self.node,
                "element_type_name and element(...) apply to lists and sets; shape a map's types with key_type_name, value_type_name, map_key(...) and map_value(...)",
            ));
        }
        let key = self
            .inner
            .describe_part::<K>(self.node, "key", o.key_type_name, o.map_key)?;
        let value =
            self.inner
                .describe_part::<V>(self.node, "value", o.value_type_name, o.map_value)?;
        let key_node = &self.inner.nodes[key];
        let hash_key = match o.hash_key {
            Some(paths) => paths.to_vec(),
            None => default_hash_key(key_node.schema.as_ref()),
        };
        let schema = MapSchema::new(
            self.type_name().to_owned(),
            key_node.name.clone(),
            self.inner.nodes[value].name.clone(),
            &hash_key,
        )?;
        self.inner
            .finish(self.node, Shape::Map { key, value }, schema.into())
    }
}

impl fmt::Debug for Describe<'_> {
    /// The type being described and the stack of types above it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let above: Vec<String> = self
            .inner
            .frames
            .iter()
            .map(|(n, field)| format!("{}.{field}", self.inner.nodes[*n].name))
            .collect();
        f.debug_struct("Describe")
            .field("type_name", &self.type_name())
            .field("options", &self.options)
            .field("above", &above)
            .finish()
    }
}

/// Describing the fields of an object type, in record order
/// ([`Describe::object`]).
pub struct ObjectDescribe<'d> {
    inner: &'d mut DescribeInner,
    node: usize,
    options: ObjectOptions,
    fields: Vec<crate::schema::Field>,
    node_fields: Vec<NodeField>,
    /// An error found by [`Describe::object`], reported by the next call.
    pending: Option<Error>,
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
    /// a name used twice (reported by [`finish`](ObjectDescribe::finish)).
    ///
    /// # Panics
    ///
    /// When `F`'s [`Field::describe`] calls neither
    /// [`FieldDescribe::inline`] nor [`FieldDescribe::reference`].
    pub fn field<F: Field<M>, M: Mode>(
        &mut self,
        name: &str,
        options: &FieldOptions,
    ) -> Result<(), Error> {
        if let Some(err) = self.pending.take() {
            return Err(err);
        }
        self.inner.frames.push((self.node, name.to_owned()));
        let mut field = FieldDescribe {
            inner: self.inner,
            owner: self.node,
            name,
            options: *options,
            described: None,
        };
        let result = F::describe(&mut field);
        let described = field.described.take();
        self.inner.frames.pop();
        result?;
        let (field_type, target) = described.unwrap_or_else(|| {
            panic!(
                "{}::describe described nothing for field {name}: it must call FieldDescribe::inline or FieldDescribe::reference",
                std::any::type_name::<F>()
            )
        });
        self.fields
            .push(crate::schema::Field::new(name, field_type));
        self.node_fields.push(NodeField {
            name: name.to_owned(),
            target,
        });
        Ok(())
    }

    /// Ends the object type: builds its schema, with the primary key the
    /// [`ObjectOptions`] gave.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidSchema`], [`Error::NameConflict`],
    /// [`Error::ShardConflict`]. Key paths are checked once the whole model
    /// is described.
    pub fn finish(mut self) -> Result<(), Error> {
        if let Some(err) = self.pending.take() {
            return Err(err);
        }
        let name = self.inner.nodes[self.node].name.clone();
        let schema = ObjectSchema::new(
            name.clone(),
            std::mem::take(&mut self.fields),
            self.options.primary_key,
        )?;
        let shape = Shape::Object {
            fields: std::mem::take(&mut self.node_fields).into_boxed_slice(),
            boxed: false,
        };
        self.inner.finish(self.node, shape, schema.into())?;
        if let Some(shards) = self.options.shards {
            self.inner.pin(&name, shards)?;
        }
        Ok(())
    }
}

impl fmt::Debug for ObjectDescribe<'_> {
    /// The type and the fields described so far.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ObjectDescribe")
            .field("type_name", &self.inner.nodes[self.node].name)
            .field("fields", &self.fields)
            .finish()
    }
}

/// Describing one field of an object type: what [`Field::describe`] is
/// given. Exactly one of its methods but [`options`](FieldDescribe::options)
/// is called.
pub struct FieldDescribe<'d> {
    inner: &'d mut DescribeInner,
    owner: usize,
    name: &'d str,
    options: FieldOptions,
    described: Option<(FieldType, Option<usize>)>,
}

impl FieldDescribe<'_> {
    /// The field's options.
    pub fn options(&self) -> &FieldOptions {
        &self.options
    }

    fn invalid(&self, reason: &'static str) -> Error {
        Error::InvalidOption {
            type_name: self.inner.nodes[self.owner].name.clone(),
            field: self.name.to_owned(),
            reason,
        }
    }

    /// The field is stored in the record, with type `field_type` (a scalar
    /// type, not a reference).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidOption`] when the options name a type, a hash key or
    /// shards, which apply to references only.
    pub fn inline(&mut self, field_type: FieldType) -> Result<(), Error> {
        let o = &self.options;
        if o.type_name.is_some() {
            return Err(self.invalid(
                "type_name applies to referenced fields, and this field is stored in the record",
            ));
        }
        if o.has_collection_options() {
            return Err(self.invalid(
                "collection options apply to lists, sets and maps, and this field is stored in the record",
            ));
        }
        if o.shards.is_some() {
            return Err(self.invalid("shards on a field applies to lists, sets and maps"));
        }
        self.described = Some((field_type, None));
        Ok(())
    }

    /// The field references a record of `T`, which is described (once per
    /// name and options) under the field's `type_name` or `T`'s default
    /// name, with the field's options.
    ///
    /// # Errors
    ///
    /// The errors of describing `T`.
    pub fn reference<T: HollowType>(&mut self) -> Result<(), Error> {
        let target = self.inner.describe_type::<T>(self.options)?;
        if let Some(shards) = self.options.shards {
            let owner = self.inner.nodes[self.owner].name.clone();
            self.inner
                .pin_field_shards(target, shards, &owner, self.name)?;
        }
        let name = self.inner.nodes[target].name.clone();
        self.described = Some((FieldType::Reference(name), Some(target)));
        Ok(())
    }
}

impl fmt::Debug for FieldDescribe<'_> {
    /// The object type, the field and its options.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FieldDescribe")
            .field("type_name", &self.inner.nodes[self.owner].name)
            .field("field", &self.name)
            .field("options", &self.options)
            .finish()
    }
}
