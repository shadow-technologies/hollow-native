// SPDX-License-Identifier: Apache-2.0

//! Writers, the records they build, and the type handles they build them
//! for.

use std::any::TypeId;
use std::fmt;
use std::sync::Arc;

use super::flat::{FlatBuilder, FlatRecord};
use super::mapped::WritePlan;
use super::ordinal_map::{Full, MAX_ORDINAL};
use super::record::{self, Kind};
use super::state::StateInner;
use super::types::TypeInfo;
use super::{Error, Ordinal};
use crate::model::{AddContext, HollowType};
use crate::schema::{ListSchema, MapSchema, ObjectSchema, Schema, SetSchema};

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
///   fields are set by position and which [`RecordBuilder::add`] adds: the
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

/// Where a writer's records go.
enum Target<'a> {
    /// Into the write state.
    State(&'a StateInner),
    /// Into a flat record, for a mutation of the state of id `state_id`,
    /// with the object mapper's plans that state had built when the
    /// mutations were created.
    Flat(FlatBuilder, &'a [(TypeId, Arc<WritePlan>)]),
}

/// The state records go to, the encoding buffers per nesting depth of open
/// object records, and the scratch buffers of collections.
struct WriterInner<'a> {
    target: Target<'a>,
    /// The identity of the state the writer's handles must be of.
    state_id: u64,
    /// Whether the state accepts records: no blob of the cycle was written.
    /// Writing takes `&mut WriteState`, so it cannot change while a writer
    /// borrows the state.
    accepting: bool,
    /// The field values of the open object records, one level per nesting
    /// depth.
    levels: Vec<Level>,
    /// The level the next object record started takes. Only the records of
    /// one chain can be open at once (each borrows the writer through the
    /// one before it), so it is the level below the innermost record that
    /// handed out the writer: [`RecordBuilder::writer`] sets it to its own
    /// level plus one, [`RecordBuilder::add`] back to its own level. A
    /// record dropped without being added leaves it where it was, which
    /// costs at most a level that is not reused.
    depth: usize,
    /// A serialized record.
    record: Vec<u8>,
    elements: Vec<u32>,
    entries: Vec<(u32, u32)>,
    /// The object mapper's plans this writer used, by Rust type: a few, so
    /// a scan finds one faster than a hash would.
    plans: Vec<(TypeId, Arc<WritePlan>)>,
    /// The element ordinals of the collections the object mapper is adding,
    /// as a stack: each collection pushes its elements' ordinals above those
    /// of the collections it is nested in, and pops them when it is added.
    stack: Vec<Ordinal>,
    /// The same for the entries of maps.
    entry_stack: Vec<(Ordinal, Ordinal)>,
    /// Buffers the object mapper sorts unordered collections in, emptied,
    /// one per nesting depth in use, reused so that adds allocate nothing
    /// once they have grown.
    sort_buffers: Vec<Vec<usize>>,
    pair_buffers: Vec<Vec<(usize, usize)>>,
}

/// The fields of one open object record: each set field's encoded value is
/// a span of `buf`.
#[derive(Default)]
struct Level {
    buf: Vec<u8>,
    spans: Vec<Span>,
    error: Option<Error>,
}

/// Where a field's value is in its level's buffer; [`NULL_SPAN`] when null.
#[derive(Clone, Copy)]
struct Span {
    start: u32,
    end: u32,
}

impl Span {
    /// The span of the bytes `start..end` of a record being built, or
    /// `None` past 4 GiB.
    fn new(start: usize, end: usize) -> Option<Span> {
        Some(Span {
            start: u32::try_from(start).ok()?,
            end: u32::try_from(end).ok()?,
        })
    }
}

const NULL_SPAN: Span = Span {
    start: u32::MAX,
    end: 0,
};

impl Level {
    /// Clears the level for a record of `fields` fields.
    fn reset(&mut self, fields: usize) {
        self.buf.clear();
        self.spans.clear();
        self.spans.resize(fields, NULL_SPAN);
        self.error = None;
    }

    /// Appends the serialized record of these field values to `out`.
    fn serialize(&self, kinds: &[Kind], out: &mut Vec<u8>) {
        out.clear();
        for (&kind, span) in kinds.iter().zip(&self.spans) {
            if span.start == u32::MAX {
                record::push_null(out, kind);
                continue;
            }
            let value = &self.buf[span.start as usize..span.end as usize];
            if kind.is_var() {
                record::push_var(out, value.len() as u64);
            }
            out.extend_from_slice(value);
        }
    }
}

impl<'a> Writer<'a> {
    pub(super) fn new(state: &'a StateInner) -> Writer<'a> {
        Writer::with_target(Target::State(state), state.id, !state.closed)
    }

    fn with_target(target: Target<'a>, state_id: u64, accepting: bool) -> Writer<'a> {
        Writer {
            inner: WriterInner {
                target,
                state_id,
                accepting,
                levels: Vec::new(),
                depth: 0,
                record: Vec::new(),
                elements: Vec::new(),
                entries: Vec::new(),
                plans: Vec::new(),
                stack: Vec::new(),
                entry_stack: Vec::new(),
                sort_buffers: Vec::new(),
                pair_buffers: Vec::new(),
            },
        }
    }
}

impl<'a> Writer<'a> {
    /// A writer that builds a flat record for a mutation of the state of id
    /// `state_id`, rather than adding to a state; `plans` are the object
    /// mapper's plans of that state, which [`Writer::add`] uses.
    pub(super) fn for_mutation(state_id: u64, plans: &'a [(TypeId, Arc<WritePlan>)]) -> Writer<'a> {
        Writer::with_target(Target::Flat(FlatBuilder::default(), plans), state_id, true)
    }

    /// The flat record a writer [for a mutation](Writer::for_mutation)
    /// built, whose changed record is at `top`.
    pub(super) fn into_flat(self, top: Ordinal) -> Result<FlatRecord, Error> {
        match self.inner.target {
            Target::Flat(builder, _) => builder.finish(top),
            Target::State(_) => Err(Error::ForeignHandle),
        }
    }
}

impl Writer<'_> {
    /// The number of levels of record buffers, for tests.
    #[cfg(test)]
    pub(super) fn levels(&self) -> usize {
        self.inner.levels.len()
    }
}

impl WriterInner<'_> {
    /// Checks that a type handle is of this state and the state accepts
    /// records.
    fn check(&self, info: &TypeInfo) -> Result<(), Error> {
        if info.state_id != self.state_id {
            return Err(Error::ForeignHandle);
        }
        if !self.accepting {
            return Err(Error::CycleWritten);
        }
        Ok(())
    }

    /// Adds the serialized record in `self.record` to the type of `info`.
    fn add_record(&mut self, info: &Arc<TypeInfo>) -> Result<Ordinal, Error> {
        let state = match &mut self.target {
            Target::State(state) => *state,
            Target::Flat(flat, _) => return flat.add(info, &self.record),
        };
        let Some(ts) = state.types.get(info.index) else {
            return Err(Error::ForeignHandle);
        };
        match ts.map.assign(&self.record, &ts.current) {
            Ok((ordinal, _)) => Ok(ordinal),
            Err(Full) => Err(Error::TooManyRecords {
                type_name: info.name().to_owned(),
            }),
        }
    }

    fn check_ordinals(
        info: &TypeInfo,
        ordinals: impl IntoIterator<Item = Ordinal>,
    ) -> Result<(), Error> {
        match ordinals.into_iter().find(|&o| o > MAX_ORDINAL) {
            Some(ordinal) => Err(Error::OrdinalOutOfRange {
                type_name: info.name().to_owned(),
                ordinal,
            }),
            None => Ok(()),
        }
    }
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
    /// `T` is mapped as [`Model::new`](crate::model::Model::new) maps it,
    /// with its default name and options: a root a reader describes with
    /// [`Model::with_options`](crate::model::Model::with_options) (a
    /// `Vec<Actor>` named `CastList`) is written by making it a field of a
    /// struct, whose field options name it, or through the low-level
    /// writer ([`add_list`](Writer::add_list), ...).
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
        let id = TypeId::of::<T>();
        // The plan is moved out while the value is added, so that the add
        // borrows the writer mutably and the plan without a reference
        // count, which threads adding the same type would contend on.
        let plan = match self.inner.plans.iter().position(|(t, _)| *t == id) {
            Some(i) => self.inner.plans.swap_remove(i).1,
            None => match &self.inner.target {
                Target::State(state) => state.mapped_plan::<T>()?,
                // A mutation changes the previous state, whose types exist
                // already: it cannot register one.
                Target::Flat(_, plans) => plans
                    .iter()
                    .find(|(t, _)| *t == id)
                    .map(|(_, plan)| Arc::clone(plan))
                    .ok_or_else(|| Error::UnknownType {
                        type_name: T::type_name().into_owned(),
                    })?,
            },
        };
        let result = value.add(&mut AddContext::new(self, &plan, plan.root));
        self.inner.plans.push((id, plan));
        result
    }

    /// Starts a record of the object type `ty`, with every field null. Set
    /// its fields by position (the positions of
    /// [`ObjectType::schema`]'s fields, looked up once with
    /// [`ObjectType::field_index`]) and add it with [`RecordBuilder::add`],
    /// which clears it for the next record; dropping it discards what was
    /// set since the last add.
    ///
    /// While the record is open, [`RecordBuilder::writer`] adds the records
    /// it refers to, through this writer.
    pub fn object<'w>(&'w mut self, ty: &'w ObjectType) -> RecordBuilder<'w, 'a> {
        let level = self.inner.depth;
        if self.inner.levels.len() <= level {
            self.inner.levels.resize_with(level + 1, Level::default);
        }
        self.inner.levels[level].reset(ty.inner.kinds.len());
        RecordBuilder {
            writer: self,
            ty,
            level,
        }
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
        let w = &mut self.inner;
        w.check(&ty.inner)?;
        WriterInner::check_ordinals(&ty.inner, elements.iter().copied())?;
        w.record.clear();
        record::push_list(&mut w.record, elements);
        w.add_record(&ty.inner)
    }

    /// Adds a set record with the given element ordinals (Java's
    /// `HollowSetWriteRecord`), and returns its ordinal. Order does not
    /// matter: two sets of the same elements are the same record. An
    /// ordinal given twice is stored twice, as Java's set record stores it
    /// (and a consumer then finds it twice); give each element once.
    /// Elements are placed in the hash table by the set type's hash key,
    /// read from the element records when the blob is written, as Java
    /// places them.
    ///
    /// # Errors
    ///
    /// As [`add_list`](Writer::add_list).
    pub fn add_set(&mut self, ty: &SetType, elements: &[Ordinal]) -> Result<Ordinal, Error> {
        let w = &mut self.inner;
        w.check(&ty.inner)?;
        WriterInner::check_ordinals(&ty.inner, elements.iter().copied())?;
        w.elements.clear();
        w.elements.extend_from_slice(elements);
        w.record.clear();
        record::push_set(&mut w.record, &mut w.elements);
        w.add_record(&ty.inner)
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
        let w = &mut self.inner;
        w.check(&ty.inner)?;
        WriterInner::check_ordinals(&ty.inner, entries.iter().flat_map(|&(k, v)| [k, v]))?;
        w.entries.clear();
        w.entries.extend_from_slice(entries);
        w.record.clear();
        record::push_map(&mut w.record, &mut w.entries);
        w.add_record(&ty.inner)
    }
}

/// The object mapper's access to a writer ([`crate::model`]'s
/// `AddContext` and the writers it hands out): object records built in the
/// writer's levels as [`RecordBuilder`] builds them, by a level index rather
/// than a borrow, with each value's kind checked against the field's; and
/// collections added from the writer's stacks of element ordinals.
impl Writer<'_> {
    /// Whether the state accepts records.
    pub(crate) fn mapped_accepting(&self) -> bool {
        self.inner.accepting
    }

    /// Starts a record of `ty` at the current depth, every field null, and
    /// returns its level.
    pub(crate) fn mapped_begin(&mut self, ty: &ObjectType) -> usize {
        let level = self.inner.depth;
        if self.inner.levels.len() <= level {
            self.inner.levels.resize_with(level + 1, Level::default);
        }
        self.inner.levels[level].reset(ty.inner.kinds.len());
        level
    }

    /// Sets `field`, of kind `kind`, of the record of `ty` at `level` to
    /// the value `encode` appends; records an error for a field of another
    /// kind (a bug in a hand-written mapping), which
    /// [`mapped_finish`](Writer::mapped_finish) returns.
    #[inline]
    fn mapped_set(
        &mut self,
        ty: &ObjectType,
        level: usize,
        field: usize,
        kind: Kind,
        encode: impl FnOnce(&mut Vec<u8>),
    ) {
        let level = &mut self.inner.levels[level];
        if ty.inner.kinds.get(field) != Some(&kind) {
            if level.error.is_none() {
                level.error = Some(match ty.schema().fields().get(field) {
                    Some(f) => Error::WrongFieldType {
                        type_name: ty.name().to_owned(),
                        field: f.name().to_owned(),
                        given: kind.name(),
                        found: f.field_type().clone(),
                    },
                    None => Error::NoSuchField {
                        type_name: ty.name().to_owned(),
                        position: field,
                    },
                });
            }
            return;
        }
        let start = level.buf.len();
        encode(&mut level.buf);
        match Span::new(start, level.buf.len()) {
            Some(span) => level.spans[field] = span,
            None => {
                level.error = Some(Error::RecordTooLarge {
                    type_name: ty.name().to_owned(),
                });
            }
        }
    }

    /// Sets an `int` field; the caller refused `i32::MIN`.
    pub(crate) fn mapped_int(&mut self, ty: &ObjectType, level: usize, field: usize, v: i32) {
        self.mapped_set(ty, level, field, Kind::Int, |b| {
            record::push_var(b, u64::from(record::zigzag_encode_int(v)));
        });
    }

    /// Sets a `long` field; the caller refused `i64::MIN`.
    pub(crate) fn mapped_long(&mut self, ty: &ObjectType, level: usize, field: usize, v: i64) {
        self.mapped_set(ty, level, field, Kind::Long, |b| {
            record::push_var(b, record::zigzag_encode_long(v));
        });
    }

    /// Sets a `float` field, NaN as Java's canonical NaN.
    pub(crate) fn mapped_float(&mut self, ty: &ObjectType, level: usize, field: usize, v: f32) {
        self.mapped_set(ty, level, field, Kind::Float, |b| {
            b.extend_from_slice(&record::float_bits(v).to_be_bytes());
        });
    }

    /// Sets a `double` field, NaN as Java's canonical NaN.
    pub(crate) fn mapped_double(&mut self, ty: &ObjectType, level: usize, field: usize, v: f64) {
        self.mapped_set(ty, level, field, Kind::Double, |b| {
            b.extend_from_slice(&record::double_bits(v).to_be_bytes());
        });
    }

    /// Sets a `boolean` field.
    pub(crate) fn mapped_bool(&mut self, ty: &ObjectType, level: usize, field: usize, v: bool) {
        self.mapped_set(ty, level, field, Kind::Boolean, |b| b.push(u8::from(v)));
    }

    /// Sets a `string` field.
    pub(crate) fn mapped_str(&mut self, ty: &ObjectType, level: usize, field: usize, v: &str) {
        self.mapped_set(ty, level, field, Kind::String, |b| {
            record::push_string(b, v);
        });
    }

    /// Sets a `bytes` field.
    pub(crate) fn mapped_bytes(&mut self, ty: &ObjectType, level: usize, field: usize, v: &[u8]) {
        self.mapped_set(ty, level, field, Kind::Bytes, |b| b.extend_from_slice(v));
    }

    /// Sets a reference field to the ordinal of a record added before.
    pub(crate) fn mapped_ref(&mut self, ty: &ObjectType, level: usize, field: usize, v: Ordinal) {
        self.mapped_set(ty, level, field, Kind::Reference, |b| {
            record::push_var(b, u64::from(v));
        });
    }

    /// Sets a field back to null.
    pub(crate) fn mapped_null(&mut self, level: usize, field: usize) {
        if let Some(span) = self.inner.levels[level].spans.get_mut(field) {
            *span = NULL_SPAN;
        }
    }

    /// Starts adding the records the record at `level` refers to, in the
    /// levels below it.
    pub(crate) fn mapped_nest(&mut self, level: usize) {
        self.inner.depth = level + 1;
    }

    /// Ends adding the records the record at `level` refers to.
    pub(crate) fn mapped_unnest(&mut self, level: usize) {
        self.inner.depth = level;
    }

    /// Adds the record of `ty` built at `level` and returns its ordinal; the
    /// level is cleared whether the add succeeds or not.
    pub(crate) fn mapped_finish(
        &mut self,
        ty: &ObjectType,
        level: usize,
    ) -> Result<Ordinal, Error> {
        let info = &ty.inner;
        let w = &mut self.inner;
        w.depth = level;
        let check = w.check(info);
        let lv = &mut w.levels[level];
        let result = match lv.error.take() {
            Some(err) => Err(err),
            None => check.map(|()| lv.serialize(&info.kinds, &mut w.record)),
        };
        lv.reset(info.kinds.len());
        result?;
        w.add_record(info)
    }

    /// The stack of element ordinals: a collection notes its length, pushes
    /// its elements' ordinals, and adds itself from there.
    pub(crate) fn mapped_stack(&mut self) -> &mut Vec<Ordinal> {
        &mut self.inner.stack
    }

    /// The stack of map entries, as [`mapped_stack`](Writer::mapped_stack).
    pub(crate) fn mapped_entry_stack(&mut self) -> &mut Vec<(Ordinal, Ordinal)> {
        &mut self.inner.entry_stack
    }

    /// Adds the list of the ordinals above `start` on the stack, in order,
    /// and pops them.
    pub(crate) fn mapped_list(&mut self, ty: &ListType, start: usize) -> Result<Ordinal, Error> {
        let w = &mut self.inner;
        let result = w.check(&ty.inner).map(|()| {
            w.record.clear();
            record::push_list(&mut w.record, &w.stack[start..]);
        });
        w.stack.truncate(start);
        result?;
        w.add_record(&ty.inner)
    }

    /// Adds the set of the ordinals above `start` on the stack, each once,
    /// and pops them.
    pub(crate) fn mapped_set_record(
        &mut self,
        ty: &SetType,
        start: usize,
    ) -> Result<Ordinal, Error> {
        let w = &mut self.inner;
        let result = w.check(&ty.inner).map(|()| {
            let elements = &mut w.stack[start..];
            elements.sort_unstable();
            let mut unique = 0;
            for i in 0..elements.len() {
                if i == 0 || elements[i] != elements[unique - 1] {
                    elements[unique] = elements[i];
                    unique += 1;
                }
            }
            w.record.clear();
            record::push_set(&mut w.record, &mut elements[..unique]);
        });
        w.stack.truncate(start);
        result?;
        w.add_record(&ty.inner)
    }

    /// Adds the map of the entries above `start` on the entry stack, and
    /// pops them.
    pub(crate) fn mapped_map(&mut self, ty: &MapType, start: usize) -> Result<Ordinal, Error> {
        let w = &mut self.inner;
        let result = w.check(&ty.inner).map(|()| {
            w.record.clear();
            record::push_map(&mut w.record, &mut w.entry_stack[start..]);
        });
        w.entry_stack.truncate(start);
        result?;
        w.add_record(&ty.inner)
    }

    /// An empty buffer to sort the elements of a set in.
    pub(crate) fn mapped_sort_buffer(&mut self) -> Vec<usize> {
        self.inner.sort_buffers.pop().unwrap_or_default()
    }

    /// Gives back a buffer of [`mapped_sort_buffer`](Writer::mapped_sort_buffer).
    pub(crate) fn mapped_return_sort_buffer(&mut self, mut buffer: Vec<usize>) {
        buffer.clear();
        self.inner.sort_buffers.push(buffer);
    }

    /// An empty buffer to sort the entries of a map in.
    pub(crate) fn mapped_pair_buffer(&mut self) -> Vec<(usize, usize)> {
        self.inner.pair_buffers.pop().unwrap_or_default()
    }

    /// Gives back a buffer of [`mapped_pair_buffer`](Writer::mapped_pair_buffer).
    pub(crate) fn mapped_return_pair_buffer(&mut self, mut buffer: Vec<(usize, usize)>) {
        buffer.clear();
        self.inner.pair_buffers.push(buffer);
    }
}

impl fmt::Debug for Writer<'_> {
    /// The state it adds to (or the mutation it builds) and the depth of
    /// open records.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Writer")
            .field("state", &self.inner.state_id)
            .field("mutation", &matches!(self.inner.target, Target::Flat(..)))
            .field("accepting", &self.inner.accepting)
            .field("depth", &self.inner.depth)
            .finish()
    }
}

/// One record of an object type being built: Java's
/// `HollowObjectWriteRecord`, set by field position.
///
/// Fields start null; each setter sets one, by its position in the type's
/// schema, and returns the record so that setters chain. A setter given a
/// position the schema does not have, or a value of another type than the
/// field's, records an error that [`add`](RecordBuilder::add) returns (the
/// setters after it do nothing), so that building a record needs one `?`:
///
/// ```
/// # use hollow_native::{schema, write::WriteState};
/// # let state = WriteState::new();
/// # for s in schema::parse_all("Movie { long id; string title; Actor lead; } Actor { long id; string name; }")? { state.add_type(s)?; }
/// # let (movie, actor) = (state.object_type("Movie")?, state.object_type("Actor")?);
/// # let (movie, actor) = (&movie, &actor);
/// # let mut writer = state.writer();
/// # let writer = &mut writer;
/// let id = movie.field_index("id").unwrap();
/// let title = movie.field_index("title").unwrap();
/// let ordinal = writer.object(movie).set_long(id, 6).set_str(title, "Inception").add()?;
/// assert_eq!(ordinal, 0);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Null sentinels
///
/// Hollow stores null as reserved bit patterns, as Java does, and Java's
/// `HollowObjectWriteRecord` reads two values as null: these setters follow
/// it, so that a record built from the same values is the same record in
/// both.
///
/// - [`set_int`](RecordBuilder::set_int) with `i32::MIN` and
///   [`set_long`](RecordBuilder::set_long) with `i64::MIN` set the field to
///   null: those values cannot be stored.
/// - [`set_float`](RecordBuilder::set_float) and
///   [`set_double`](RecordBuilder::set_double) store NaN as Java's canonical
///   NaN (`Float.floatToIntBits`), which is a value; null has a bit pattern
///   of its own that no value produces.
///
/// The object mapper ([`Writer::add`]) refuses `i32::MIN` and `i64::MIN`
/// instead of storing null, since a Rust value that is not an `Option`
/// cannot read back as null.
pub struct RecordBuilder<'w, 'a> {
    writer: &'w mut Writer<'a>,
    ty: &'w ObjectType,
    /// The writer's level holding this record's fields.
    level: usize,
}

impl<'w, 'a> RecordBuilder<'w, 'a> {
    /// The level of the record, if no error was recorded and `field` is a
    /// field of kind `kind` (`None` for any kind); records the error
    /// otherwise.
    fn slot(&mut self, field: usize, kind: Option<Kind>) -> Option<&mut Level> {
        let info = &self.ty.inner;
        let level = &mut self.writer.inner.levels[self.level];
        if level.error.is_some() {
            return None;
        }
        let error = match info.kinds.get(field) {
            None => Error::NoSuchField {
                type_name: info.name().to_owned(),
                position: field,
            },
            Some(&found) if kind.is_some_and(|k| k != found) => Error::WrongFieldType {
                type_name: info.name().to_owned(),
                field: self.ty.schema().fields()[field].name().to_owned(),
                given: kind.map_or("null", Kind::name),
                found: self.ty.schema().fields()[field].field_type().clone(),
            },
            Some(_) => return Some(level),
        };
        level.error = Some(error);
        None
    }

    /// Sets `field`, of kind `kind`, to the value `encode` appends.
    #[inline]
    fn set(&mut self, field: usize, kind: Kind, encode: impl FnOnce(&mut Vec<u8>)) -> &mut Self {
        let ty = self.ty;
        if let Some(level) = self.slot(field, Some(kind)) {
            let start = level.buf.len();
            encode(&mut level.buf);
            match Span::new(start, level.buf.len()) {
                Some(span) => level.spans[field] = span,
                None => {
                    level.error = Some(Error::RecordTooLarge {
                        type_name: ty.name().to_owned(),
                    });
                }
            }
        }
        self
    }

    /// Sets an `int` field; `i32::MIN` sets it to null (see above).
    pub fn set_int(&mut self, field: usize, value: i32) -> &mut Self {
        if value == i32::MIN {
            return self.set_null_of(field, Kind::Int);
        }
        self.set(field, Kind::Int, |b| {
            record::push_var(b, u64::from(record::zigzag_encode_int(value)));
        })
    }

    /// Sets a `long` field; `i64::MIN` sets it to null (see above).
    pub fn set_long(&mut self, field: usize, value: i64) -> &mut Self {
        if value == i64::MIN {
            return self.set_null_of(field, Kind::Long);
        }
        self.set(field, Kind::Long, |b| {
            record::push_var(b, record::zigzag_encode_long(value));
        })
    }

    /// Sets a `float` field. NaN is stored as Java's canonical NaN.
    pub fn set_float(&mut self, field: usize, value: f32) -> &mut Self {
        self.set(field, Kind::Float, |b| {
            b.extend_from_slice(&record::float_bits(value).to_be_bytes());
        })
    }

    /// Sets a `double` field. NaN is stored as Java's canonical NaN.
    pub fn set_double(&mut self, field: usize, value: f64) -> &mut Self {
        self.set(field, Kind::Double, |b| {
            b.extend_from_slice(&record::double_bits(value).to_be_bytes());
        })
    }

    /// Sets a `boolean` field.
    pub fn set_bool(&mut self, field: usize, value: bool) -> &mut Self {
        self.set(field, Kind::Boolean, |b| b.push(u8::from(value)))
    }

    /// Sets a `string` field, stored as Java stores it (one UTF-16 code unit
    /// per character of Java's string).
    pub fn set_str(&mut self, field: usize, value: &str) -> &mut Self {
        self.set(field, Kind::String, |b| record::push_string(b, value))
    }

    /// Sets a `bytes` field.
    pub fn set_bytes(&mut self, field: usize, value: &[u8]) -> &mut Self {
        self.set(field, Kind::Bytes, |b| b.extend_from_slice(value))
    }

    /// Sets a reference field to the ordinal of a record of the referenced
    /// type, added before (Java's `setReference`). An ordinal above
    /// Hollow's 2^29 - 1 records [`Error::OrdinalOutOfRange`].
    pub fn set_ref(&mut self, field: usize, ordinal: Ordinal) -> &mut Self {
        if ordinal > MAX_ORDINAL && self.slot(field, Some(Kind::Reference)).is_some() {
            let type_name = self.ty.name().to_owned();
            self.writer.inner.levels[self.level].error =
                Some(Error::OrdinalOutOfRange { type_name, ordinal });
            return self;
        }
        self.set(field, Kind::Reference, |b| {
            record::push_var(b, u64::from(ordinal))
        })
    }

    /// Sets a field of any type back to null.
    pub fn set_null(&mut self, field: usize) -> &mut Self {
        if let Some(level) = self.slot(field, None) {
            level.spans[field] = NULL_SPAN;
        }
        self
    }

    /// Sets a field of kind `kind` to null.
    fn set_null_of(&mut self, field: usize, kind: Kind) -> &mut Self {
        if let Some(level) = self.slot(field, Some(kind)) {
            level.spans[field] = NULL_SPAN;
        }
        self
    }

    /// The writer, to add the records this one refers to while it is open:
    /// records started through it are built in buffers of their own, so the
    /// fields set so far stay.
    ///
    /// ```
    /// # use hollow_native::{schema, write::WriteState};
    /// # let state = WriteState::new();
    /// # for s in schema::parse_all("Movie { long id; string title; Actor lead; } Actor { long id; string name; }")? { state.add_type(s)?; }
    /// # let (movie, actor) = (state.object_type("Movie")?, state.object_type("Actor")?);
    /// # let (movie, actor) = (&movie, &actor);
    /// # let mut writer = state.writer();
    /// # let writer = &mut writer;
    /// let mut record = writer.object(movie);
    /// record.set_long(0, 6);
    /// let lead = record.writer().object(actor).set_long(0, 102).add()?;
    /// record.set_ref(2, lead);
    /// record.add()?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn writer(&mut self) -> &mut Writer<'a> {
        self.writer.inner.depth = self.level + 1;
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
    /// ```
    /// # use hollow_native::{schema, write::WriteState};
    /// # let state = WriteState::new();
    /// # for s in schema::parse_all("Movie { long id; string title; Actor lead; } Actor { long id; string name; }")? { state.add_type(s)?; }
    /// # let (movie, actor) = (state.object_type("Movie")?, state.object_type("Actor")?);
    /// # let (movie, actor) = (&movie, &actor);
    /// # let mut writer = state.writer();
    /// # let writer = &mut writer;
    /// # let actors = [(1, "Keanu Reeves"), (2, "Laurence Fishburne")];
    /// let mut record = writer.object(actor);
    /// for &(id, name) in &actors {
    ///     record.set_long(0, id).set_str(1, name).add()?;
    /// }
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The first error a setter recorded ([`Error::NoSuchField`],
    /// [`Error::WrongFieldType`], [`Error::OrdinalOutOfRange`]), then
    /// [`Error::ForeignHandle`], [`Error::TooManyRecords`] and
    /// [`Error::CycleWritten`].
    pub fn add(&mut self) -> Result<Ordinal, Error> {
        let info = &self.ty.inner;
        let w = &mut self.writer.inner;
        w.depth = self.level;
        let check = w.check(info);
        let level = &mut w.levels[self.level];
        let result = match level.error.take() {
            Some(err) => Err(err),
            None => check.map(|()| level.serialize(&info.kinds, &mut w.record)),
        };
        level.reset(info.kinds.len());
        result?;
        w.add_record(info)
    }
}

impl fmt::Debug for RecordBuilder<'_, '_> {
    /// The type and the fields set.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let level = &self.writer.inner.levels[self.level];
        let set: Vec<&str> = self
            .ty
            .schema()
            .fields()
            .iter()
            .zip(&level.spans)
            .filter(|(_, span)| span.start != u32::MAX)
            .map(|(field, _)| field.name())
            .collect();
        f.debug_struct("RecordBuilder")
            .field("type", &self.ty.name())
            .field("set", &set)
            .field("error", &level.error)
            .finish()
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
    inner: Arc<TypeInfo>,
}

impl ObjectType {
    pub(super) fn new(inner: Arc<TypeInfo>) -> ObjectType {
        ObjectType { inner }
    }

    /// The type's name.
    pub fn name(&self) -> &str {
        self.inner.name()
    }

    /// The type's schema: its fields, at the positions the setters of
    /// [`RecordBuilder`] take.
    pub fn schema(&self) -> &ObjectSchema {
        match &self.inner.schema {
            Schema::Object(o) => o,
            _ => unreachable!("an object type handle holds an object schema"),
        }
    }

    /// The position of the field named `name`, or `None`. Look positions up
    /// once, not per record.
    pub fn field_index(&self, name: &str) -> Option<usize> {
        self.schema().fields().iter().position(|f| f.name() == name)
    }
}

impl fmt::Debug for ObjectType {
    /// The schema.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ObjectType").field(self.schema()).finish()
    }
}

/// A registered list type of one write state
/// ([`WriteState::list_type`](super::WriteState::list_type)), as
/// [`ObjectType`] is for objects.
#[derive(Clone)]
pub struct ListType {
    inner: Arc<TypeInfo>,
}

impl ListType {
    pub(super) fn new(inner: Arc<TypeInfo>) -> ListType {
        ListType { inner }
    }

    /// The type's name.
    pub fn name(&self) -> &str {
        self.inner.name()
    }

    /// The type's schema.
    pub fn schema(&self) -> &ListSchema {
        match &self.inner.schema {
            Schema::List(s) => s,
            _ => unreachable!("a list type handle holds a list schema"),
        }
    }
}

impl fmt::Debug for ListType {
    /// The schema.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ListType").field(self.schema()).finish()
    }
}

/// A registered set type of one write state
/// ([`WriteState::set_type`](super::WriteState::set_type)), as
/// [`ObjectType`] is for objects.
#[derive(Clone)]
pub struct SetType {
    inner: Arc<TypeInfo>,
}

impl SetType {
    pub(super) fn new(inner: Arc<TypeInfo>) -> SetType {
        SetType { inner }
    }

    /// The type's name.
    pub fn name(&self) -> &str {
        self.inner.name()
    }

    /// The type's schema.
    pub fn schema(&self) -> &SetSchema {
        match &self.inner.schema {
            Schema::Set(s) => s,
            _ => unreachable!("a set type handle holds a set schema"),
        }
    }
}

impl fmt::Debug for SetType {
    /// The schema.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SetType").field(self.schema()).finish()
    }
}

/// A registered map type of one write state
/// ([`WriteState::map_type`](super::WriteState::map_type)), as
/// [`ObjectType`] is for objects.
#[derive(Clone)]
pub struct MapType {
    inner: Arc<TypeInfo>,
}

impl MapType {
    pub(super) fn new(inner: Arc<TypeInfo>) -> MapType {
        MapType { inner }
    }

    /// The type's name.
    pub fn name(&self) -> &str {
        self.inner.name()
    }

    /// The type's schema.
    pub fn schema(&self) -> &MapSchema {
        match &self.inner.schema {
            Schema::Map(s) => s,
            _ => unreachable!("a map type handle holds a map schema"),
        }
    }
}

impl fmt::Debug for MapType {
    /// The schema.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("MapType").field(self.schema()).finish()
    }
}
