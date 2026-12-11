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
use crate::schema::path::StepKind;
use crate::schema::{self, Field, FieldType};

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

pub(crate) use crate::schema::path::{PathError, PathRules};

/// Binds `path`, from the type `root`, to `types` (sorted by name), by the
/// rules of [`crate::schema::path`]. With [`PathRules::KEY`], a trailing `!`
/// stops the expansion.
pub(crate) fn resolve<'t>(
    types: &'t [TypeState],
    root: &str,
    path: &str,
    rules: PathRules,
) -> Result<Vec<Segment<'t>>, PathError> {
    let lookup = |name: &str| find_type(types, name).map(TypeState::schema);
    let steps = schema::path::resolve(lookup, types.len(), root, path, rules)?;
    let segments = steps.iter().map(|step| {
        // Every step was resolved over these types' schemas.
        let t = find_type(types, step.type_name())?;
        Some(match (t, step.kind) {
            (TypeState::Object(state), StepKind::Field(index)) => Segment::Field {
                state,
                index,
                field: &state.schema().fields()[index],
            },
            (TypeState::List(_) | TypeState::Set(_), StepKind::Element) => Segment::Element(t),
            (TypeState::Map(map), StepKind::MapKey) => Segment::MapKey(map),
            (TypeState::Map(map), StepKind::MapValue) => Segment::MapValue(map),
            _ => return None,
        })
    });
    segments
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| PathError::Invalid(format!("{root}.{path} does not bind")))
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

    /// The object states the path reads.
    pub(crate) fn states(&self) -> impl Iterator<Item = &Arc<ObjectState>> {
        self.refs
            .iter()
            .map(|(state, _)| state)
            .chain(std::iter::once(&self.leaf.0))
    }
}
