// SPDX-License-Identifier: Apache-2.0

//! The object mapper's plan of a Rust type for one write state: the
//! described model ([`crate::model`]) with each type registered and its
//! handle resolved, built once per state and Rust type, so that adding a
//! value looks nothing up by name.

use std::sync::Arc;

use super::types::TypeInfo;
use super::{Error, ListType, MapType, ObjectType, SetType};
use crate::model::{Described, Shape};
use crate::schema::{Schema, SchemaKind};

/// A described model resolved against one write state: one node per node of
/// the model, in the same order, so that the positions the derived code
/// passes lead from node to node.
pub(crate) struct WritePlan {
    pub(crate) nodes: Box<[WriteNode]>,
    pub(crate) root: usize,
}

/// One type of a plan, with the handle records of it are added through.
pub(crate) enum WriteNode {
    /// An object type; `boxed` for a one-field type (a boxed scalar,
    /// `String`, `Date`, an enum).
    Object {
        ty: ObjectType,
        fields: Box<[WriteField]>,
        boxed: bool,
    },
    List {
        ty: ListType,
        element: usize,
    },
    Set {
        ty: SetType,
        element: usize,
    },
    Map {
        ty: MapType,
        key: usize,
        value: usize,
    },
}

/// A field of an object node.
pub(crate) struct WriteField {
    /// The field's Hollow name, for errors.
    pub(crate) name: Box<str>,
    /// The node a reference field references.
    pub(crate) target: Option<usize>,
}

impl WriteNode {
    /// The type's name.
    pub(crate) fn name(&self) -> &str {
        match self {
            WriteNode::Object { ty, .. } => ty.name(),
            WriteNode::List { ty, .. } => ty.name(),
            WriteNode::Set { ty, .. } => ty.name(),
            WriteNode::Map { ty, .. } => ty.name(),
        }
    }

    /// Whether the node is a one-field type, whose value errors are
    /// reported as errors of the field that references it.
    pub(crate) fn is_boxed(&self) -> bool {
        matches!(self, WriteNode::Object { boxed: true, .. })
    }
}

impl WritePlan {
    /// Registers the types of `model` through `register` (each schema, with
    /// its pinned shard count or 0), then resolves each node's handle
    /// through `handle`.
    pub(super) fn new(
        model: &Described,
        mut register: impl FnMut(Schema, u32) -> Result<(), Error>,
        handle: impl Fn(&str, SchemaKind) -> Result<Arc<TypeInfo>, Error>,
    ) -> Result<WritePlan, Error> {
        for schema in model.schemas.iter() {
            let shards = model
                .shards
                .iter()
                .find(|(name, _)| name == schema.name())
                .map_or(0, |&(_, n)| n);
            register(schema.clone(), shards)?;
        }
        let nodes = model
            .nodes
            .iter()
            .map(|node| {
                let name = node.name.as_str();
                Ok(match &node.shape {
                    Shape::Object { fields, boxed } => WriteNode::Object {
                        ty: ObjectType::new(handle(name, SchemaKind::Object)?),
                        fields: fields
                            .iter()
                            .map(|f| WriteField {
                                name: f.name.as_str().into(),
                                target: f.target,
                            })
                            .collect(),
                        boxed: *boxed,
                    },
                    Shape::List { element } => WriteNode::List {
                        ty: ListType::new(handle(name, SchemaKind::List)?),
                        element: *element,
                    },
                    Shape::Set { element } => WriteNode::Set {
                        ty: SetType::new(handle(name, SchemaKind::Set)?),
                        element: *element,
                    },
                    Shape::Map { key, value } => WriteNode::Map {
                        ty: MapType::new(handle(name, SchemaKind::Map)?),
                        key: *key,
                        value: *value,
                    },
                    Shape::Pending => unreachable!("a described model has no pending node"),
                })
            })
            .collect::<Result<_, Error>>()?;
        Ok(WritePlan {
            nodes,
            root: model.root,
        })
    }
}
