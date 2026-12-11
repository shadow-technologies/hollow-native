// SPDX-License-Identifier: Apache-2.0

//! What the generator decides before writing anything: every type of the
//! data model with its keys, the struct of each object type and its
//! fields' identifiers, and for each referenced type the Rust type and the
//! options that make the derive map it back to its schema.

use std::collections::{BTreeMap, HashMap};

use super::names::{self, Namespace};
use super::{Config, Error};
use crate::schema::path::KeyChecker;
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
#[derive(Clone, Default)]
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
    /// Whether clippy would find the field's type too complex
    /// (`clippy::type_complexity`): see [`complexity`].
    pub(super) complex: bool,
}

/// Clippy's `type_complexity` score of `Option<T>`, `T` being the form
/// `form` (each type in it counts ten times its depth, the `Option` at
/// depth one), which clippy warns about above 250.
fn complexity(form: &Form) -> usize {
    10usize.saturating_add(
        form.nodes
            .saturating_mul(2)
            .saturating_add(form.depth_sum)
            .saturating_mul(10),
    )
}

/// The complexity above which a field's type gets
/// `#[allow(clippy::type_complexity)]` on its struct, with a margin under
/// clippy's 250.
const COMPLEX: usize = 200;

/// The whole plan.
pub(super) struct Plan<'s> {
    pub(super) types: BTreeMap<&'s str, Type<'s>>,
    /// In type name order.
    pub(super) structs: Vec<Struct<'s>>,
    /// The Rust form of each type, computed once, in dependency order.
    forms: HashMap<&'s str, Form>,
}

/// What a reference to a type is written as.
struct Form {
    /// The Rust type (`Movie`, `Vec<Actor>`, ...).
    rust_type: String,
    /// The name the runtime gives that Rust type when no option names it:
    /// a struct's name, `ListOf<E>`, `SetOf<E>`, `MapOf<K>To<V>` of the
    /// parts' default names.
    default_name: String,
    /// The options a reference needs for the derive to map it back.
    parts: Parts,
    /// The types in the Rust type (1 for a struct), and the sum of their
    /// depths in it (0 for a struct): what clippy's complexity counts.
    nodes: usize,
    depth_sum: usize,
}

/// The most key fields a struct declares as `key` fields: the arity of the
/// largest tuple implementing [`Key`](crate::read::Key). A longer key is
/// declared with `primary_key = ...` on the struct.
pub(super) const MAX_KEY_FIELDS: usize = 12;

/// The most collection types in the Rust type of one reference (a map of
/// maps doubles at each level): far above any data model's, far below
/// what makes the output huge.
pub(super) const MAX_COLLECTION_TYPES: usize = 256;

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
        for &name in &missing {
            types.entry(name).or_insert(Type {
                name,
                shape: Shape::Missing,
                key: Vec::new(),
            });
        }
        let order = dependency_order(&types)?;
        check_nesting(&types, &order, config.max_depth)?;
        let mut plan = Plan {
            types,
            structs: Vec::new(),
            forms: HashMap::new(),
        };
        plan.resolve_keys(schemas, &missing, config.allow_missing_types)?;
        let (idents, scope) = plan.name_types();
        plan.plan_forms(&order, &idents, &config.crate_path);
        plan.plan_structs((idents, scope));
        Ok(plan)
    }

    /// Checks every key path, by the rules of [`crate::schema::path`] (the
    /// runtime's, and Java's), over the schemas the generated code
    /// describes; with missing types allowed, leaves out the keys that do
    /// not resolve (a path through a missing type cannot be checked),
    /// until every key left resolves.
    fn resolve_keys(
        &mut self,
        schemas: &'s [Schema],
        missing: &[&'s str],
        lenient: bool,
    ) -> Result<(), Error> {
        let given: HashMap<&str, &Schema> = schemas.iter().map(|s| (s.name(), s)).collect();
        // What the generated code describes where it differs from the
        // schemas given: missing types, and types whose key was left out.
        let mut generated: HashMap<&'s str, Schema> = missing
            .iter()
            .map(|&name| (name, Schema::placeholder(name)))
            .collect();
        loop {
            let mut failures = Vec::new();
            {
                let lookup = |name: &str| generated.get(name).or_else(|| given.get(name).copied());
                let mut checker = KeyChecker::new(lookup);
                for t in self.types.values() {
                    let owner = match t.shape {
                        Shape::Object(_) => t.name,
                        Shape::Set(element) => element,
                        Shape::Map(key, _) => key,
                        Shape::List(_) | Shape::Missing => continue,
                    };
                    let failure = t
                        .key
                        .iter()
                        .find_map(|path| checker.check(owner, path).err().map(|err| (path, err)));
                    if let Some((path, err)) = failure {
                        if !lenient {
                            return Err(Error::InvalidKeyPath {
                                type_name: t.name.to_owned(),
                                path: path.clone(),
                                reason: err.reason().to_owned(),
                            });
                        }
                        failures.push(t.name);
                    }
                }
            }
            if failures.is_empty() {
                return Ok(());
            }
            for name in failures {
                if let Some(t) = self.types.get_mut(name) {
                    t.key.clear();
                }
                if let Some(&schema) = given.get(name) {
                    generated.insert(name, schema.without_key());
                }
            }
        }
    }

    /// The struct identifier of each object (and missing) type, claimed in
    /// type name order, and the scope the handles are then claimed in.
    fn name_types(&self) -> (HashMap<&'s str, String>, Namespace) {
        let mut scope = Namespace::default();
        let mut idents = HashMap::new();
        for t in self.types.values() {
            if matches!(t.shape, Shape::Object(_) | Shape::Missing) {
                idents.insert(t.name, scope.claim_numbered(&names::type_ident(t.name)));
            }
        }
        (idents, scope)
    }

    /// The Rust form of every type, in dependency order: each from the
    /// forms of the types it references, computed once (the nesting checks
    /// bound their size).
    fn plan_forms(&mut self, order: &[&'s str], idents: &HashMap<&'s str, String>, krate: &str) {
        let mut forms: HashMap<&'s str, Form> = HashMap::with_capacity(order.len());
        for &name in order {
            let t = &self.types[name];
            let form = match t.shape {
                Shape::Object(_) | Shape::Missing => Form {
                    rust_type: idents[name].clone(),
                    default_name: name.to_owned(),
                    parts: Parts::default(),
                    nodes: 1,
                    depth_sum: 0,
                },
                Shape::List(e) => {
                    let e = &forms[e];
                    Form {
                        rust_type: format!("Vec<{}>", e.rust_type),
                        default_name: format!("ListOf{}", e.default_name),
                        parts: Parts {
                            element: nested(e),
                            ..Parts::default()
                        },
                        nodes: e.nodes.saturating_add(1),
                        depth_sum: e.depth_sum.saturating_add(e.nodes),
                    }
                }
                Shape::Set(element) => {
                    let e = &forms[element];
                    Form {
                        rust_type: format!("{krate}::model::SetOf<{}>", e.rust_type),
                        default_name: format!("SetOf{}", e.default_name),
                        parts: Parts {
                            hash_key: self.declared_hash_key(t, element),
                            element: nested(e),
                            ..Parts::default()
                        },
                        nodes: e.nodes.saturating_add(1),
                        depth_sum: e.depth_sum.saturating_add(e.nodes),
                    }
                }
                Shape::Map(key, value) => {
                    let (k, v) = (&forms[key], &forms[value]);
                    Form {
                        rust_type: format!(
                            "{krate}::model::MapOf<{}, {}>",
                            k.rust_type, v.rust_type
                        ),
                        default_name: format!("MapOf{}To{}", k.default_name, v.default_name),
                        parts: Parts {
                            hash_key: self.declared_hash_key(t, key),
                            map_key: nested(k),
                            map_value: nested(v),
                            ..Parts::default()
                        },
                        nodes: k.nodes.saturating_add(v.nodes).saturating_add(1),
                        depth_sum: (k.depth_sum.saturating_add(k.nodes))
                            .saturating_add(v.depth_sum.saturating_add(v.nodes)),
                    }
                }
            };
            let form = match t.shape {
                Shape::Object(_) | Shape::Missing => form,
                _ if form.default_name == name => form,
                _ => Form {
                    parts: Parts {
                        type_name: Some(name.to_owned()),
                        ..form.parts
                    },
                    ..form
                },
            };
            forms.insert(name, form);
        }
        self.forms = forms;
    }

    /// The hash key a set (map) type `t` whose elements (keys) are `element`
    /// declares: `None` when it is the runtime's default.
    fn declared_hash_key(&self, t: &Type<'s>, element: &str) -> Option<Vec<String>> {
        (t.key != self.default_hash_key(element)).then(|| t.key.clone())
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

    /// The structs and their fields, and how each declares its key.
    fn plan_structs(&mut self, (idents, mut scope): (HashMap<&'s str, String>, Namespace)) {
        let mut structs = Vec::new();
        for t in self.types.values() {
            let Some(ident) = idents.get(t.name) else {
                continue;
            };
            let default_handle = format!("{ident}Ref");
            let handle = scope.claim_numbered(&default_handle);
            let (fields, key) = match t.shape {
                Shape::Object(o) => (self.fields(o), key_form(o, &t.key)),
                _ => (Vec::new(), KeyForm::None),
            };
            structs.push(Struct {
                name: t.name,
                ident: ident.clone(),
                handle: (handle != default_handle).then_some(handle),
                fields,
                key,
            });
        }
        self.structs = structs;
    }

    fn fields(&self, o: &'s ObjectSchema) -> Vec<StructField<'s>> {
        let mut scope = Namespace::default();
        for reserved in names::HANDLE_METHODS {
            scope.reserve(reserved);
        }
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
                let complex = match f.field_type() {
                    FieldType::Reference(target) => {
                        complexity(&self.forms[target.as_str()]) > COMPLEX
                    }
                    _ => false,
                };
                StructField {
                    complex,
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
        self.forms[name].rust_type.clone()
    }

    /// The options a reference to `name` needs for the derive to map it to
    /// its schema: its name when the default is another, its hash key when
    /// the default is another, and its parts' options.
    pub(super) fn parts(&self, name: &str) -> Parts {
        self.forms[name].parts.clone()
    }
}

/// The parts' options of a collection part whose form is `form`, when it
/// has any.
fn nested(form: &Form) -> Option<Box<Parts>> {
    (!form.parts.is_empty()).then(|| Box::new(form.parts.clone()))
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

/// Every type, each after the types it references (a depth-first walk
/// from each type in name order, iterative: a chain of types is as long as
/// the schemas make it); refuses a data model whose types reference
/// themselves, naming the cycle.
fn dependency_order<'s>(types: &BTreeMap<&'s str, Type<'s>>) -> Result<Vec<&'s str>, Error> {
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        Active,
        Done,
    }
    /// A type being walked: its references and the next one to follow.
    struct Frame<'s> {
        name: &'s str,
        references: Vec<(&'s str, &'s str)>,
        next: usize,
    }
    let frame = |name: &'s str| Frame {
        name,
        references: references(&types[name].shape),
        next: 0,
    };
    let mut marks: HashMap<&'s str, Mark> = HashMap::with_capacity(types.len());
    let mut order = Vec::with_capacity(types.len());
    for &root in types.keys() {
        if marks.contains_key(root) {
            continue;
        }
        marks.insert(root, Mark::Active);
        let mut stack = vec![frame(root)];
        while let Some(top) = stack.last_mut() {
            let Some(&(_, target)) = top.references.get(top.next) else {
                marks.insert(top.name, Mark::Done);
                order.push(top.name);
                stack.pop();
                continue;
            };
            top.next += 1;
            match marks.get(target) {
                Some(Mark::Done) => {}
                Some(Mark::Active) => {
                    let start = stack.iter().position(|f| f.name == target).unwrap_or(0);
                    let mut cycle = String::new();
                    for f in &stack[start..] {
                        cycle.push_str(f.name);
                        cycle.push('.');
                        cycle.push_str(f.references[f.next - 1].0);
                        cycle.push_str(" -> ");
                    }
                    cycle.push_str(target);
                    return Err(Error::CircularReference { path: cycle });
                }
                None => {
                    marks.insert(target, Mark::Active);
                    stack.push(frame(target));
                }
            }
        }
    }
    Ok(order)
}

/// Refuses a data model the generated source could not compile, or that
/// would make it huge: a chain of references deeper than `max_depth`
/// (see [`Config::max_depth`]), or a reference whose Rust type nests more
/// than [`MAX_COLLECTION_TYPES`] collections. `order` is the dependency
/// order, so each type's numbers come from those of the types it
/// references.
fn check_nesting<'s>(
    types: &BTreeMap<&'s str, Type<'s>>,
    order: &[&'s str],
    max_depth: usize,
) -> Result<(), Error> {
    // For each type: the longest chain of references from it, and the
    // number of collection types in its Rust type.
    let mut nesting: HashMap<&'s str, (usize, usize)> = HashMap::with_capacity(order.len());
    for &name in order {
        let shape = &types[name].shape;
        let mut depth = 0;
        let mut collections = 0usize;
        for (_, target) in references(shape) {
            let (d, c) = nesting[target];
            depth = depth.max(d + 1);
            collections = collections.saturating_add(c);
        }
        if !matches!(shape, Shape::Object(_) | Shape::Missing) {
            collections = collections.saturating_add(1);
        } else {
            collections = 0;
        }
        if depth > max_depth {
            return Err(Error::TooDeep {
                type_name: name.to_owned(),
                limit: max_depth,
            });
        }
        if collections > MAX_COLLECTION_TYPES {
            return Err(Error::TooLarge {
                type_name: name.to_owned(),
                limit: MAX_COLLECTION_TYPES,
            });
        }
        nesting.insert(name, (depth, collections));
    }
    Ok(())
}

/// How an object type with the primary key `key` declares it: `key` on
/// its fields when every path is one of its own fields stored in the record
/// (which have a key form), each once, in field order, and there are at
/// most [`MAX_KEY_FIELDS`]; field paths on the struct otherwise.
fn key_form(o: &ObjectSchema, key: &[String]) -> KeyForm {
    if key.is_empty() {
        return KeyForm::None;
    }
    if key.len() > MAX_KEY_FIELDS {
        return KeyForm::Paths(key.to_vec());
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
