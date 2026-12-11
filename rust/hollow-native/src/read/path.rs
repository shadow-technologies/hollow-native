// SPDX-License-Identifier: Apache-2.0

//! Field paths: a dotted path from a type to a value, bound to the type
//! states of one state, as Java's `FieldPaths.createFieldPath` binds it.
//!
//! The hash keys of sets and maps and the keys of unique key indexes follow
//! references only, and *expand* a path that ends at a reference: into the
//! referenced type's only field, or into its single-field primary key,
//! unless the path ends in `!` (Java's `createFieldPathForPrimaryKey`). The
//! paths of hash indexes also step into lists and sets (`element`) and maps
//! (`key`, `value`), and are never expanded.
//!
//! A resolved path to a value is read with a [`KeyPath`], which holds the
//! states it reads (as [`Arc`]s) and follows the references of a record to
//! the field holding the value.

use std::sync::Arc;

use super::{MapState, ObjectRecord, ObjectState, Ordinal, TypeState};
use crate::schema::{Field, FieldType};

/// The type state named `name` in `types`, sorted by name.
pub(crate) fn find_type<'t>(types: &'t [TypeState], name: &str) -> Option<&'t TypeState> {
    types
        .binary_search_by(|t| t.name().cmp(name))
        .ok()
        .map(|i| &types[i])
}

/// One step of a resolved path.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Segment<'t> {
    /// A field of an object type, at `index` in its schema.
    Field {
        state: &'t Arc<ObjectState>,
        index: usize,
        field: &'t Field,
    },
    /// The elements of a list or set type.
    Element(&'t TypeState),
    /// The keys of a map type.
    MapKey(&'t Arc<MapState>),
    /// The values of a map type.
    MapValue(&'t Arc<MapState>),
}

impl<'t> Segment<'t> {
    /// The segment's name in a path.
    pub(crate) fn name(&self) -> &'t str {
        match self {
            Segment::Field { field, .. } => field.name(),
            Segment::Element(_) => "element",
            Segment::MapKey(_) => "key",
            Segment::MapValue(_) => "value",
        }
    }

    /// The type the segment leads to: the referenced type of a reference
    /// field, a collection's element type, a map's key or value type; `None`
    /// for a field holding a value.
    pub(crate) fn leads_to(&self) -> Option<&'t str> {
        match self {
            Segment::Field { field, .. } => field.field_type().referenced_type(),
            Segment::Element(TypeState::List(list)) => Some(list.schema().element_type()),
            Segment::Element(TypeState::Set(set)) => Some(set.schema().element_type()),
            Segment::Element(_) => None,
            Segment::MapKey(map) => Some(map.schema().key_type()),
            Segment::MapValue(map) => Some(map.schema().value_type()),
        }
    }

    /// Whether the segment is a field of an object type.
    pub(crate) fn is_field(&self) -> bool {
        matches!(self, Segment::Field { .. })
    }
}

/// Why a path cannot be bound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PathError {
    /// A type the path crosses is not in the state: filtered out, or absent
    /// from the data model (Java's `NOT_BINDABLE`).
    NotBindable(String),
    /// The path does not name a field, steps into a value, or cannot be
    /// expanded.
    Invalid(String),
}

impl PathError {
    /// What is wrong, for an error message.
    pub(crate) fn reason(&self) -> &str {
        match self {
            PathError::NotBindable(reason) | PathError::Invalid(reason) => reason,
        }
    }
}

/// How a path is bound.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PathRules {
    /// Expand a path that ends at a reference (keys); a trailing `!` on the
    /// path turns it off.
    pub(crate) auto_expand: bool,
    /// Allow `element`, `key` and `value` segments (hash indexes).
    pub(crate) traverse: bool,
}

impl PathRules {
    /// The rules of unique keys and set and map hash keys.
    pub(crate) const KEY: PathRules = PathRules {
        auto_expand: true,
        traverse: false,
    };
    /// The rules of hash index paths.
    pub(crate) const HASH_INDEX: PathRules = PathRules {
        auto_expand: false,
        traverse: true,
    };
}

/// Binds `path`, from the type `root`, to `types` (sorted by name). With
/// [`PathRules::KEY`], a trailing `!` stops the expansion.
pub(crate) fn resolve<'t>(
    types: &'t [TypeState],
    root: &str,
    path: &str,
    rules: PathRules,
) -> Result<Vec<Segment<'t>>, PathError> {
    let (path, auto_expand) = match path.strip_suffix('!') {
        Some(path) if rules.auto_expand => (path, false),
        _ => (path, rules.auto_expand),
    };
    let mut segments = Vec::new();
    // Expansion steps into a new type each time; a data model has fewer
    // types than this unless a type refers to itself, which would expand
    // forever.
    let mut budget = types.len() + 1;
    resolve_into(
        types,
        root,
        path,
        auto_expand,
        rules.traverse,
        &mut segments,
        &mut budget,
    )?;
    Ok(segments)
}

fn resolve_into<'t>(
    types: &'t [TypeState],
    root: &str,
    path: &str,
    auto_expand: bool,
    traverse: bool,
    segments: &mut Vec<Segment<'t>>,
    budget: &mut usize,
) -> Result<(), PathError> {
    let names: Vec<&str> = if path.is_empty() {
        Vec::new()
    } else {
        path.split('.').collect()
    };
    let mut leads_to = Some(root);
    for (i, &name) in names.iter().enumerate() {
        let type_name = leads_to.unwrap_or_default();
        let Some(t) = find_type(types, type_name) else {
            return Err(PathError::NotBindable(format!(
                "type {type_name} is not in the state"
            )));
        };
        let segment = match t {
            TypeState::Object(state) => {
                let fields = state.schema().fields();
                let Some(index) = fields.iter().position(|f| f.name() == name) else {
                    return Err(PathError::Invalid(format!(
                        "no field {name} in {type_name}"
                    )));
                };
                Segment::Field {
                    state,
                    index,
                    field: &fields[index],
                }
            }
            _ if !traverse => {
                return Err(PathError::Invalid(format!(
                    "{type_name} is a {} type, which a key path cannot step into",
                    t.kind()
                )));
            }
            TypeState::List(_) | TypeState::Set(_) if name == "element" => Segment::Element(t),
            TypeState::Map(map) if name == "key" => Segment::MapKey(map),
            TypeState::Map(map) if name == "value" => Segment::MapValue(map),
            TypeState::Map(_) => {
                return Err(PathError::Invalid(format!(
                    "map {type_name} has no {name:?}, only \"key\" and \"value\""
                )));
            }
            _ => {
                return Err(PathError::Invalid(format!(
                    "{} {type_name} has no {name:?}, only \"element\"",
                    t.kind()
                )));
            }
        };
        leads_to = segment.leads_to();
        segments.push(segment);
        if i + 1 < names.len() && leads_to.is_none() {
            return Err(PathError::Invalid(format!(
                "{type_name}.{name} is a value, which a path cannot step into"
            )));
        }
    }
    if !auto_expand {
        return Ok(());
    }
    while let Some(type_name) = leads_to {
        *budget = budget
            .checked_sub(1)
            .ok_or_else(|| PathError::Invalid(format!("expanding into {type_name} never ends")))?;
        let Some(t) = find_type(types, type_name) else {
            return Err(PathError::NotBindable(format!(
                "type {type_name} is not in the state"
            )));
        };
        let TypeState::Object(state) = t else {
            return Err(PathError::Invalid(format!(
                "the path cannot be expanded into {} type {type_name}",
                t.kind()
            )));
        };
        let schema = state.schema();
        match (schema.fields(), schema.primary_key()) {
            ([field], _) => {
                let segment = Segment::Field {
                    state,
                    index: 0,
                    field,
                };
                leads_to = segment.leads_to();
                segments.push(segment);
            }
            (_, Some([key])) => {
                return resolve_into(types, type_name, key, true, false, segments, budget);
            }
            _ => {
                return Err(PathError::Invalid(format!(
                    "the path cannot be expanded into {type_name}, which has more than one \
                     field and no single-field primary key"
                )));
            }
        }
    }
    Ok(())
}

/// A resolved path through references to one field: what a key field
/// reads. It holds the object states it reads.
#[derive(Clone, Debug)]
pub(crate) struct KeyPath {
    /// The reference fields followed, in order.
    refs: Box<[(Arc<ObjectState>, usize)]>,
    /// The state and position of the field holding the value.
    leaf: (Arc<ObjectState>, usize),
    /// The leaf field's type.
    field_type: FieldType,
}

impl KeyPath {
    /// The path of `segments`, which are fields of object types (references
    /// but for the last). `None` when they are not, or there are none.
    pub(crate) fn new<'t>(segments: &[Segment<'t>]) -> Option<KeyPath> {
        fn field<'t>(s: &Segment<'t>) -> Option<(Arc<ObjectState>, usize, &'t Field)> {
            match *s {
                Segment::Field {
                    state,
                    index,
                    field,
                } => Some((Arc::clone(state), index, field)),
                _ => None,
            }
        }
        let (last, refs) = segments.split_last()?;
        let refs = refs
            .iter()
            .map(|s| field(s).map(|(state, index, _)| (state, index)))
            .collect::<Option<Box<[_]>>>()?;
        let (state, index, leaf) = field(last)?;
        Some(KeyPath {
            refs,
            leaf: (state, index),
            field_type: leaf.field_type().clone(),
        })
    }

    /// The type of the field the path ends at.
    pub(crate) fn field_type(&self) -> &FieldType {
        &self.field_type
    }

    /// The record holding the value for the record at `ordinal` of the
    /// path's first type, and the value's position; `None` when a reference
    /// on the way is null or a record is missing.
    #[inline]
    pub(crate) fn reach(&self, mut ordinal: Ordinal) -> Option<(ObjectRecord<'_>, usize)> {
        for (state, field) in &self.refs {
            ordinal = state.read_ref(ordinal, *field)?;
        }
        Some((self.leaf.0.record(ordinal)?, self.leaf.1))
    }

    /// Whether every state the path reads is the state of its type in
    /// `types` (sorted by name): then binding the path again to `types`
    /// would give the same path.
    pub(crate) fn is_bound_to(&self, types: &[TypeState]) -> bool {
        self.states().all(|state| {
            find_type(types, state.schema().name())
                .and_then(TypeState::as_object)
                .is_some_and(|current| Arc::ptr_eq(current, state))
        })
    }

    /// Whether `other` reads the same fields of the same types as this path
    /// (of the same or another state): the same references in the same
    /// order, and the same leaf field of the same type.
    pub(crate) fn same_shape(&self, other: &KeyPath) -> bool {
        let step = |(a, i): &(Arc<ObjectState>, usize), (b, j): &(Arc<ObjectState>, usize)| {
            i == j && a.schema().name() == b.schema().name()
        };
        self.refs.len() == other.refs.len()
            && self.refs.iter().zip(&*other.refs).all(|(a, b)| step(a, b))
            && step(&self.leaf, &other.leaf)
            && self.field_type == other.field_type
    }

    /// Whether the path follows at least one reference.
    pub(crate) fn has_refs(&self) -> bool {
        !self.refs.is_empty()
    }

    /// The object states the path reads.
    pub(crate) fn states(&self) -> impl Iterator<Item = &Arc<ObjectState>> {
        self.refs
            .iter()
            .map(|(state, _)| state)
            .chain(std::iter::once(&self.leaf.0))
    }
}
