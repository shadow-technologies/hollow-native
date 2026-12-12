// SPDX-License-Identifier: Apache-2.0

//! The object mapper's runtime: adding a value's records, depth first.
//!
//! [`Writer::add`] finds the plan of the value's Rust type (described and
//! registered on the first add through the write state, then kept by the
//! writer), and calls the value's [`HollowType::add`] with an
//! [`AddContext`] at the plan's root. The derived code then walks the plan
//! by position, in step with the description: the field at position `i` of
//! a record leads to the type that field references, an element to the
//! element type. Nothing is looked up by name, and nothing is allocated
//! once the writer's buffers have grown, but what the values themselves
//! hold.

use std::fmt;

use super::HollowType;
use crate::read::Ordinal;
use crate::write::mapped::{WriteField, WriteNode, WritePlan};
use crate::write::{Error, ObjectType, Writer};

/// Adding one record of a mapped type: what [`HollowType::add`] is given.
///
/// It holds the [`Writer`] and the type's place in the mapping resolved for
/// the write state (its registered type, its field layout, and the
/// resolved places of the types its fields reference), so that a derived
/// `add` writes fields by position and nested records find their types
/// without a lookup. Exactly one of [`object`](AddContext::object),
/// [`list`](AddContext::list), [`set`](AddContext::set) and
/// [`map`](AddContext::map) is called.
///
/// # Panics
///
/// Its methods panic when they do not follow the type's description (a
/// type described as a list added as an object): a bug in a hand-written
/// implementation, never in derived code.
pub struct AddContext<'c, 'a> {
    writer: &'c mut Writer<'a>,
    plan: &'c WritePlan,
    node: usize,
}

impl<'c, 'a> AddContext<'c, 'a> {
    /// Adding a record of the type at `node` of `plan`.
    pub(crate) fn new(
        writer: &'c mut Writer<'a>,
        plan: &'c WritePlan,
        node: usize,
    ) -> AddContext<'c, 'a> {
        AddContext { writer, plan, node }
    }

    /// The node being added.
    fn node(&self) -> &'c WriteNode {
        &self.plan.nodes[self.node]
    }

    /// The panic of a call that does not follow the description.
    fn mismatch(&self, what: &str) -> ! {
        panic!(
            "type {} is added as {what}, which does not follow its description",
            self.node().name()
        )
    }

    /// Adds `value` as a record of the type at `node`, part `part` of the
    /// collection being added.
    fn add_part<T: HollowType>(
        &mut self,
        node: usize,
        part: &str,
        value: &T,
    ) -> Result<Ordinal, Error> {
        let plan = self.plan;
        value
            .add(&mut AddContext::new(self.writer, plan, node))
            .map_err(|err| renamed(err, plan, node, plan.nodes[self.node].name(), part))
    }

    /// Starts the record of the object type being added, every field null.
    ///
    /// # Errors
    ///
    /// [`Error::CycleWritten`] when the state is closed to records.
    pub fn object(&mut self) -> Result<ObjectWriter<'_, 'a>, Error> {
        let WriteNode::Object { ty, fields, .. } = self.node() else {
            self.mismatch("an object type")
        };
        if !self.writer.mapped_accepting() {
            return Err(Error::CycleWritten);
        }
        let level = self.writer.mapped_begin(ty);
        Ok(ObjectWriter {
            writer: self.writer,
            plan: self.plan,
            ty,
            fields,
            level,
        })
    }

    /// Adds each element (a record of `T`, through its own
    /// [`HollowType::add`]), then the list of their ordinals, in order, and
    /// returns the list's ordinal.
    ///
    /// # Errors
    ///
    /// The errors of adding an element (an [`Error::Value`] refusing the
    /// value of a one-field element type, such as an `Integer`, names the
    /// list and `element`), and of [`Writer::add_list`].
    pub fn list<'v, T: HollowType>(
        &mut self,
        elements: impl IntoIterator<Item = &'v T>,
    ) -> Result<Ordinal, Error> {
        let &WriteNode::List { ref ty, element } = self.node() else {
            self.mismatch("a list type")
        };
        let start = self.push_elements(element, elements)?;
        self.writer.mapped_list(ty, start)
    }

    /// Adds each element, then the set of their ordinals, and returns its
    /// ordinal. Elements are added in the order given: callers that hold an
    /// unordered collection sort it first (see the [module](super)
    /// documentation, "Determinism"). Elements that are the same record are
    /// stored once.
    ///
    /// # Errors
    ///
    /// As [`list`](AddContext::list).
    pub fn set<'v, T: HollowType>(
        &mut self,
        elements: impl IntoIterator<Item = &'v T>,
    ) -> Result<Ordinal, Error> {
        let &WriteNode::Set { ref ty, element } = self.node() else {
            self.mismatch("a set type")
        };
        let start = self.push_elements(element, elements)?;
        self.writer.mapped_set_record(ty, start)
    }

    /// Adds each element in turn and pushes its ordinal on the writer's
    /// stack; returns where its elements start, or pops them on an error.
    fn push_elements<'v, T: HollowType>(
        &mut self,
        element: usize,
        elements: impl IntoIterator<Item = &'v T>,
    ) -> Result<usize, Error> {
        let start = self.writer.mapped_stack().len();
        for value in elements {
            match self.add_part(element, "element", value) {
                Ok(ordinal) => self.writer.mapped_stack().push(ordinal),
                Err(err) => {
                    self.writer.mapped_stack().truncate(start);
                    return Err(err);
                }
            }
        }
        Ok(start)
    }

    /// Adds each key and value (key first), then the map of their ordinals,
    /// and returns its ordinal. Entries are added in the order given.
    ///
    /// # Errors
    ///
    /// As [`list`](AddContext::list), naming `key` or `value`.
    pub fn map<'v, K: HollowType, V: HollowType>(
        &mut self,
        entries: impl IntoIterator<Item = (&'v K, &'v V)>,
    ) -> Result<Ordinal, Error> {
        let &WriteNode::Map { ref ty, key, value } = self.node() else {
            self.mismatch("a map type")
        };
        let start = self.writer.mapped_entry_stack().len();
        for (k, v) in entries {
            let entry = self
                .add_part(key, "key", k)
                .and_then(|k| Ok((k, self.add_part(value, "value", v)?)));
            match entry {
                Ok(entry) => self.writer.mapped_entry_stack().push(entry),
                Err(err) => {
                    self.writer.mapped_entry_stack().truncate(start);
                    return Err(err);
                }
            }
        }
        self.writer.mapped_map(ty, start)
    }

    /// Adds the elements of an unordered set in their [`Ord`] order, so that
    /// the same set always gives the same records (the mapping of `HashSet`).
    /// Sorts in a buffer the writer keeps.
    pub(crate) fn set_sorted<'v, T: HollowType + Ord>(
        &mut self,
        elements: impl Iterator<Item = &'v T>,
    ) -> Result<Ordinal, Error> {
        // The writer's buffer of `usize` becomes, empty, a buffer of
        // references, and back: collecting an empty vector into another of
        // the same layout reuses its allocation.
        let buffer = self.writer.mapped_sort_buffer();
        let mut sorted: Vec<&'v T> = buffer.into_iter().filter_map(|_| None).collect();
        sorted.extend(elements);
        sorted.sort_unstable();
        let result = self.set(sorted.iter().copied());
        sorted.clear();
        let buffer = sorted.into_iter().filter_map(|_| None).collect();
        self.writer.mapped_return_sort_buffer(buffer);
        result
    }

    /// Adds the entries of an unordered map in the [`Ord`] order of their
    /// keys (the mapping of `HashMap`), as [`set_sorted`](Self::set_sorted).
    pub(crate) fn map_sorted<'v, K: HollowType + Ord, V: HollowType>(
        &mut self,
        entries: impl Iterator<Item = (&'v K, &'v V)>,
    ) -> Result<Ordinal, Error> {
        let buffer = self.writer.mapped_pair_buffer();
        let mut sorted: Vec<(&'v K, &'v V)> = buffer.into_iter().filter_map(|_| None).collect();
        sorted.extend(entries);
        sorted.sort_unstable_by(|a, b| a.0.cmp(b.0));
        let result = self.map(sorted.iter().copied());
        sorted.clear();
        let buffer = sorted.into_iter().filter_map(|_| None).collect();
        self.writer.mapped_return_pair_buffer(buffer);
        result
    }
}

/// `err`, from adding a record of the type at `node`, as an error of the
/// field (or collection part) `field` of `owner` that refers to it, when it
/// is the refusal of a one-field type's value: `Movie.budget: i32::MIN is
/// Hollow's null` rather than `Integer.value: ...`.
fn renamed(err: Error, plan: &WritePlan, node: usize, owner: &str, field: &str) -> Error {
    let target = &plan.nodes[node];
    match err {
        Error::Value {
            type_name, reason, ..
        } if target.is_boxed() && type_name == target.name() => Error::Value {
            type_name: owner.to_owned(),
            field: field.to_owned(),
            reason,
        },
        other => other,
    }
}

impl fmt::Debug for AddContext<'_, '_> {
    /// The type being added.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AddContext")
            .field("type_name", &self.node().name())
            .finish()
    }
}

/// The record of a mapped object type being added
/// ([`AddContext::object`]): a derived `add` writes each field through
/// [`field`](ObjectWriter::field), by its position, then calls
/// [`add`](ObjectWriter::add). Dropped without being added, it adds
/// nothing.
pub struct ObjectWriter<'c, 'a> {
    writer: &'c mut Writer<'a>,
    plan: &'c WritePlan,
    ty: &'c ObjectType,
    fields: &'c [WriteField],
    /// The writer's level holding the record's fields.
    level: usize,
}

impl<'a> ObjectWriter<'_, 'a> {
    /// The field at `position` (its place among the fields the type's
    /// [`describe`](HollowType::describe) described), which
    /// [`Field::write`](super::Field::write) writes.
    ///
    /// # Panics
    ///
    /// When `position` is not a position of the type: a derive bug, since
    /// positions are generated from the same declaration as the description.
    #[inline]
    pub fn field(&mut self, position: usize) -> FieldWriter<'_, 'a> {
        FieldWriter {
            writer: self.writer,
            plan: self.plan,
            ty: self.ty,
            field: &self.fields[position],
            position,
            level: self.level,
        }
    }

    /// Adds the record and returns its ordinal, as
    /// [`RecordBuilder::add`](crate::write::RecordBuilder::add) does.
    ///
    /// # Errors
    ///
    /// As [`RecordBuilder::add`](crate::write::RecordBuilder::add).
    pub fn add(self) -> Result<Ordinal, Error> {
        self.writer.mapped_finish(self.ty, self.level)
    }
}

impl fmt::Debug for ObjectWriter<'_, '_> {
    /// The type and its fields.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let fields: Vec<&str> = self.fields.iter().map(|f| &*f.name).collect();
        f.debug_struct("ObjectWriter")
            .field("type_name", &self.ty.name())
            .field("fields", &fields)
            .finish()
    }
}

/// One field of a mapped record being added: what
/// [`Field::write`](super::Field::write) is given.
///
/// The setters store an inline value and refuse what the mapping refuses
/// (see the [module](super) documentation): unlike
/// [`RecordBuilder`](crate::write::RecordBuilder)'s, `set_int` refuses
/// `i32::MIN` and `set_long` `i64::MIN` with [`Error::Value`], naming the
/// type and field. A field left unset is null. A setter of another type
/// than the field's (a bug in a hand-written [`Field`](super::Field)
/// implementation) makes the record's [`add`](ObjectWriter::add) fail with
/// [`Error::WrongFieldType`].
pub struct FieldWriter<'r, 'a> {
    writer: &'r mut Writer<'a>,
    plan: &'r WritePlan,
    ty: &'r ObjectType,
    field: &'r WriteField,
    position: usize,
    level: usize,
}

impl<'a> FieldWriter<'_, 'a> {
    /// Sets an `int` field.
    ///
    /// # Errors
    ///
    /// [`Error::Value`] for `i32::MIN`, Hollow's null.
    #[inline]
    pub fn set_int(&mut self, value: i32) -> Result<(), Error> {
        if value == i32::MIN {
            return Err(self.refuse(
                "i32::MIN is Hollow's null for an int and would read back as null; use an Option for null",
            ));
        }
        self.writer
            .mapped_int(self.ty, self.level, self.position, value);
        Ok(())
    }

    /// Sets a `long` field.
    ///
    /// # Errors
    ///
    /// [`Error::Value`] for `i64::MIN`, Hollow's null.
    #[inline]
    pub fn set_long(&mut self, value: i64) -> Result<(), Error> {
        if value == i64::MIN {
            return Err(self.refuse(
                "i64::MIN is Hollow's null for a long and would read back as null; use an Option for null",
            ));
        }
        self.writer
            .mapped_long(self.ty, self.level, self.position, value);
        Ok(())
    }

    /// Sets a `float` field; NaN is stored as Java's canonical NaN.
    #[inline]
    pub fn set_float(&mut self, value: f32) {
        self.writer
            .mapped_float(self.ty, self.level, self.position, value);
    }

    /// Sets a `double` field; NaN is stored as Java's canonical NaN.
    #[inline]
    pub fn set_double(&mut self, value: f64) {
        self.writer
            .mapped_double(self.ty, self.level, self.position, value);
    }

    /// Sets a `boolean` field.
    #[inline]
    pub fn set_bool(&mut self, value: bool) {
        self.writer
            .mapped_bool(self.ty, self.level, self.position, value);
    }

    /// Sets a `string` field.
    #[inline]
    pub fn set_str(&mut self, value: &str) {
        self.writer
            .mapped_str(self.ty, self.level, self.position, value);
    }

    /// Sets a `bytes` field.
    #[inline]
    pub fn set_bytes(&mut self, value: &[u8]) {
        self.writer
            .mapped_bytes(self.ty, self.level, self.position, value);
    }

    /// Leaves the field null: what an `Option` field writes for `None`.
    #[inline]
    pub fn set_null(&mut self) {
        self.writer.mapped_null(self.level, self.position);
    }

    /// Sets a reference field: `add` adds the referenced record (and what
    /// it references) through the context of the referenced type, typically
    /// `|cx| value.add(cx)`, and the field takes its ordinal.
    ///
    /// # Errors
    ///
    /// `add`'s; an [`Error::Value`] refusing the value of a one-field type
    /// (`Some(i32::MIN)` in an `Option<i32>` field, an `Integer`) names this
    /// field.
    ///
    /// # Panics
    ///
    /// When the field was described as inline: a bug in a hand-written
    /// [`Field`](super::Field) implementation.
    pub fn set_reference<F>(&mut self, add: F) -> Result<(), Error>
    where
        F: FnOnce(&mut AddContext<'_, 'a>) -> Result<Ordinal, Error>,
    {
        let Some(target) = self.field.target else {
            panic!(
                "field {}.{} is added as a reference but was described as inline",
                self.ty.name(),
                self.field.name
            )
        };
        self.writer.mapped_nest(self.level);
        let added = add(&mut AddContext::new(self.writer, self.plan, target));
        self.writer.mapped_unnest(self.level);
        let ordinal = added
            .map_err(|err| renamed(err, self.plan, target, self.ty.name(), &self.field.name))?;
        self.writer
            .mapped_ref(self.ty, self.level, self.position, ordinal);
        Ok(())
    }

    /// The [`Error::Value`] that refuses this field's value for `reason`:
    /// for a [`Field`](super::Field) implementation with checks of its own,
    /// such as a `u64` above `i64::MAX`.
    pub fn refuse(&self, reason: &'static str) -> Error {
        Error::Value {
            type_name: self.ty.name().to_owned(),
            field: self.field.name.to_string(),
            reason,
        }
    }
}

impl fmt::Debug for FieldWriter<'_, '_> {
    /// The type and the field.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FieldWriter")
            .field("type_name", &self.ty.name())
            .field("field", &self.field.name)
            .finish()
    }
}
