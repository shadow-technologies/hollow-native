// SPDX-License-Identifier: Apache-2.0

//! Canonical record identities, valid within a single comparison. Intern
//! records bottom-up so a shared child is read once per state and equality
//! never depends on a hash being collision-free.

use std::collections::HashMap;

use super::Error;
use crate::read::{FieldValue, HollowStr, ObjectState, Ordinal, ReadState, TypeState};

type Id = usize;
type Record<'a> = (&'a str, Ordinal);

#[derive(Eq, PartialEq, Hash)]
pub(super) enum Value<'a> {
    Int(i32),
    Long(i64),
    Bool(bool),
    Float(u32),
    Double(u64),
    String(HollowStr<'a>),
    Bytes(&'a [u8]),
    Ref(Id),
}

impl<'a> Value<'a> {
    // Java compares canonical NaNs and distinguishes signed zeros. An
    // unexpanded primary-key reference (path ending in !) is an ordinal.
    pub(super) fn from_field(field: FieldValue<'a>) -> Self {
        match field {
            FieldValue::Int(v) => Self::Int(v),
            FieldValue::Long(v) => Self::Long(v),
            FieldValue::Bool(v) => Self::Bool(v),
            FieldValue::Float(v) => Self::Float(if v.is_nan() { f32::NAN } else { v }.to_bits()),
            FieldValue::Double(v) => Self::Double(if v.is_nan() { f64::NAN } else { v }.to_bits()),
            FieldValue::String(v) => Self::String(v),
            FieldValue::Bytes(v) => Self::Bytes(v),
            FieldValue::Ref(v) => Self::Ref(v as usize),
        }
    }
}

#[derive(Eq, PartialEq, Hash)]
enum Node<'a> {
    Object(Vec<(&'a str, Value<'a>)>),
    List(Vec<Id>),
    Set(Vec<Id>),
    Map(Vec<(Id, Id)>),
}

#[derive(Default)]
pub(super) struct Content<'a> {
    nodes: HashMap<(&'a str, Node<'a>), Id>,
    // Each side has its own ordinal space. None marks a pending ancestor.
    ids: [HashMap<Record<'a>, Option<Id>>; 2],
}

impl<'a> Content<'a> {
    pub(super) fn field(
        &mut self,
        side: usize,
        state: &'a ReadState,
        object: &'a ObjectState,
        ordinal: Ordinal,
        index: usize,
    ) -> Result<Option<Value<'a>>, Error> {
        match object.read_value(ordinal, index) {
            Some(FieldValue::Ref(r)) => {
                let name = object.schema().fields()[index]
                    .field_type()
                    .referenced_type()
                    .unwrap();
                Ok(Some(Value::Ref(self.id(side, state, (name, r))?)))
            }
            value => Ok(value.map(Value::from_field)),
        }
    }

    pub(super) fn id(
        &mut self,
        side: usize,
        state: &'a ReadState,
        root: Record<'a>,
    ) -> Result<Id, Error> {
        let ids = &mut self.ids[side];
        if let Some(Some(id)) = ids.get(&root) {
            return Ok(*id);
        }
        // Explicit postorder walk: a deep chain must not consume call stack.
        let mut stack = vec![(root, false)];
        while let Some((record @ (name, ord), finish)) = stack.pop() {
            if !finish {
                match ids.get(&record) {
                    Some(Some(_)) => continue,
                    Some(None) => return Err(Error::Cycle(name.to_owned(), ord)),
                    None => {}
                }
            }
            let ty = state
                .type_state(name)
                .filter(|t| t.populated_ordinals().contains(ord))
                .ok_or_else(|| Error::MissingRecord(name.to_owned(), ord))?;
            if !finish {
                ids.insert(record, None);
                stack.push((record, true));
                children(ty, ord, |child| stack.push((child, false)));
            } else {
                let node = canonical(ty, ord, |child| ids[&child].unwrap());
                let next = self.nodes.len();
                let id = *self.nodes.entry((name, node)).or_insert(next);
                ids.insert(record, Some(id));
            }
        }
        Ok(ids[&root].unwrap())
    }
}

fn children<'a>(ty: &'a TypeState, ord: Ordinal, mut visit: impl FnMut(Record<'a>)) {
    match ty {
        TypeState::Object(t) => {
            for (i, field) in t.schema().fields().iter().enumerate() {
                if let Some(name) = field.field_type().referenced_type() {
                    if let Some(child) = t.read_ref(ord, i) {
                        visit((name, child));
                    }
                }
            }
        }
        TypeState::List(t) => {
            for child in t.record(ord).unwrap().iter() {
                visit((t.schema().element_type(), child));
            }
        }
        TypeState::Set(t) => {
            for child in t.record(ord).unwrap().iter() {
                visit((t.schema().element_type(), child));
            }
        }
        TypeState::Map(t) => {
            for (k, v) in t.record(ord).unwrap().iter() {
                visit((t.schema().key_type(), k));
                visit((t.schema().value_type(), v));
            }
        }
    }
}

// Children are already interned. Sorting the ids of unordered collections
// removes hash table layout from the comparison, retaining multiplicity.
fn canonical<'a>(ty: &'a TypeState, ord: Ordinal, id: impl Fn(Record<'a>) -> Id) -> Node<'a> {
    match ty {
        TypeState::Object(t) => {
            let mut fields = Vec::new();
            for (i, field) in t.schema().fields().iter().enumerate() {
                let value = match t.read_value(ord, i) {
                    None => continue, // An absent field and a null field compare equal.
                    Some(FieldValue::Ref(r)) => {
                        Value::Ref(id((field.field_type().referenced_type().unwrap(), r)))
                    }
                    Some(v) => Value::from_field(v),
                };
                fields.push((field.name(), value));
            }
            fields.sort_unstable_by_key(|&(name, _)| name);
            Node::Object(fields)
        }
        TypeState::List(t) => Node::List(
            t.record(ord)
                .unwrap()
                .iter()
                .map(|r| id((t.schema().element_type(), r)))
                .collect(),
        ),
        TypeState::Set(t) => {
            let mut children: Vec<_> = t
                .record(ord)
                .unwrap()
                .iter()
                .map(|r| id((t.schema().element_type(), r)))
                .collect();
            children.sort_unstable();
            Node::Set(children)
        }
        TypeState::Map(t) => {
            let mut pairs: Vec<_> = t
                .record(ord)
                .unwrap()
                .iter()
                .map(|(k, v)| {
                    (
                        id((t.schema().key_type(), k)),
                        id((t.schema().value_type(), v)),
                    )
                })
                .collect();
            pairs.sort_unstable();
            Node::Map(pairs)
        }
    }
}
