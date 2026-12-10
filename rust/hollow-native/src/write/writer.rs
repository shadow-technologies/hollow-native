// SPDX-License-Identifier: Apache-2.0

//! Writers, the records they build, and the type handles they build them
//! for.

use std::fmt;
use std::sync::Arc;

use super::{Error, Ordinal};
use crate::model::HollowType;
use crate::schema::{ListSchema, MapSchema, ObjectSchema, SetSchema};

/// Adds records to a [`WriteState`](super::WriteState) from one thread:
/// the per-thread half of Java's `HollowWriteStateEngine.add` and
/// `HollowObjectMapper.add`.
///
/// A writer owns the buffers records are encoded in and caches the types
/// it resolved, so it allocates nothing per record once its buffers have
/// grown, and the add path takes no lock beyond the ordinal map's own. Take
/// one per thread with [`WriteState::writer`](super::WriteState::writer)
/// (or [`Cycle::writer`](crate::producer::Cycle::writer) in a producer
/// cycle) and keep it for many records; it is `Send`, not `Sync`.
///
/// Three ways to add, which mix freely:
///
/// - [`add`](Writer::add) adds a value of a Rust type that implements
///   [`HollowType`] (with `#[derive(Hollow)]`, see [`crate::model`]) and
///   every record it references, depth first, and returns its ordinal:
///   Java's object mapper.
/// - [`object`](Writer::object) starts a record of an object type, whose
///   fields are set by position and which [`ObjectRecord::add`] adds: the
///   low-level way, for data models known only at run time (Java's
///   `HollowObjectWriteRecord`).
/// - [`add_list`](Writer::add_list), [`add_set`](Writer::add_set) and
///   [`add_map`](Writer::add_map) add collection records from the ordinals
///   of their elements (Java's `HollowList/Set/MapWriteRecord`).
///
/// Every add returns the ordinal of the record, by which other records
/// refer to it; referenced records are therefore added first. Ordinals are
/// not checked to hold a record of the referenced type: a reference to an
/// ordinal that holds none reads as a reference to nothing.
pub struct Writer<'a> {
    inner: WriterInner<'a>,
}

/// The sink (a write state's type states, or the flat record a mutation
/// builds), the encoding buffers per nesting depth, the scratch ordinal
/// buffers, and the cache of resolved mappings by `TypeId`. Designed by the
/// implementation.
struct WriterInner<'a> {
    sink: std::marker::PhantomData<&'a ()>,
}

impl<'a> Writer<'a> {
    /// Adds `value` and every record it references, depth first, and
    /// returns its ordinal (Java's `HollowObjectMapper.add`,
    /// `WriteState.add`).
    ///
    /// The first add of a Rust type through a write state describes its
    /// mapping and registers the types it maps to, with their pinned shard
    /// counts (Java creates type states on first use too); later adds use
    /// what the writer cached, without a lock or a lookup by name. Sets and
    /// maps are added in a deterministic order (see [`crate::model`]), so
    /// that the same values give the same blobs.
    ///
    /// # Errors
    ///
    /// - [`Error::Mapping`] when `T`'s mapping is not valid, and
    ///   [`Error::SchemaConflict`] or [`Error::ShardCount`] when it conflicts
    ///   with the registered types (checked on first use);
    /// - [`Error::Value`] for a value the mapping refuses, such as
    ///   `i32::MIN` in an `i32` field (see [`crate::model`]);
    /// - [`Error::TooManyRecords`], [`Error::CycleWritten`].
    ///
    /// Records added before the failure stay added.
    pub fn add<T: HollowType>(&mut self, value: &T) -> Result<Ordinal, Error> {
        todo!()
    }

    /// Starts a record of the object type `ty`, with every field null. Set
    /// its fields by position (the positions of
    /// [`ObjectType::schema`]'s fields, looked up once with
    /// [`ObjectType::field_index`]) and add it with [`ObjectRecord::add`],
    /// which clears it for the next record; dropping it discards what was
    /// set since the last add.
    ///
    /// While the record is open, [`ObjectRecord::writer`] adds the records
    /// it refers to, through this writer.
    pub fn object<'w>(&'w mut self, ty: &'w ObjectType) -> ObjectRecord<'w, 'a> {
        todo!()
    }

    /// Adds a list record with the given element ordinals, in order (Java's
    /// `HollowListWriteRecord`), and returns its ordinal. An empty list is a
    /// record.
    ///
    /// # Errors
    ///
    /// [`Error::ForeignHandle`] for a handle of another state,
    /// [`Error::OrdinalOutOfRange`], [`Error::TooManyRecords`],
    /// [`Error::CycleWritten`].
    pub fn add_list(&mut self, ty: &ListType, elements: &[Ordinal]) -> Result<Ordinal, Error> {
        todo!()
    }

    /// Adds a set record with the given element ordinals (Java's
    /// `HollowSetWriteRecord`), and returns its ordinal. Order does not
    /// matter and an ordinal given twice is stored once: two sets of the
    /// same elements are the same record. Elements are placed in the hash
    /// table by the set type's hash key, read from the element records of
    /// this cycle, as Java places them.
    ///
    /// # Errors
    ///
    /// As [`add_list`](Writer::add_list).
    pub fn add_set(&mut self, ty: &SetType, elements: &[Ordinal]) -> Result<Ordinal, Error> {
        todo!()
    }

    /// Adds a map record with the given `(key, value)` ordinals (Java's
    /// `HollowMapWriteRecord`), and returns its ordinal. Order does not
    /// matter; give each key once (Java stores a key given twice twice).
    /// Keys are placed by the map type's hash key, as for
    /// [`add_set`](Writer::add_set).
    ///
    /// # Errors
    ///
    /// As [`add_list`](Writer::add_list).
    pub fn add_map(
        &mut self,
        ty: &MapType,
        entries: &[(Ordinal, Ordinal)],
    ) -> Result<Ordinal, Error> {
        todo!()
    }
}

impl fmt::Debug for Writer<'_> {
    /// The state it adds to (or the mutation it builds) and the depth of
    /// open records.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// One record of an object type being built: Java's
/// `HollowObjectWriteRecord`, set by field position.
///
/// Fields start null; each setter sets one, by its position in the type's
/// schema, and returns the record so that setters chain. A setter given a
/// position the schema does not have, or a value of another type than the
/// field's, records an error that [`add`](ObjectRecord::add) returns (the
/// setters after it do nothing), so that building a record needs one `?`:
///
/// ```no_run
/// # use hollow_native::write::{ObjectType, Writer};
/// # fn f(writer: &mut Writer<'_>, movie: &ObjectType) -> Result<(), hollow_native::write::Error> {
/// let id = movie.field_index("id").unwrap();
/// let title = movie.field_index("title").unwrap();
/// let ordinal = writer.object(movie).set_long(id, 6).set_str(title, "Inception").add()?;
/// # Ok(()) }
/// ```
///
/// # Null sentinels
///
/// Hollow stores null as reserved bit patterns, as Java does, and Java's
/// `HollowObjectWriteRecord` reads two values as null: these setters follow
/// it, so that a record built from the same values is the same record in
/// both.
///
/// - [`set_int`](ObjectRecord::set_int) with `i32::MIN` and
///   [`set_long`](ObjectRecord::set_long) with `i64::MIN` set the field to
///   null: those values cannot be stored.
/// - [`set_float`](ObjectRecord::set_float) and
///   [`set_double`](ObjectRecord::set_double) store NaN as Java's canonical
///   NaN (`Float.floatToIntBits`), which is a value; null has a bit pattern
///   of its own that no value produces.
///
/// The object mapper ([`Writer::add`]) refuses `i32::MIN` and `i64::MIN`
/// instead of storing null, since a Rust value that is not an `Option`
/// cannot read back as null.
pub struct ObjectRecord<'w, 'a> {
    writer: &'w mut Writer<'a>,
    ty: &'w ObjectType,
}

impl<'w, 'a> ObjectRecord<'w, 'a> {
    /// Sets an `int` field; `i32::MIN` sets it to null (see above).
    pub fn set_int(&mut self, field: usize, value: i32) -> &mut Self {
        todo!()
    }

    /// Sets a `long` field; `i64::MIN` sets it to null (see above).
    pub fn set_long(&mut self, field: usize, value: i64) -> &mut Self {
        todo!()
    }

    /// Sets a `float` field. NaN is stored as Java's canonical NaN.
    pub fn set_float(&mut self, field: usize, value: f32) -> &mut Self {
        todo!()
    }

    /// Sets a `double` field. NaN is stored as Java's canonical NaN.
    pub fn set_double(&mut self, field: usize, value: f64) -> &mut Self {
        todo!()
    }

    /// Sets a `boolean` field.
    pub fn set_bool(&mut self, field: usize, value: bool) -> &mut Self {
        todo!()
    }

    /// Sets a `string` field, stored as Java stores it (one UTF-16 code unit
    /// per character of Java's string).
    pub fn set_str(&mut self, field: usize, value: &str) -> &mut Self {
        todo!()
    }

    /// Sets a `bytes` field.
    pub fn set_bytes(&mut self, field: usize, value: &[u8]) -> &mut Self {
        todo!()
    }

    /// Sets a reference field to the ordinal of a record of the referenced
    /// type, added before (Java's `setReference`).
    pub fn set_ref(&mut self, field: usize, ordinal: Ordinal) -> &mut Self {
        todo!()
    }

    /// Sets a field of any type back to null.
    pub fn set_null(&mut self, field: usize) -> &mut Self {
        todo!()
    }

    /// The writer, to add the records this one refers to while it is open:
    /// records started through it are built in buffers of their own, so the
    /// fields set so far stay.
    ///
    /// ```no_run
    /// # use hollow_native::write::{ObjectType, Writer};
    /// # fn f(writer: &mut Writer<'_>, movie: &ObjectType, actor: &ObjectType) -> Result<(), hollow_native::write::Error> {
    /// let mut record = writer.object(movie);
    /// record.set_long(0, 6);
    /// let lead = record.writer().object(actor).set_long(0, 102).add()?;
    /// record.set_ref(2, lead);
    /// record.add()?;
    /// # Ok(()) }
    /// ```
    pub fn writer(&mut self) -> &mut Writer<'a> {
        self.writer
    }

    /// The type of the record.
    pub fn object_type(&self) -> &ObjectType {
        self.ty
    }

    /// Adds the record and returns its ordinal: the ordinal of the
    /// identical record if this cycle already holds one, the ordinal it had
    /// in the previous cycle if it held one, and a free ordinal otherwise.
    ///
    /// The record is then cleared, every field null and the recorded error
    /// forgotten, whether the add succeeded or not, so that one record
    /// builds many without allocating:
    ///
    /// ```no_run
    /// # use hollow_native::write::{ObjectType, Writer};
    /// # fn f(writer: &mut Writer<'_>, actor: &ObjectType, actors: &[(i64, &str)]) -> Result<(), hollow_native::write::Error> {
    /// let mut record = writer.object(actor);
    /// for &(id, name) in actors {
    ///     record.set_long(0, id).set_str(1, name).add()?;
    /// }
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// The first error a setter recorded ([`Error::NoSuchField`],
    /// [`Error::WrongFieldType`], [`Error::OrdinalOutOfRange`]), then
    /// [`Error::ForeignHandle`], [`Error::TooManyRecords`] and
    /// [`Error::CycleWritten`].
    pub fn add(&mut self) -> Result<Ordinal, Error> {
        todo!()
    }
}

impl fmt::Debug for ObjectRecord<'_, '_> {
    /// The type and the fields set.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// A registered object type of one write state, resolved once
/// ([`WriteState::object_type`](super::WriteState::object_type)): what a
/// [`Writer`] adds records of by field position.
///
/// It is cheap to clone, `Send + Sync`, and valid for the write state it
/// came from (and the mutations of that state); a writer of another state
/// refuses it with [`Error::ForeignHandle`].
#[derive(Clone)]
pub struct ObjectType {
    inner: Arc<TypeHandle>,
}

/// The type state, its schema and its field layout. Designed by the
/// implementation.
struct TypeHandle {}

impl ObjectType {
    /// The type's name.
    pub fn name(&self) -> &str {
        todo!()
    }

    /// The type's schema: its fields, at the positions the setters of
    /// [`ObjectRecord`] take.
    pub fn schema(&self) -> &ObjectSchema {
        todo!()
    }

    /// The position of the field named `name`, or `None`. Look positions up
    /// once, not per record.
    pub fn field_index(&self, name: &str) -> Option<usize> {
        todo!()
    }
}

impl fmt::Debug for ObjectType {
    /// The schema.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// A registered list type of one write state
/// ([`WriteState::list_type`](super::WriteState::list_type)), as
/// [`ObjectType`] is for objects.
#[derive(Clone)]
pub struct ListType {
    inner: Arc<TypeHandle>,
}

impl ListType {
    /// The type's name.
    pub fn name(&self) -> &str {
        todo!()
    }

    /// The type's schema.
    pub fn schema(&self) -> &ListSchema {
        todo!()
    }
}

impl fmt::Debug for ListType {
    /// The schema.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// A registered set type of one write state
/// ([`WriteState::set_type`](super::WriteState::set_type)), as
/// [`ObjectType`] is for objects.
#[derive(Clone)]
pub struct SetType {
    inner: Arc<TypeHandle>,
}

impl SetType {
    /// The type's name.
    pub fn name(&self) -> &str {
        todo!()
    }

    /// The type's schema.
    pub fn schema(&self) -> &SetSchema {
        todo!()
    }
}

impl fmt::Debug for SetType {
    /// The schema.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// A registered map type of one write state
/// ([`WriteState::map_type`](super::WriteState::map_type)), as
/// [`ObjectType`] is for objects.
#[derive(Clone)]
pub struct MapType {
    inner: Arc<TypeHandle>,
}

impl MapType {
    /// The type's name.
    pub fn name(&self) -> &str {
        todo!()
    }

    /// The type's schema.
    pub fn schema(&self) -> &MapSchema {
        todo!()
    }
}

impl fmt::Debug for MapType {
    /// The schema.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}
