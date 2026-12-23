// SPDX-License-Identifier: Apache-2.0

//! The write state: types, records of this cycle and the previous one,
//! header tags, configuration and the cycle-level operations.

use std::any::TypeId;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::hash::{BuildHasher, Hasher};
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use super::blob::{self, BlobKind, TypeJob};
use super::compact;
use super::flat::{self, FlatRecord};
use super::hash_key::KeyHasher;
use super::mapped::WritePlan;
use super::mutations::{Change, ChangeKind, KeyEncoder};
use super::ordinal_map::{self, Full};
use super::plan::{Plan, TypeKind, shards_for};
use super::traverse::{self, Graph, ReadGraph, WriteGraph};
use super::types::{TypeInfo, TypeState, TypeTable};
use super::{Error, ListType, MapType, Mutations, ObjectType, Ordinal, SetType, Writer, restore};
use crate::blob::BlobHeader;
use crate::model::{HollowType, Model};
use crate::packed::bitset::BitSet;
use crate::read::ReadState;
use crate::schema::{Schema, SchemaKind};

/// The header tag of a state in which types were resharded (Java's
/// `HollowStateEngine.HEADER_TAG_TYPE_RESHARDING_INVOKED`): each such type
/// with its shard count before and after, `Movie:(2,4) Actor:(8,4)`.
pub(super) const TAG_TYPE_RESHARDING_INVOKED: &str = "hollow.type.resharding.invoked";

/// The data state a producer builds, cycle after cycle: Java's
/// `HollowWriteStateEngine` together with its `HollowBlobWriter`.
///
/// A write state holds the records of the state being produced (*this
/// cycle*) and of the state produced before (*the previous cycle*), and
/// writes a snapshot of the first and the delta and reverse delta between
/// the two. See the [module documentation](super) for the cycle and for
/// how adds and cycle-level operations share it between threads.
///
/// # Adding (`&self`)
///
/// Every method that adds or carries over records, registers types or
/// reads what was added takes `&self` and may run on any number of threads
/// at once; records are added through a [`Writer`] per thread
/// ([`writer`](WriteState::writer)). Identical records are stored once and
/// share an ordinal, a record keeps the ordinal it had in the previous
/// cycle, and the ordinals of removed records are reused only from the
/// cycle after they were removed. The data a state holds never depends on
/// the order records are added in; from one thread, its ordinals do not
/// either.
///
/// # Cycle-level operations (`&mut self`)
///
/// Writing blobs, ending or discarding a cycle, restoring, compacting and
/// applying mutations take `&mut self`, so the borrow checker rules out what
/// Java and Go detect at run time: an add that overlaps them. A writer
/// borrows the state, so every writer is dropped before one of them runs.
///
/// Writing a cycle's first blob closes the cycle to records: an add after
/// it, before [`prepare_for_next_cycle`](WriteState::prepare_for_next_cycle),
/// fails with [`Error::CycleWritten`], as in Java, so that the snapshot and
/// the deltas of one cycle always describe the same state.
///
/// # Example
///
/// ```
/// use hollow_native::read::ReadState;
/// use hollow_native::schema;
/// use hollow_native::write::WriteState;
///
/// let mut state = WriteState::new();
/// for s in schema::parse_all("Actor @PrimaryKey(id) { long id; string name; }")? {
///     state.add_type(s)?;
/// }
/// let actor = state.object_type("Actor")?;
/// let (id, name) = (actor.field_index("id").unwrap(), actor.field_index("name").unwrap());
/// let mut writer = state.writer();
/// let mut record = writer.object(&actor);
/// record.set_long(id, 1).set_str(name, "Keanu Reeves");
/// let ordinal = record.add()?;
/// drop(writer);
///
/// let mut snapshot = Vec::new();
/// state.write_snapshot(&mut snapshot)?;
/// let read = ReadState::read_snapshot(&snapshot[..])?;
/// let actors = read.object_type("Actor").unwrap();
/// assert_eq!(actors.read_str(ordinal, name).unwrap().to_string(), "Keanu Reeves");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct WriteState {
    inner: StateInner,
}

/// The types and their records, the header tags, the randomized tags, the
/// configuration and the cycle's phase. Writers borrow it; see
/// [`types`](super::types) for how they reach a type without a lock.
pub(super) struct StateInner {
    /// The state's identity, which type handles carry.
    pub(super) id: u64,
    pub(super) types: TypeTable,
    /// The index of each type by name, and the registration lock.
    registry: Mutex<HashMap<String, usize>>,
    tags: Mutex<BTreeMap<String, String>>,
    previous_tags: BTreeMap<String, String>,
    /// The randomized tag of the previous state (-1 when there is none) and
    /// of the state being produced.
    previous_tag: i64,
    next_tag: i64,
    target_shard_size: Option<u64>,
    resharding: bool,
    /// Set once a blob of the cycle was written (or the cycle prepared for
    /// writing): records are refused until the next cycle.
    pub(super) closed: bool,
    /// The most threads writing a blob uses; 0 for the available
    /// parallelism.
    threads: usize,
    /// The object mapper's plans, by Rust type: each built once, under the
    /// lock, by the first add or registration of its type. Writers keep
    /// their own copies of the ones they use.
    plans: Mutex<Vec<(TypeId, Arc<WritePlan>)>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A random `u64` from the standard library's per-process random keys.
fn random_u64() -> u64 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    if let Ok(t) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        h.write_u128(t.as_nanos());
    }
    h.finish()
}

/// A new randomized state tag whose high 32 bits are neither all zeros, all
/// ones, nor those of `previous` (Java's `mintNewRandomizedStateTag`).
fn mint_tag(previous: i64) -> i64 {
    const MASK: i64 = -1 << 32;
    loop {
        let tag = random_u64() as i64;
        let high = tag & MASK;
        if high != 0 && high != MASK && high != previous & MASK {
            return tag;
        }
    }
}

impl StateInner {
    /// The number of registered types.
    pub(super) fn len(&self) -> usize {
        lock(&self.registry).len()
    }

    /// The type named `name`.
    fn type_named(&self, name: &str) -> Option<&TypeState> {
        let index = *lock(&self.registry).get(name)?;
        self.types.get(index)
    }

    fn type_named_or_err(&self, name: &str) -> Result<&TypeState, Error> {
        self.type_named(name).ok_or_else(|| Error::UnknownType {
            type_name: name.to_owned(),
        })
    }

    /// The type named `name` as a handle of kind `kind`.
    fn handle(&self, name: &str, kind: SchemaKind) -> Result<std::sync::Arc<TypeInfo>, Error> {
        let ts = self.type_named_or_err(name)?;
        let found = ts.info.schema.kind();
        if found != kind {
            return Err(Error::WrongKind {
                type_name: name.to_owned(),
                expected: kind,
                found,
            });
        }
        Ok(ts.info.clone())
    }

    fn register(&self, schema: Schema, shards: u32) -> Result<(), Error> {
        let mut registry = lock(&self.registry);
        if let Some(&index) = registry.get(schema.name()) {
            let Some(existing) = self.types.get(index) else {
                return Ok(());
            };
            if existing.info.schema != schema {
                return Err(Error::SchemaConflict {
                    type_name: schema.name().to_owned(),
                    registered: Box::new(existing.info.schema.clone()),
                    given: Box::new(schema),
                });
            }
            if shards == 0 {
                return Ok(());
            }
            let current = existing.shards();
            if current != 0 && current != shards {
                return Err(Error::ShardCount {
                    type_name: schema.name().to_owned(),
                    shards,
                    registered: Some(current),
                });
            }
            // A type registered without a count, not written yet, is pinned.
            existing.num_shards.store(shards, Ordering::Relaxed);
            existing.reset_num_shards.store(shards, Ordering::Relaxed);
            existing.pinned.store(true, Ordering::Relaxed);
            return Ok(());
        }
        let index = registry.len();
        let name = schema.name().to_owned();
        self.types.insert(
            index,
            TypeState::new(TypeInfo::new(self.id, index, schema), shards),
        );
        registry.insert(name, index);
        Ok(())
    }

    /// The object mapper's plan of `T`: the one built before, or `T`'s
    /// model described, its types registered with their pinned shard
    /// counts, and their handles resolved, now. Two threads adding the
    /// first `T` at once wait on the lock, and the second finds the plan
    /// the first built.
    pub(super) fn mapped_plan<T: HollowType>(&self) -> Result<Arc<WritePlan>, Error> {
        let id = TypeId::of::<T>();
        let mut plans = lock(&self.plans);
        if let Some((_, plan)) = plans.iter().find(|(t, _)| *t == id) {
            return Ok(Arc::clone(plan));
        }
        let model = Model::<T>::new()?;
        let plan = Arc::new(WritePlan::new(
            model.described(),
            |schema, shards| self.register(schema, shards),
            |name, kind| self.handle(name, kind),
        )?);
        plans.push((id, Arc::clone(&plan)));
        Ok(plan)
    }

    fn threads(&self) -> usize {
        if self.threads > 0 {
            self.threads
        } else {
            thread::available_parallelism().map_or(1, usize::from)
        }
    }

    fn append_tag(&self, name: &str, value: &str) {
        let mut tags = lock(&self.tags);
        match tags.get_mut(name) {
            Some(existing) => {
                existing.push(' ');
                existing.push_str(value);
            }
            None => {
                tags.insert(name.to_owned(), value.to_owned());
            }
        }
    }
}

fn type_kind(schema: &Schema) -> TypeKind {
    match schema {
        Schema::Object(_) => TypeKind::Object,
        Schema::List(_) => TypeKind::List,
        Schema::Set(_) => TypeKind::Set,
        Schema::Map(_) => TypeKind::Map,
    }
}

/// Freezes a type and computes its write plans, choosing or changing its
/// shard count (Java's `HollowTypeWriteState.prepareForWrite`); returns the
/// resharding header tag value when it reshards.
fn prepare_type(ts: &mut TypeState, target: Option<u64>, resharding: bool) -> Option<String> {
    ts.freeze();
    let records = ts.frozen.as_ref()?;
    let mut both = ts.current_set.clone();
    both.union_with(&ts.previous);
    let max_ordinal = records.max_ordinal();
    let (plan, projected) = Plan::gather(
        &ts.info.kinds,
        type_kind(&ts.info.schema),
        records,
        &both,
        max_ordinal,
    );
    let mut tag = None;
    let shards = ts.num_shards.get_mut();
    if *shards == 0 {
        *shards = shards_for(target, projected);
        ts.rev_num_shards = *shards;
    } else {
        ts.rev_num_shards = *shards;
        if resharding {
            let want = shards_for(target, projected);
            if want != *shards {
                // A cycle at most doubles or halves the shard count.
                if want > *shards {
                    *shards *= 2;
                } else {
                    *shards /= 2;
                }
                tag = Some(format!(
                    "{}:({},{})",
                    ts.info.name(),
                    ts.rev_num_shards,
                    *shards
                ));
            }
        }
    }
    let shards = *shards;
    let plan_now = plan.with_shards(records, &both, shards);
    ts.rev_plan =
        (ts.rev_num_shards != shards).then(|| plan.with_shards(records, &both, ts.rev_num_shards));
    ts.plan = Some(plan_now);
    tag
}

impl WriteState {
    /// An empty write state: no types, no records, no previous state, every
    /// type in one shard until a target shard size is set (Java's `new
    /// HollowWriteStateEngine()`). A [`Producer`](crate::producer::Producer)
    /// creates its own, with Java's 16 MiB target.
    pub fn new() -> WriteState {
        static IDS: AtomicU64 = AtomicU64::new(1);
        WriteState {
            inner: StateInner {
                id: IDS.fetch_add(1, Ordering::Relaxed),
                types: TypeTable::default(),
                registry: Mutex::new(HashMap::new()),
                tags: Mutex::new(BTreeMap::new()),
                previous_tags: BTreeMap::new(),
                previous_tag: -1,
                next_tag: mint_tag(-1),
                target_shard_size: None,
                resharding: false,
                closed: false,
                threads: 0,
                plans: Mutex::new(Vec::new()),
            },
        }
    }

    /// A write state holding `state` as its previous state, with every type
    /// of `state` registered with its schema and shard count: Go's
    /// `RestoreFromRead`. The next cycle continues `state`'s delta chain;
    /// see [`restore_from`](WriteState::restore_from).
    ///
    /// # Errors
    ///
    /// As [`restore_from`](WriteState::restore_from).
    pub fn restored_from(state: &ReadState) -> Result<WriteState, Error> {
        if state.is_filtered() {
            return Err(Error::FilteredState);
        }
        let mut write = WriteState::new();
        for t in state.types() {
            match t.shard_count() {
                0 => write.add_type(t.schema().clone())?,
                n => write.add_type_with_shards(t.schema().clone(), n)?,
            }
        }
        write.restore_from(state)?;
        Ok(write)
    }

    // ---------------------------------------------------------------- //
    // Configuration

    /// Sets the size, in bytes, each shard of a type should stay under
    /// (Java's `setTargetMaxTypeShardSize`): a type whose shard count is
    /// not pinned gets the smallest power of two of shards that keeps each
    /// under it, chosen when the type is first written and kept for the
    /// rest of the delta chain (unless [resharding](WriteState::set_type_resharding)
    /// is allowed). The default is no target: one shard per type. `0` is
    /// ignored.
    pub fn set_target_max_type_shard_size(&mut self, bytes: u64) {
        if bytes > 0 {
            self.inner.target_shard_size = Some(bytes);
        }
    }

    /// The target shard size, `None` when none is set (see
    /// [`set_target_max_type_shard_size`](WriteState::set_target_max_type_shard_size)).
    pub fn target_max_type_shard_size(&self) -> Option<u64> {
        self.inner.target_shard_size
    }

    /// Allows each cycle to double or halve a type's shard count, one step
    /// per cycle, to keep its shards near the target size (Java's
    /// `allowTypeResharding`, experimental there as here). Pinned counts are
    /// resharded too, as in Java. The snapshot and delta of a cycle that
    /// reshards use the new count and the reverse delta the old one, and the
    /// state's header tag `hollow.type.resharding.invoked` records the
    /// change. Consumers must support resharded deltas; a producer requires
    /// its integrity check with resharding.
    pub fn set_type_resharding(&mut self, allow: bool) {
        self.inner.resharding = allow;
    }

    /// Whether resharding is allowed.
    pub fn type_resharding(&self) -> bool {
        self.inner.resharding
    }

    // ---------------------------------------------------------------- //
    // Types

    /// Registers a type whose shard count the state chooses (Java's
    /// `addTypeState`, `HollowWriteStateCreator.createWithSchemas`).
    /// Registering a type again with an equal schema does nothing; types
    /// may be registered in any order, before or after the types they refer
    /// to, and while other threads add records.
    ///
    /// # Errors
    ///
    /// [`Error::SchemaConflict`] when a type of that name is registered with
    /// another schema.
    pub fn add_type(&self, schema: Schema) -> Result<(), Error> {
        self.inner.register(schema, 0)
    }

    /// Registers a type with a pinned shard count (Java's
    /// `@HollowShardLargeType`, and a type state created with `numShards`),
    /// which must be a positive power of two. Registering a type again with
    /// an equal schema and count does nothing.
    ///
    /// # Errors
    ///
    /// As [`add_type`](WriteState::add_type), and [`Error::ShardCount`] for
    /// a count that is not a power of two or differs from the registered
    /// type's.
    pub fn add_type_with_shards(&self, schema: Schema, shards: u32) -> Result<(), Error> {
        if !shards.is_power_of_two() {
            return Err(Error::ShardCount {
                type_name: schema.name().to_owned(),
                shards,
                registered: None,
            });
        }
        self.inner.register(schema, shards)
    }

    /// Registers the types a Rust type maps to, with the shard counts its
    /// mapping pins (Java's `HollowObjectMapper.initializeTypeState`), as
    /// the first [`Writer::add`] of the type would. See [`crate::model`].
    ///
    /// `T` is mapped with its default name and options, as by
    /// [`Model::new`](crate::model::Model::new): a root described with
    /// [`Model::with_options`](crate::model::Model::with_options) is
    /// registered as the type of a struct's field, whose options shape it,
    /// or with [`add_type`](WriteState::add_type).
    ///
    /// # Errors
    ///
    /// [`Error::Mapping`] when the type's mapping is not valid, and the
    /// errors of [`add_type_with_shards`](WriteState::add_type_with_shards)
    /// when it conflicts with registered types.
    pub fn register<T: HollowType>(&self) -> Result<(), Error> {
        self.inner.mapped_plan::<T>().map(drop)
    }

    /// The registered schemas, in registration order (Java's
    /// `getSchemas`).
    pub fn schemas(&self) -> Vec<Schema> {
        let len = self.inner.len();
        self.inner
            .types
            .iter(len)
            .map(|t| t.info.schema.clone())
            .collect()
    }

    /// The schema registered under `type_name`, if any (Java's
    /// `getSchema`).
    pub fn schema(&self, type_name: &str) -> Option<Schema> {
        self.inner
            .type_named(type_name)
            .map(|t| t.info.schema.clone())
    }

    /// The shard count of a type: its pinned count, or the count chosen when
    /// it was first written; `None` for an unknown type or one not chosen
    /// yet.
    pub fn shard_count(&self, type_name: &str) -> Option<u32> {
        self.inner
            .type_named(type_name)
            .map(TypeState::shards)
            .filter(|&n| n > 0)
    }

    /// The handle of the object type `type_name`, through which a
    /// [`Writer`] adds its records by field position. Look a type up once
    /// and keep the handle: it is cheap to clone, `Send + Sync`, and valid
    /// for the life of this state.
    ///
    /// Asking for a type the data model does not register is a mistake when
    /// writing, hence an error, where the read side's
    /// [`ReadState::object_type`](crate::read::ReadState::object_type), for
    /// which absence is ordinary, returns `None`.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownType`], or [`Error::WrongKind`] for a type of another
    /// kind.
    pub fn object_type(&self, type_name: &str) -> Result<ObjectType, Error> {
        self.inner
            .handle(type_name, SchemaKind::Object)
            .map(ObjectType::new)
    }

    /// The handle of the list type `type_name`, as
    /// [`object_type`](WriteState::object_type).
    ///
    /// # Errors
    ///
    /// As [`object_type`](WriteState::object_type).
    pub fn list_type(&self, type_name: &str) -> Result<ListType, Error> {
        self.inner
            .handle(type_name, SchemaKind::List)
            .map(ListType::new)
    }

    /// The handle of the set type `type_name`, as
    /// [`object_type`](WriteState::object_type).
    ///
    /// # Errors
    ///
    /// As [`object_type`](WriteState::object_type).
    pub fn set_type(&self, type_name: &str) -> Result<SetType, Error> {
        self.inner
            .handle(type_name, SchemaKind::Set)
            .map(SetType::new)
    }

    /// The handle of the map type `type_name`, as
    /// [`object_type`](WriteState::object_type).
    ///
    /// # Errors
    ///
    /// As [`object_type`](WriteState::object_type).
    pub fn map_type(&self, type_name: &str) -> Result<MapType, Error> {
        self.inner
            .handle(type_name, SchemaKind::Map)
            .map(MapType::new)
    }

    // ---------------------------------------------------------------- //
    // Adding

    /// A writer that adds records to this cycle from the calling thread.
    /// Each thread that adds takes its own: a writer owns the scratch
    /// buffers records are encoded in and caches what it resolved, so that
    /// adds share nothing but the state's concurrent ordinal maps. Creating
    /// one is cheap; keep it for many records.
    pub fn writer(&self) -> Writer<'_> {
        Writer::new(&self.inner)
    }

    /// Empty mutations of this state's previous state, which
    /// [`apply_mutations`](WriteState::apply_mutations) applies: the
    /// changes of an incremental cycle, keyed by primary key.
    pub fn mutations(&self) -> Mutations {
        let inner = &self.inner;
        let types = inner
            .types
            .iter(inner.len())
            .map(|t| (t.name().to_owned(), t.info.clone()))
            .collect();
        Mutations::new(inner.id, types, lock(&inner.plans).clone())
    }

    /// The number of records of `type_name` in this cycle so far, `None`
    /// for an unknown type. Adds on other threads may change it as it is
    /// read.
    pub fn populated_count(&self, type_name: &str) -> Option<usize> {
        let ts = self.inner.type_named(type_name)?;
        Some(if ts.frozen.is_some() {
            ts.current_set.count()
        } else {
            ts.current.count()
        })
    }

    /// Adds every record of the previous cycle to this one, each keeping
    /// its ordinal (Java's `addAllObjectsFromPreviousCycle`): the start of
    /// a cycle that changes the previous state rather than adding a whole
    /// one.
    ///
    /// # Errors
    ///
    /// [`Error::CycleWritten`] after the cycle's first blob was written.
    pub fn add_all_objects_from_previous_cycle(&self) -> Result<(), Error> {
        if self.inner.closed {
            return Err(Error::CycleWritten);
        }
        for ts in self.inner.types.iter(self.inner.len()) {
            ts.current.insert_all(&ts.previous);
        }
        Ok(())
    }

    /// Adds the record a type held at `ordinal` in the previous cycle to
    /// this one, keeping its ordinal (Java's `addOrdinalFromPreviousCycle`);
    /// an ordinal that held no record adds nothing. The records it refers to
    /// are not added with it.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownType`], [`Error::CycleWritten`].
    pub fn add_ordinal_from_previous_cycle(
        &self,
        type_name: &str,
        ordinal: Ordinal,
    ) -> Result<(), Error> {
        let ts = self.inner.type_named_or_err(type_name)?;
        if self.inner.closed {
            return Err(Error::CycleWritten);
        }
        if ts.previous.get(ordinal as usize) {
            ts.current.insert(ordinal);
        }
        Ok(())
    }

    /// Removes the record at `ordinal` from this cycle (Java's
    /// `removeOrdinalFromThisCycle`); an ordinal that holds no record is
    /// left alone. The records it refers to stay.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownType`], [`Error::CycleWritten`].
    pub fn remove_ordinal_from_this_cycle(
        &self,
        type_name: &str,
        ordinal: Ordinal,
    ) -> Result<(), Error> {
        let ts = self.inner.type_named_or_err(type_name)?;
        if self.inner.closed {
            return Err(Error::CycleWritten);
        }
        ts.current.remove(ordinal);
        Ok(())
    }

    // ---------------------------------------------------------------- //
    // Header tags

    /// Sets a header tag of this cycle's state (Java's `addHeaderTag`):
    /// written into the header of every blob of the state, and read by
    /// consumers with [`ReadState::header_tags`]. Tags are kept from cycle
    /// to cycle until removed.
    pub fn set_header_tag(&self, name: impl Into<String>, value: impl Into<String>) {
        lock(&self.inner.tags).insert(name.into(), value.into());
    }

    /// Removes a header tag, returning its value.
    pub fn remove_header_tag(&self, name: &str) -> Option<String> {
        lock(&self.inner.tags).remove(name)
    }

    /// The header tags of this cycle's state, by name (Java's
    /// `getHeaderTags`).
    pub fn header_tags(&self) -> BTreeMap<String, String> {
        lock(&self.inner.tags).clone()
    }

    // ---------------------------------------------------------------- //
    // The cycle

    /// Whether this cycle's state holds other records than the previous
    /// one, in any type (Java's `hasChangedSinceLastCycle`). A producer
    /// publishes nothing for a cycle that did not change.
    pub fn has_changed_since_last_cycle(&mut self) -> bool {
        self.inner.types.iter_mut().any(|ts| ts.has_changed())
    }

    /// Writes this cycle's state as a snapshot blob (Java's
    /// `HollowBlobWriter.writeSnapshot`). The first blob a cycle writes
    /// closes it to records (see [`WriteState`]) and fixes the shard counts
    /// still to be chosen.
    ///
    /// The output is not buffered by this method: give it a buffered or
    /// in-memory writer. The same state always gives the same bytes.
    ///
    /// The blob is streamed: the type shards are encoded on up to the
    /// state's threads and written in order as soon as each one's turn
    /// comes, the encoders running ahead of `out` by at most two shards per
    /// thread and 32 MiB of encoded bytes. Writing a blob takes the memory
    /// of the shards in flight, never that of the whole blob. The same
    /// holds for [`write_delta`](WriteState::write_delta) and
    /// [`write_reverse_delta`](WriteState::write_reverse_delta).
    ///
    /// # Errors
    ///
    /// [`Error::UnknownType`] when a registered type refers to a type that
    /// is not registered, and [`Error::Io`] when `out` fails; either way the
    /// state is unchanged and the write can be retried.
    pub fn write_snapshot<W: Write>(&mut self, out: W) -> Result<(), Error> {
        self.write(out, BlobKind::Snapshot)
    }

    /// Writes the delta from the previous cycle's state to this one (Java's
    /// `writeDelta`). With no previous state it holds every record, as
    /// Java's does.
    ///
    /// # Errors
    ///
    /// As [`write_snapshot`](WriteState::write_snapshot).
    pub fn write_delta<W: Write>(&mut self, out: W) -> Result<(), Error> {
        self.write(out, BlobKind::Delta)
    }

    /// Writes the reverse delta, from this cycle's state back to the
    /// previous one (Java's `writeReverseDelta`).
    ///
    /// # Errors
    ///
    /// As [`write_snapshot`](WriteState::write_snapshot).
    pub fn write_reverse_delta<W: Write>(&mut self, out: W) -> Result<(), Error> {
        self.write(out, BlobKind::ReverseDelta)
    }

    /// Writes the header of this cycle's state alone: its tags and schemas,
    /// without records (Java's `writeHeader`, the producer's header blob).
    ///
    /// # Errors
    ///
    /// As [`write_snapshot`](WriteState::write_snapshot).
    pub fn write_header<W: Write>(&mut self, out: W) -> Result<(), Error> {
        self.prepare_for_write()?;
        let inner = &self.inner;
        let header = BlobHeader {
            origin_randomized_tag: inner.previous_tag,
            destination_randomized_tag: inner.next_tag,
            schemas: inner
                .types
                .iter(inner.len())
                .map(|t| t.info.schema.clone())
                .collect(),
            tags: lock(&inner.tags).clone(),
        };
        blob::write_header(out, &header).map_err(Error::Io)
    }

    /// Whether records were added since the cycle was last prepared or
    /// reset, and no blob was written since: what a producer discards when
    /// a cycle starts, as added outside any cycle.
    pub(crate) fn has_unwritten_records(&self) -> bool {
        let inner = &self.inner;
        !inner.closed && inner.types.iter(inner.len()).any(|t| t.current.count() > 0)
    }

    /// Ends a cycle whose blobs were written: this cycle's state becomes the
    /// previous state, the records it does not hold are dropped and their
    /// ordinals freed for the cycle after next, and the state accepts the
    /// next cycle's records (Java's `prepareForNextCycle`). Does nothing
    /// when no blob was written since the last call.
    pub fn prepare_for_next_cycle(&mut self) {
        let inner = &mut self.inner;
        if !inner.closed {
            return;
        }
        inner.previous_tag = inner.next_tag;
        inner.next_tag = mint_tag(inner.previous_tag);
        inner.previous_tags = lock(&inner.tags).clone();
        let threads = inner.threads();
        for_each_type(&mut inner.types, threads, TypeState::prepare_for_next_cycle);
        inner.closed = false;
    }

    /// Discards everything added since the last
    /// [`prepare_for_next_cycle`](WriteState::prepare_for_next_cycle),
    /// returning to the previous state with no record added (Java's
    /// `resetToLastPrepareForNextCycle`): how a producer rolls back a cycle
    /// that failed or did not change anything.
    pub fn reset_to_last_prepare_for_next_cycle(&mut self) {
        let inner = &mut self.inner;
        let threads = inner.threads();
        for_each_type(
            &mut inner.types,
            threads,
            TypeState::reset_to_last_prepare_for_next_cycle,
        );
        // A new tag, so that no blob of the discarded cycle applies.
        inner.next_tag = mint_tag(inner.previous_tag);
        inner.closed = false;
    }

    /// Seeds a state that holds no records with `state` as its previous
    /// state (Java's `restoreFrom`), so that the next cycle writes a delta
    /// from it: every record keeps its ordinal, holes included, and new
    /// records fill the holes first (largest first in that cycle, as in
    /// Java). After a restore under a schema with fields `state` lacks, a
    /// record added in that cycle takes the ordinal of the restored record
    /// it equals in the other fields, if no add took it yet, as in Java.
    ///
    /// Only registered types are restored; types `state` has and this one
    /// does not are ignored. An object type whose registered schema differs
    /// from `state`'s is restored field by field, by name; a field `state`
    /// holds with another type is refused, as in Java. A shard count
    /// the state already holds (pinned, or chosen when the type was first
    /// written) must equal `state`'s, resharding allowed or not, as in
    /// Java; a type without one takes `state`'s. `state` must hold the whole data set:
    /// one read with a [`TypeFilter`](crate::read::TypeFilter) that left out
    /// a type or a field of its snapshot is refused, since the next delta
    /// would corrupt every consumer that holds what it lacks.
    ///
    /// # Errors
    ///
    /// [`Error::FilteredState`] for a filtered `state`;
    /// [`Error::PriorState`] when this state holds records or wrote a blob,
    /// when a field of a registered object type has another type in
    /// `state`, or when `state` holds a record at an ordinal above 2^29 - 1 in a
    /// registered type (a state produced with Java's partitioned ordinal
    /// map, which this one cannot continue); [`Error::ShardCount`] for a
    /// shard count held that differs from `state`'s. Nothing is restored
    /// then.
    pub fn restore_from(&mut self, state: &ReadState) -> Result<(), Error> {
        let inner = &mut self.inner;
        if inner.closed {
            return Err(Error::PriorState {
                reason: "the write state has written a blob".to_owned(),
            });
        }
        if state.is_filtered() {
            return Err(Error::FilteredState);
        }
        let names = lock(&inner.registry).clone();
        for t in state.types() {
            let Some(ts) = names.get(t.name()).and_then(|&i| inner.types.get(i)) else {
                continue;
            };
            if ts.current.count() != 0 || ts.previous.count() != 0 {
                return Err(Error::PriorState {
                    reason: format!("the write state holds records of {}", t.name()),
                });
            }
            if let Some(last) = t
                .populated_ordinals()
                .last()
                .filter(|&o| o > ordinal_map::MAX_ORDINAL)
            {
                // Java's partitioned ordinal map produces such states; a
                // write state's ordinals are 29-bit.
                return Err(Error::PriorState {
                    reason: format!(
                        "{} holds a record at ordinal {last}, and a write state holds \
                         ordinals up to 2^29 - 1 only: the state cannot be continued",
                        t.name()
                    ),
                });
            }
            if ts.info.schema.kind() != t.kind() {
                return Err(Error::PriorState {
                    reason: format!(
                        "{} is a {} type in the write state and a {} type in the read state",
                        t.name(),
                        ts.info.schema.kind(),
                        t.kind()
                    ),
                });
            }
            // A field of the same name and another type cannot be carried
            // over: Java refuses the restore (IncompatibleSchemaException).
            if let (crate::read::TypeState::Object(o), Schema::Object(schema)) =
                (t, &ts.info.schema)
            {
                for (i, f) in schema.fields().iter().enumerate() {
                    // Most restores keep the fields in the same order.
                    if o.schema().fields().get(i) == Some(f) {
                        continue;
                    }
                    let Some(j) = o.field_index(f.name()) else {
                        continue;
                    };
                    let held = o.schema().fields()[j].field_type();
                    if held != f.field_type() {
                        return Err(Error::PriorState {
                            reason: format!(
                                "{}.{} is {} in the write state and {} in the read state: \
                                 give the changed field a new name",
                                t.name(),
                                f.name(),
                                f.field_type(),
                                held
                            ),
                        });
                    }
                }
            }
            let (shards, read) = (ts.shards(), t.shard_count());
            // A count already held, pinned or chosen when the type was
            // first written, is kept: Java and Go refuse another.
            if shards != 0 && read != 0 && shards != read {
                return Err(Error::ShardCount {
                    type_name: t.name().to_owned(),
                    shards: read,
                    registered: Some(shards),
                });
            }
        }
        for t in state.types() {
            let Some(&index) = names.get(t.name()) else {
                continue;
            };
            if let Some(ts) = inner.types.get_mut(index) {
                restore::restore_type(ts, t);
            }
        }
        inner.previous_tag = state.randomized_tag();
        inner.next_tag = mint_tag(inner.previous_tag);
        inner.previous_tags = state.header_tags().clone();
        Ok(())
    }

    /// Populates this cycle incrementally (Java's
    /// `HollowIncrementalCyclePopulator`): every record of the previous
    /// cycle is carried over; the records whose keys `mutations` names are
    /// removed together with every record that only they referenced; then
    /// the added and modified records are added, in the order their keys
    /// were first changed, so that ordinals do not depend on scheduling.
    ///
    /// `prior` is the read state of the previous cycle (the state the last
    /// cycle published, or the one this state was restored from), through
    /// which the records only the removed ones referenced are found when the
    /// data model changed since it was written; `None` traverses this
    /// state's own previous records, which is equivalent when the data model
    /// did not change.
    ///
    /// Call it at the start of a cycle, instead of adding the whole state.
    ///
    /// # Errors
    ///
    /// [`Error::ForeignHandle`] for mutations of another state,
    /// [`Error::PriorState`] for a `prior` that does not hold the previous
    /// state, [`Error::FilteredState`] for a `prior` missing types or fields
    /// after a snapshot or delta, [`Error::CycleWritten`].
    pub fn apply_mutations(
        &mut self,
        mutations: Mutations,
        prior: Option<&ReadState>,
    ) -> Result<(), Error> {
        if mutations.state_id() != self.inner.id {
            return Err(Error::ForeignHandle);
        }
        if prior.is_some_and(ReadState::is_filtered) {
            return Err(Error::FilteredState);
        }
        if self.inner.closed {
            return Err(Error::CycleWritten);
        }
        let (changes, encoders) = mutations.into_changes();
        // The types of the records to add that the state lacks (a mapped
        // type seen first in a mutation) are registered now.
        for change in &changes {
            for entry in change.record.iter().flat_map(|r| r.entries()) {
                self.inner.register(entry.info.schema.clone(), 0)?;
            }
        }
        self.add_all_objects_from_previous_cycle()?;
        let (remove, found) = self.mutated_records(&changes, &encoders, prior);
        for (ts, set) in self.inner.types.iter_mut().zip(&remove) {
            for o in set.iter() {
                ts.current.remove(o as Ordinal);
            }
        }
        let mut buf = Vec::new();
        for (change, found) in changes.iter().zip(found) {
            let Some(flat) = &change.record else {
                continue;
            };
            if change.kind == ChangeKind::AddIfAbsent && found {
                continue;
            }
            self.add_flat(flat, &mut buf)?;
        }
        Ok(())
    }

    /// The records of the previous cycle the changes remove, with what only
    /// they referenced, per type in registration order; and, per change,
    /// whether the previous cycle holds its key.
    fn mutated_records(
        &mut self,
        changes: &[Change],
        encoders: &HashMap<String, std::sync::Arc<KeyEncoder>>,
        prior: Option<&ReadState>,
    ) -> (Vec<BitSet>, Vec<bool>) {
        let mut by_type: HashMap<&str, HashMap<&[u8], usize>> = HashMap::new();
        for (i, c) in changes.iter().enumerate() {
            by_type.entry(&c.type_name).or_default().insert(&c.key, i);
        }
        let inner = &self.inner;
        let graph = WriteGraph::new(
            inner
                .types
                .iter(inner.len())
                .map(|ts| (ts, ts.map.view()))
                .collect(),
        );
        let mut remove = vec![BitSet::new(); graph.len()];
        let mut found = vec![false; changes.len()];
        let mut key = Vec::new();
        for (type_name, keys) in &by_type {
            let (Some(t), Some(enc)) = (graph.index(type_name), encoders.get(*type_name)) else {
                continue;
            };
            let lookup =
                |name: &str, o: Ordinal| graph.index(name).and_then(|i| graph.types[i].1.record(o));
            for ordinal in graph.types[t].0.previous.iter() {
                key.clear();
                enc.encode(&mut key, ordinal as Ordinal, &lookup);
                let Some(&i) = keys.get(&key[..]) else {
                    continue;
                };
                if changes[i].kind == ChangeKind::AddIfAbsent {
                    found[i] = true;
                } else {
                    remove[t].set(ordinal);
                }
            }
        }
        if remove.iter().all(|s| s.count() == 0) {
            return (remove, found);
        }
        match prior.filter(|p| !self.has_data_model_of(p)) {
            None => {
                traverse::add_transitive_matches(&graph, &mut remove);
                traverse::remove_referenced_outside_closure(&graph, &mut remove);
            }
            Some(prior) => {
                // The data model changed since `prior` was written: what
                // only the removed records referenced is found in it,
                // through the types and fields the state no longer has.
                let read = ReadGraph::new(prior);
                let mut sets = vec![BitSet::new(); read.len()];
                for (i, set) in sets.iter_mut().enumerate() {
                    if let Some(t) = graph.index(read.name(i)) {
                        *set = remove[t].clone();
                    }
                }
                traverse::add_transitive_matches(&read, &mut sets);
                traverse::remove_referenced_outside_closure(&read, &mut sets);
                for (i, set) in sets.into_iter().enumerate() {
                    if let Some(t) = graph.index(read.name(i)) {
                        remove[t] = set;
                    }
                }
                // The records of a type `prior` lacks stay marked.
            }
        }
        (remove, found)
    }

    /// Whether the state has every type of `state`, with the same schema.
    fn has_data_model_of(&self, state: &ReadState) -> bool {
        state.types().iter().all(|t| {
            self.inner
                .type_named(t.name())
                .is_some_and(|ts| ts.info.schema == *t.schema())
        })
    }

    /// Adds every record of a flat record, the referenced ones first.
    fn add_flat(&self, flat: &FlatRecord, buf: &mut Vec<u8>) -> Result<Ordinal, Error> {
        let mut ordinals: Vec<Ordinal> = Vec::with_capacity(flat.entries().len());
        for (i, entry) in flat.entries().iter().enumerate() {
            let ts = self.inner.type_named_or_err(entry.info.name())?;
            buf.clear();
            flat::remap(
                &ts.info.schema,
                &ts.info.kinds,
                flat.record(i),
                buf,
                |_, local| ordinals[local as usize],
            );
            match ts.assign(buf) {
                Ok((ordinal, _)) => ordinals.push(ordinal),
                Err(Full) => {
                    return Err(Error::TooManyRecords {
                        type_name: ts.name().to_owned(),
                    });
                }
            }
        }
        Ok(ordinals[flat.top()])
    }

    /// Whether a type of the previous state is a compaction candidate a
    /// cycle can make progress on (Java's `HollowCompactor.needsCompaction`);
    /// `prior` is the previous state's read state.
    pub fn needs_compaction(&self, prior: &ReadState, config: &CompactionConfig) -> bool {
        !compact::plan(&self.inner, prior, config).is_empty()
    }

    /// Populates this cycle with the previous state compacted (Java's
    /// `HollowCompactor.compact`): the same data, with the records of
    /// candidate types moved from their highest ordinals into the lowest
    /// holes, and the records that refer to a moved record, directly or
    /// not, rewritten (and so moved too). Returns whether anything moved.
    /// Write and publish the cycle as usual afterwards; the delta carries
    /// the relocation. A compaction may need several cycles to converge.
    ///
    /// Call it at the start of a cycle, instead of adding records, with
    /// `prior` the read state of the previous state.
    ///
    /// # Errors
    ///
    /// [`Error::PriorState`] when `prior` does not hold the previous state
    /// or records were added in this cycle, [`Error::CycleWritten`].
    pub fn compact(&mut self, prior: &ReadState, config: &CompactionConfig) -> Result<bool, Error> {
        if self.inner.closed {
            return Err(Error::CycleWritten);
        }
        compact::compact(&mut self.inner, prior, config)
    }
}

impl WriteState {
    /// Sets the most threads writing a blob uses (0: the available
    /// parallelism). The bytes written do not depend on it.
    #[cfg(test)]
    pub(crate) fn set_write_threads(&mut self, threads: usize) {
        self.inner.threads = threads;
    }

    /// The shard count a type was registered with, if it was pinned.
    pub(crate) fn pinned_shards(&self, type_name: &str) -> Option<u32> {
        self.inner
            .type_named(type_name)
            .filter(|t| t.is_pinned())
            .map(TypeState::shards)
            .filter(|&n| n > 0)
    }

    /// The state of a type, for tests.
    #[cfg(test)]
    pub(super) fn type_state(&self, name: &str) -> Option<&TypeState> {
        self.inner.type_named(name)
    }

    /// Every type's state, mutably, for tests.
    #[cfg(test)]
    pub(super) fn type_states_mut(&mut self) -> impl Iterator<Item = &mut TypeState> {
        self.inner.types.iter_mut()
    }

    /// Ends the adding phase of the cycle, once: freezes every type and
    /// computes its write plans (Java's `prepareForWrite`).
    fn prepare_for_write(&mut self) -> Result<(), Error> {
        let inner = &mut self.inner;
        if inner.closed {
            return Ok(());
        }
        let names = lock(&inner.registry).clone();
        for ts in inner.types.iter_mut() {
            if let Some(missing) = ts
                .info
                .schema
                .referenced_types()
                .find(|r| !names.contains_key(*r))
            {
                return Err(Error::UnknownType {
                    type_name: missing.to_owned(),
                });
            }
        }
        inner.closed = true;
        let (target, resharding, threads) =
            (inner.target_shard_size, inner.resharding, inner.threads());
        let tags = for_each_type(&mut inner.types, threads, |ts| {
            prepare_type(ts, target, resharding)
        });
        for tag in tags.into_iter().flatten() {
            inner.append_tag(TAG_TYPE_RESHARDING_INVOKED, &tag);
        }
        Ok(())
    }

    fn write<W: Write>(&mut self, out: W, kind: BlobKind) -> Result<(), Error> {
        self.prepare_for_write()?;
        let inner = &self.inner;
        let types: Vec<&TypeState> = inner.types.iter(inner.len()).collect();
        let by_name: HashMap<&str, &TypeState> = types.iter().map(|&t| (t.name(), t)).collect();
        let mut jobs = Vec::new();
        for &ts in &types {
            let (Some(records), Some(plan)) = (ts.frozen.as_ref(), ts.plan.as_ref()) else {
                continue;
            };
            if kind != BlobKind::Snapshot && !ts.has_changed() {
                continue;
            }
            let hasher = match &ts.info.schema {
                Schema::Set(s) => s.hash_key().map(|k| (s.element_type(), k)),
                Schema::Map(m) => m.hash_key().map(|k| (m.key_type(), k)),
                _ => None,
            };
            let hasher = match hasher {
                Some((element, key)) => {
                    KeyHasher::new(&by_name, element, key).map_err(|reason| {
                        Error::InvalidHashKey {
                            type_name: ts.name().to_owned(),
                            reason,
                        }
                    })?
                }
                None => None,
            };
            let (from, to, plan) = match kind {
                BlobKind::Snapshot => (&ts.previous, &ts.current_set, plan),
                BlobKind::Delta => (&ts.previous, &ts.current_set, plan),
                BlobKind::ReverseDelta => (
                    &ts.current_set,
                    &ts.previous,
                    ts.rev_plan.as_ref().unwrap_or(plan),
                ),
            };
            let (mut added, mut removed) = (BitSet::new(), BitSet::new());
            if kind != BlobKind::Snapshot {
                added = to.clone();
                added.and_not(from);
                removed = from.clone();
                removed.and_not(to);
            }
            jobs.push(TypeJob {
                ts,
                records,
                plan,
                to,
                kind,
                hasher,
                added,
                removed,
            });
        }
        let (origin, destination, tags) = match kind {
            BlobKind::ReverseDelta => (
                inner.next_tag,
                inner.previous_tag,
                inner.previous_tags.clone(),
            ),
            _ => (
                inner.previous_tag,
                inner.next_tag,
                lock(&inner.tags).clone(),
            ),
        };
        let header = BlobHeader {
            origin_randomized_tag: origin,
            destination_randomized_tag: destination,
            schemas: jobs.iter().map(|j| j.ts.info.schema.clone()).collect(),
            tags,
        };
        blob::write_blob(out, &header, &jobs, inner.threads())
    }
}

/// Runs `f` on every type, spread over up to `threads` threads, and returns
/// its results in registration order.
fn for_each_type<R: Send>(
    types: &mut TypeTable,
    threads: usize,
    f: impl Fn(&mut TypeState) -> R + Sync,
) -> Vec<R> {
    let mut types: Vec<&mut TypeState> = types.iter_mut().collect();
    let threads = threads.min(types.len());
    if threads <= 1 {
        return types.into_iter().map(f).collect();
    }
    let per = types.len().div_ceil(threads);
    thread::scope(|s| {
        let workers: Vec<_> = types
            .chunks_mut(per)
            .map(|chunk| s.spawn(|| chunk.iter_mut().map(|ts| f(ts)).collect::<Vec<R>>()))
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    })
}

impl Default for WriteState {
    /// [`WriteState::new`].
    fn default() -> WriteState {
        WriteState::new()
    }
}

impl fmt::Debug for WriteState {
    /// A summary: each type's name, kind, record count and shard count, and
    /// the cycle's phase. Records are not printed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        struct Types<'a>(&'a WriteState);
        impl fmt::Debug for Types<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                let inner = &self.0.inner;
                let mut list = f.debug_list();
                for ts in inner.types.iter(inner.len()) {
                    let records = self.0.populated_count(ts.name()).unwrap_or(0);
                    list.entry(&format_args!(
                        "{} {} records={} shards={}",
                        ts.info.schema.kind(),
                        ts.name(),
                        records,
                        ts.shards()
                    ));
                }
                list.finish()
            }
        }
        f.debug_struct("WriteState")
            .field("types", &Types(self))
            .field("written", &self.inner.closed)
            .finish()
    }
}

/// When a type is compacted ([`WriteState::compact`]): Java's
/// `HollowCompactor.CompactionConfig`.
///
/// A type is a candidate when the fixed-length bytes its ordinal holes cost
/// exceed [`min_candidate_hole_cost_in_bytes`](CompactionConfig::min_candidate_hole_cost_in_bytes)
/// and the holes make up more than
/// [`min_candidate_hole_percentage`](CompactionConfig::min_candidate_hole_percentage)
/// percent of its ordinals. The default makes every type with a hole a
/// candidate and compacts every candidate at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct CompactionConfig {
    /// The cost, in bytes of fixed-length data, a type's holes must exceed.
    pub min_candidate_hole_cost_in_bytes: u64,
    /// The percentage of a type's ordinals its holes must exceed.
    pub min_candidate_hole_percentage: u32,
    /// Caps the approximate size of a compaction's delta: each compaction
    /// then moves only as many records of the type with the costliest holes
    /// as fit, and compaction converges over several cycles (Go's
    /// `ApproxDeltaBytesPerCycle`). `None` compacts every candidate at once.
    pub approx_delta_bytes_per_cycle: Option<u64>,
}

impl CompactionConfig {
    /// Java's `new CompactionConfig(minCandidateHoleCostInBytes,
    /// minCandidateHolePercentage)`, with no cap on the delta.
    pub fn new(min_candidate_hole_cost_in_bytes: u64, min_candidate_hole_percentage: u32) -> Self {
        CompactionConfig {
            min_candidate_hole_cost_in_bytes,
            min_candidate_hole_percentage,
            approx_delta_bytes_per_cycle: None,
        }
    }
}
