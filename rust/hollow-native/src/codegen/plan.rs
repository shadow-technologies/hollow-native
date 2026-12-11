// SPDX-License-Identifier: Apache-2.0

//! What the generator decides before writing anything: every type of the
//! data model with its keys, the struct of each object type and its
//! fields' identifiers, and for each referenced type the Rust type and the
//! options that make the derive map it back to its schema.

use std::collections::BTreeMap;

use super::names::{self, Namespace};
use super::{Config, Error};
use crate::schema::{FieldType, ObjectSchema, Schema};

/// A type of the data model, as the plan resolves it.
pub(super) struct Type<'s> {
    pub(super) name: &'s str,
    pub(super) shape: Shape<'s>,
    /// The primary key (objects) or hash key (sets, maps) the generated
    /// code declares: the schema's, unless it does not resolve in a data
    /// model with missing types, which leaves it out.
    pub(super) key: Vec<String>,
}

/// What a type is.
pub(super) enum Shape<'s> {
    Object(&'s ObjectSchema),
    /// A type the schemas reference but do not hold: an object type
    /// without fields, so that references to it still read their ordinals.
    Missing,
    List(&'s str),
    Set(&'s str),
    Map(&'s str, &'s str),
}

/// The options of a field (or a collection part) that references a type,
/// as the derive's `#[hollow(...)]` options: only those the default mapping
/// would not give.
#[derive(Default)]
pub(super) struct Parts {
    pub(super) type_name: Option<String>,
    pub(super) hash_key: Option<Vec<String>>,
    pub(super) element: Option<Box<Parts>>,
    pub(super) map_key: Option<Box<Parts>>,
    pub(super) map_value: Option<Box<Parts>>,
}

impl Parts {
    pub(super) fn is_empty(&self) -> bool {
        self.type_name.is_none()
            && self.hash_key.is_none()
            && self.element.is_none()
            && self.map_key.is_none()
            && self.map_value.is_none()
    }

    /// Whether the only option is the type's name: what
    /// `element_type_name` (and the map forms) say.
    pub(super) fn is_name_only(&self) -> bool {
        self.type_name.is_some()
            && self.hash_key.is_none()
            && self.element.is_none()
            && self.map_key.is_none()
            && self.map_value.is_none()
    }
}

/// A generated struct: an object type, or a missing type's placeholder.
pub(super) struct Struct<'s> {
    pub(super) name: &'s str,
    pub(super) ident: String,
    /// The handle's identifier when it is not the derive's default
    /// (`<ident>Ref`, taken by another struct).
    pub(super) handle: Option<String>,
    pub(super) fields: Vec<StructField<'s>>,
    pub(super) key: KeyForm,
    pub(super) missing: bool,
}

/// How a struct declares its primary key.
pub(super) enum KeyForm {
    None,
    /// `key` on the fields of these positions.
    Fields(Vec<usize>),
    /// `primary_key = ...` on the struct.
    Paths(Vec<String>),
}

/// A field of a generated struct.
pub(super) struct StructField<'s> {
    pub(super) name: &'s str,
    pub(super) field_type: &'s FieldType,
    /// As written in source (`r#type`, `self_`).
    pub(super) ident: String,
    /// Whether the derive's default name is not the Hollow name.
    pub(super) rename: bool,
    pub(super) rust_type: String,
    pub(super) inline: bool,
    pub(super) parts: Parts,
}

/// The whole plan.
pub(super) struct Plan<'s> {
    pub(super) types: BTreeMap<&'s str, Type<'s>>,
    /// In type name order.
    pub(super) structs: Vec<Struct<'s>>,
    /// The struct identifier of each object (and missing) type.
    idents: BTreeMap<&'s str, String>,
    crate_path: String,
}

impl<'s> Plan<'s> {
    pub(super) fn new(schemas: &'s [Schema], config: &Config) -> Result<Plan<'s>, Error> {
        let mut types: BTreeMap<&'s str, Type<'s>> = BTreeMap::new();
        for schema in schemas {
            let (shape, key) = match schema {
                Schema::Object(o) => (Shape::Object(o), o.primary_key()),
                Schema::List(l) => (Shape::List(l.element_type()), None),
                Schema::Set(s) => (Shape::Set(s.element_type()), s.hash_key()),
                Schema::Map(m) => (Shape::Map(m.key_type(), m.value_type()), m.hash_key()),
            };
            let previous = types.insert(
                schema.name(),
                Type {
                    name: schema.name(),
                    shape,
                    key: key.unwrap_or_default().to_vec(),
                },
            );
            if previous.is_some() {
                return Err(Error::DuplicateType {
                    type_name: schema.name().to_owned(),
                });
            }
        }
        // References to types the schemas do not hold.
        let mut missing = Vec::new();
        for t in types.values() {
            for (_, target) in references(&t.shape) {
                if !types.contains_key(target) {
                    if !config.allow_missing_types {
                        return Err(Error::MissingType {
                            type_name: target.to_owned(),
                            referenced_by: t.name.to_owned(),
                        });
                    }
                    missing.push(target);
                }
            }
        }
        for name in missing {
            types.entry(name).or_insert(Type {
                name,
                shape: Shape::Missing,
                key: Vec::new(),
            });
        }
        check_cycles(&types)?;
        let mut plan = Plan {
            types,
            structs: Vec::new(),
            idents: BTreeMap::new(),
            crate_path: config.crate_path.clone(),
        };
        plan.resolve_keys(config.allow_missing_types)?;
        plan.name_structs();
        Ok(plan)
    }

    /// Checks every key path; with missing types allowed, leaves out the
    /// keys that do not resolve (a path through a missing type cannot be
    /// checked), until every key left resolves.
    fn resolve_keys(&mut self, lenient: bool) -> Result<(), Error> {
        loop {
            let mut dropped = false;
            let names: Vec<&'s str> = self.types.keys().copied().collect();
            for name in names {
                let t = &self.types[name];
                let owner = match t.shape {
                    Shape::Object(_) => name,
                    Shape::Set(element) => element,
                    Shape::Map(key, _) => key,
                    Shape::List(_) | Shape::Missing => continue,
                };
                let failure = t
                    .key
                    .iter()
                    .find_map(|path| self.check_path(owner, path).err().map(|r| (path, r)));
                if let Some((path, reason)) = failure {
                    if !lenient {
                        return Err(Error::InvalidKeyPath {
                            type_name: name.to_owned(),
                            path: path.clone(),
                            reason,
                        });
                    }
                    if let Some(t) = self.types.get_mut(name) {
                        t.key.clear();
                    }
                    dropped = true;
                }
            }
            if !dropped {
                return Ok(());
            }
        }
    }

    /// Whether the key path `path` leads from the type `owner` to a field,
    /// as the runtime checks it when the model is described (and as Java
    /// binds key paths): each segment but the last names a reference field,
    /// and a path ending at a reference is expanded into the referenced
    /// type's only field or its single-field primary key, unless it ends in
    /// `!`. Returns why not.
    fn check_path(&self, owner: &str, path: &str) -> Result<(), String> {
        let (path, expand) = match path.strip_suffix('!') {
            Some(path) => (path, false),
            None => (path, true),
        };
        if path.is_empty() {
            return Err("the path is empty".to_owned());
        }
        let object = |name: &str| -> Result<(&[crate::schema::Field], &[String]), String> {
            match self.types.get(name).map(|t| (&t.shape, &t.key)) {
                Some((Shape::Object(o), key)) => Ok((o.fields(), key)),
                Some((Shape::Missing, _)) => Err(format!("{name} is not among the schemas")),
                Some(_) => Err(format!("{name} is not an object type")),
                None => Err(format!("{name} is not a type of the model")),
            }
        };
        let mut current = owner.to_owned();
        let mut last: Option<&FieldType> = None;
        let segments: Vec<&str> = path.split('.').collect();
        for (i, segment) in segments.iter().enumerate() {
            let (fields, _) = object(&current)?;
            let Some(field) = fields.iter().find(|f| f.name() == *segment) else {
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
        while expand && matches!(last, Some(FieldType::Reference(_))) {
            let (fields, key) = object(&current)?;
            match (fields, key) {
                ([only], _) => {
                    last = Some(only.field_type());
                    if let Some(target) = only.field_type().referenced_type() {
                        current = target.to_owned();
                    }
                }
                (_, [key]) => return self.check_path(&current, key),
                _ => {
                    return Err(format!(
                        "the path ends at a reference to {current}, which has neither a single field nor a single-field primary key"
                    ));
                }
            }
        }
        Ok(())
    }

    /// Names the structs and their fields, and decides how each declares
    /// its key.
    fn name_structs(&mut self) {
        let mut scope = Namespace::default();
        for t in self.types.values() {
            if matches!(t.shape, Shape::Object(_) | Shape::Missing) {
                let ident = scope.claim_numbered(&names::type_ident(t.name));
                self.idents.insert(t.name, ident);
            }
        }
        let mut structs = Vec::new();
        for t in self.types.values() {
            let Some(ident) = self.idents.get(t.name) else {
                continue;
            };
            let default_handle = format!("{ident}Ref");
            let handle = scope.claim_numbered(&default_handle);
            let (fields, key) = match t.shape {
                Shape::Object(o) => {
                    let fields = self.fields(o);
                    let key = key_form(o, &t.key);
                    (fields, key)
                }
                _ => (Vec::new(), KeyForm::None),
            };
            structs.push(Struct {
                name: t.name,
                ident: ident.clone(),
                handle: (handle != default_handle).then_some(handle),
                fields,
                key,
                missing: matches!(t.shape, Shape::Missing),
            });
        }
        self.structs = structs;
    }

    fn fields(&self, o: &'s ObjectSchema) -> Vec<StructField<'s>> {
        let mut scope = Namespace::default();
        scope.reserve("ordinal");
        scope.reserve("read_owned");
        o.fields()
            .iter()
            .map(|f| {
                let ident = scope.claim(&names::raw(&names::field_ident(f.name())));
                let (rust_type, inline, parts) = match f.field_type() {
                    FieldType::Int => ("Option<i32>".to_owned(), true, Parts::default()),
                    FieldType::Long => ("Option<i64>".to_owned(), true, Parts::default()),
                    FieldType::Float => ("Option<f32>".to_owned(), true, Parts::default()),
                    FieldType::Double => ("Option<f64>".to_owned(), true, Parts::default()),
                    FieldType::Boolean => ("Option<bool>".to_owned(), true, Parts::default()),
                    FieldType::String => ("Option<String>".to_owned(), true, Parts::default()),
                    FieldType::Bytes => ("Option<Vec<u8>>".to_owned(), false, Parts::default()),
                    FieldType::Reference(target) => (
                        format!("Option<{}>", self.rust_type(target)),
                        false,
                        self.parts(target),
                    ),
                };
                StructField {
                    name: f.name(),
                    field_type: f.field_type(),
                    rename: names::lower_camel_case(&ident) != f.name(),
                    ident,
                    rust_type,
                    inline,
                    parts,
                }
            })
            .collect()
    }

    /// The Rust type a reference to `name` is written as.
    pub(super) fn rust_type(&self, name: &str) -> String {
        let c = &self.crate_path;
        match &self.types[name].shape {
            Shape::Object(_) | Shape::Missing => self.idents[name].clone(),
            Shape::List(e) => format!("Vec<{}>", self.rust_type(e)),
            Shape::Set(e) => format!("{c}::model::SetOf<{}>", self.rust_type(e)),
            Shape::Map(k, v) => format!(
                "{c}::model::MapOf<{}, {}>",
                self.rust_type(k),
                self.rust_type(v)
            ),
        }
    }

    /// The name the runtime gives the Rust type of `name` when no option
    /// names it: a struct's name (which its `name` option makes the
    /// schema's), `ListOf<E>`, `SetOf<E>`, `MapOf<K>To<V>` of the parts'
    /// default names.
    fn default_name(&self, name: &str) -> String {
        match &self.types[name].shape {
            Shape::Object(_) | Shape::Missing => name.to_owned(),
            Shape::List(e) => format!("ListOf{}", self.default_name(e)),
            Shape::Set(e) => format!("SetOf{}", self.default_name(e)),
            Shape::Map(k, v) => format!("MapOf{}To{}", self.default_name(k), self.default_name(v)),
        }
    }

    /// The runtime's default hash key of a set (map) whose elements (keys)
    /// are `name`: its primary key, or for an object type with a single
    /// field that is not a reference, that field.
    fn default_hash_key(&self, name: &str) -> Vec<String> {
        let t = &self.types[name];
        let Shape::Object(o) = t.shape else {
            return Vec::new();
        };
        if !t.key.is_empty() {
            return t.key.clone();
        }
        match o.fields() {
            [only] if only.field_type().referenced_type().is_none() => vec![only.name().to_owned()],
            _ => Vec::new(),
        }
    }

    /// The options a reference to `name` needs for the derive to map it to
    /// its schema: its name when the default is another, its hash key when
    /// the default is another, and its parts' options.
    pub(super) fn parts(&self, name: &str) -> Parts {
        let t = &self.types[name];
        let mut parts = Parts::default();
        let (element, map) = match t.shape {
            Shape::Object(_) | Shape::Missing => return parts,
            Shape::List(e) => (Some(e), None),
            Shape::Set(e) => {
                if t.key != self.default_hash_key(e) {
                    parts.hash_key = Some(t.key.clone());
                }
                (Some(e), None)
            }
            Shape::Map(k, v) => {
                if t.key != self.default_hash_key(k) {
                    parts.hash_key = Some(t.key.clone());
                }
                (None, Some((k, v)))
            }
        };
        if self.default_name(name) != name {
            parts.type_name = Some(name.to_owned());
        }
        let nested = |part: &str| {
            let p = self.parts(part);
            (!p.is_empty()).then(|| Box::new(p))
        };
        if let Some(e) = element {
            parts.element = nested(e);
        }
        if let Some((k, v)) = map {
            parts.map_key = nested(k);
            parts.map_value = nested(v);
        }
        parts
    }
}

/// The types `shape` references, each with the field (or part) that does.
fn references<'s>(shape: &Shape<'s>) -> Vec<(&'s str, &'s str)> {
    match *shape {
        Shape::Object(o) => o
            .fields()
            .iter()
            .filter_map(|f| f.field_type().referenced_type().map(|t| (f.name(), t)))
            .collect(),
        Shape::Missing => Vec::new(),
        Shape::List(e) | Shape::Set(e) => vec![("element", e)],
        Shape::Map(k, v) => vec![("key", k), ("value", v)],
    }
}

/// Refuses a data model whose types reference themselves.
fn check_cycles(types: &BTreeMap<&str, Type<'_>>) -> Result<(), Error> {
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        New,
        Active,
        Done,
    }
    fn visit<'s>(
        types: &BTreeMap<&str, Type<'s>>,
        name: &'s str,
        marks: &mut BTreeMap<&'s str, Mark>,
        path: &mut Vec<(&'s str, String)>,
    ) -> Result<(), Error> {
        match marks.get(name).copied().unwrap_or(Mark::New) {
            Mark::Done => return Ok(()),
            Mark::Active => {
                let start = path.iter().position(|(n, _)| *n == name).unwrap_or(0);
                let mut cycle = String::new();
                for (n, via) in &path[start..] {
                    cycle.push_str(n);
                    cycle.push('.');
                    cycle.push_str(via);
                    cycle.push_str(" -> ");
                }
                cycle.push_str(name);
                return Err(Error::CircularReference { path: cycle });
            }
            Mark::New => {}
        }
        marks.insert(name, Mark::Active);
        let t = &types[name];
        for (via, target) in references(&t.shape) {
            path.push((name, via.to_owned()));
            visit(types, target, marks, path)?;
            path.pop();
        }
        marks.insert(name, Mark::Done);
        Ok(())
    }
    let mut marks = BTreeMap::new();
    for &name in types.keys() {
        visit(types, name, &mut marks, &mut Vec::new())?;
    }
    Ok(())
}

/// How an object type with the primary key `key` declares it: `key` on
/// its fields when every path is one of its own fields stored in the record
/// (which have a key form), each once, in field order; field paths on the
/// struct otherwise.
fn key_form(o: &ObjectSchema, key: &[String]) -> KeyForm {
    if key.is_empty() {
        return KeyForm::None;
    }
    let mut positions = Vec::with_capacity(key.len());
    for path in key {
        let position = o
            .fields()
            .iter()
            .position(|f| f.name() == path && f.field_type().referenced_type().is_none());
        match position {
            Some(p) if positions.last().is_none_or(|&last| p > last) => positions.push(p),
            _ => return KeyForm::Paths(key.to_vec()),
        }
    }
    KeyForm::Fields(positions)
}
