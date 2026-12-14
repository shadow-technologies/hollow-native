// SPDX-License-Identifier: Apache-2.0

//! The state of a whole data set ([`ReadState`]), the options it is read
//! with, the state of one type ([`TypeState`]), and what changed between
//! two states of one delta chain.

use std::collections::BTreeMap;
use std::fmt;
use std::io::Read;
use std::sync::Arc;

use super::changes::{self, Lineage, StateChanges};
use super::{Error, ListState, MapState, ObjectState, Ordinal, OrdinalSet, SetState, TypeFilter};
use crate::blob::{BlobHeader, header_tags};
use crate::schema::{Schema, SchemaKind};

/// A Hollow data set at one version: Java's `HollowReadStateEngine`, as an
/// immutable value.
///
/// A state is read from a snapshot blob ([`ReadState::read_snapshot`]) and
/// turned into the next one with a delta or reverse delta blob
/// ([`ReadState::apply_delta`]), which returns a new state and leaves this
/// one unchanged. It holds one [`TypeState`] per type of the data model
/// (less the types a [`TypeFilter`] left out) and the header of the last
/// blob read.
///
/// # Sharing and cost
///
/// Cloning a state is cheap: a state is a reference-counted handle. A state
/// derived by a delta shares with its origin every type, and every shard of
/// a type, that the delta did not change; [`TypeState::ptr_eq`] tells
/// whether two states share a type. Keeping an old state alive keeps the
/// types changed since then in memory twice, so readers should hold a state
/// for the length of a task (a request), not indefinitely.
///
/// A state also keeps, for as long as it is alive, a record of the deltas
/// applied after it: the ordinals each one removed or added in each type,
/// four bytes per ordinal, not the records. That is what
/// [`changes_since`](ReadState::changes_since) reads. The record of a delta
/// is freed with the oldest state that keeps it: a consumer that holds
/// only its current state retains no record at all.
///
/// # Memory and untrusted blobs
///
/// A type's state takes memory for every ordinal up to the type's max
/// ordinal, which the blob's producer chooses: its records' fixed-length
/// part, `max ordinal + 1` times the width of a record, is held whether or
/// not a record is there (Java's state is laid out the same way). A state's
/// memory is therefore bounded by its types' max ordinals times their
/// record widths, not by the size of the blobs it was read from: a small
/// blob can declare a large, sparse type. The max ordinals a reader
/// accepts are limited, by default to Java's 2^29 - 1, and can be lowered
/// with [`ReadOptions::max_ordinal`]. Everything else a blob declares is
/// checked against the data it actually contains.
///
/// # Threading
///
/// `ReadState` is `Send + Sync`; every read through it, and through the type
/// states it holds, is lock-free and may run on any number of threads.
///
/// ```
/// use hollow_native::read::ReadState;
///
/// # let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/edge-dedup-snapshot-1.blob");
/// let snapshot = std::fs::read(path)?;
/// let state = ReadState::read_snapshot(&snapshot[..])?;
/// let mut counts = Vec::new();
/// for t in state.types() {
///     counts.push(format!("{}: {} records", t.name(), t.populated_ordinals().len()));
/// }
/// assert_eq!(counts, ["ListOfString: 2 records", "Movie: 4 records", "String: 4 records"]);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone)]
#[must_use = "a ReadState is immutable: apply_delta returns the new state rather than changing this one"]
pub struct ReadState {
    inner: Arc<StateInner>,
}

/// What a [`ReadState`] holds: its type states sorted by name, the header
/// tags and randomized tag of its last blob, the options it was read with,
/// and its lineage node, which records the delta applied to it.
#[derive(Default)]
struct StateInner {
    /// Sorted by name.
    types: Box<[TypeState]>,
    tags: BTreeMap<String, String>,
    randomized_tag: i64,
    options: ReadOptions,
    /// Whether the filter left out a type or a field of the snapshot the
    /// state descends from.
    filtered: bool,
    lineage: Arc<Lineage>,
}

impl ReadState {
    /// Reads a snapshot blob into a new state, with the default
    /// [`ReadOptions`] (every type, the default number of threads). Java's
    /// `HollowBlobReader.readSnapshot` into a new `HollowReadStateEngine`.
    ///
    /// The reader is consumed to the end of the blob. It need not be
    /// buffered: the blob is read through a buffer of its own.
    ///
    /// # Errors
    ///
    /// [`Error::Decode`] when the blob is truncated or corrupt, is of
    /// another format version, declares a type whose max ordinal is above
    /// the limit ([`ReadOptions::max_ordinal`]), or the reader fails.
    /// Nothing in the blob can make this function panic; the memory it
    /// takes is bounded as the [type's documentation](ReadState#memory-and-untrusted-blobs)
    /// says.
    pub fn read_snapshot<R: Read>(reader: R) -> Result<ReadState, Error> {
        ReadOptions::new().read_snapshot(reader)
    }

    /// A state of `types`, sorted by name, read from a blob with `header`
    /// and `options`; `filtered` when the filter left out a type or field
    /// of the blob.
    pub(crate) fn new(
        header: BlobHeader,
        types: Box<[TypeState]>,
        options: ReadOptions,
        filtered: bool,
    ) -> Self {
        debug_assert!(types.is_sorted_by(|a, b| a.name() < b.name()));
        ReadState {
            inner: Arc::new(StateInner {
                types,
                tags: header.tags,
                randomized_tag: header.destination_randomized_tag,
                options,
                filtered,
                lineage: Arc::default(),
            }),
        }
    }

    /// The state a delta with `header` leads to from this one: `types`,
    /// sorted by name, and this state's options.
    pub(super) fn next(
        &self,
        header: BlobHeader,
        types: Box<[TypeState]>,
        lineage: Arc<Lineage>,
    ) -> Self {
        debug_assert!(types.is_sorted_by(|a, b| a.name() < b.name()));
        ReadState {
            inner: Arc::new(StateInner {
                types,
                tags: header.tags,
                randomized_tag: header.destination_randomized_tag,
                options: self.inner.options.clone(),
                filtered: self.inner.filtered,
                lineage,
            }),
        }
    }

    /// Whether a [`TypeFilter`] left something out: the snapshot this state
    /// descends from was read with a filter that left out one of its types,
    /// or a field of one of its object types. The state then lacks records,
    /// or values, of the data set, and a producer cannot continue its delta
    /// chain from it ([`WriteState::restore_from`](crate::write::WriteState::restore_from)
    /// refuses it). A filter that leaves out nothing the snapshot holds
    /// does not count. The states [`apply_delta`](ReadState::apply_delta)
    /// returns inherit the mark; types and fields that deltas add later are
    /// skipped by every state, filtered or not, as in Java.
    ///
    /// ```
    /// use hollow_native::read::{ReadOptions, ReadState, TypeFilter};
    ///
    /// # let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/edge-dedup-snapshot-1.blob");
    /// let snapshot = std::fs::read(path)?;
    /// assert!(!ReadState::read_snapshot(&snapshot[..])?.is_filtered());
    /// let movies_only = ReadOptions::new().filter(TypeFilter::new().exclude_all().include("Movie"));
    /// assert!(movies_only.read_snapshot(&snapshot[..])?.is_filtered());
    /// // A filter that leaves out nothing the snapshot holds.
    /// let nothing = ReadOptions::new().filter(TypeFilter::new().exclude("Absent"));
    /// assert!(!nothing.read_snapshot(&snapshot[..])?.is_filtered());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn is_filtered(&self) -> bool {
        self.inner.filtered
    }

    /// The state's lineage node.
    pub(super) fn lineage(&self) -> &Arc<Lineage> {
        &self.inner.lineage
    }

    /// The state of no types, which a consumer holds before it loads
    /// anything. It is also [`ReadState::default`]. Its
    /// [randomized tag](ReadState::randomized_tag) is 0, as Java's empty
    /// state engine's is.
    pub fn empty() -> ReadState {
        ReadState {
            inner: Arc::new(StateInner::default()),
        }
    }

    /// Applies a delta or reverse delta blob and returns the state it leads
    /// to. Java's `HollowBlobReader.applyDelta`, without changing `self`.
    ///
    /// The delta must start from this state: its origin tag must be this
    /// state's [`randomized_tag`](ReadState::randomized_tag). Forward and
    /// reverse deltas are applied alike. The new state shares, through
    /// [`Arc`], every type and shard the delta does not change, keeps the
    /// [`ReadOptions`] this state was read with (its filter stays in force,
    /// for types and fields), and skips the types this state does not hold.
    ///
    /// Work is spread over up to [`ReadOptions::max_threads`] threads, the
    /// calling one included.
    ///
    /// # Errors
    ///
    /// - [`Error::DeltaMismatch`] when the delta starts from another state;
    ///   nothing is read past the blob's header.
    /// - [`Error::Decode`] when the blob is truncated or corrupt, declares
    ///   a type whose max ordinal is above the limit
    ///   ([`ReadOptions::max_ordinal`]), or the reader fails. The whole
    ///   blob is read and checked before anything is built. A delta
    ///   declares the next state's max ordinals (a delta may add a record
    ///   at any ordinal up to the limit), and with them its memory, as the
    ///   [type's documentation](ReadState#memory-and-untrusted-blobs) says;
    ///   memory the allocator refuses is a
    ///   [`DecodeError::Corrupt`](crate::blob::DecodeError::Corrupt) too,
    ///   rather than an abort.
    ///
    /// Either way `self` is unchanged, as it always is, and nothing of the
    /// partial work is visible anywhere.
    pub fn apply_delta<R: Read>(&self, reader: R) -> Result<ReadState, Error> {
        super::delta::apply_delta(self, reader)
    }

    /// The state of the type named `name`, or `None` when the state holds no
    /// such type (it is not in the data model, or a filter left it out).
    /// Java's `getTypeState`.
    ///
    /// The lookup is a binary search over the names; code that reads a
    /// type in a loop looks it up once.
    pub fn type_state(&self, name: &str) -> Option<&TypeState> {
        let types = &self.inner.types;
        types
            .binary_search_by(|t| t.name().cmp(name))
            .ok()
            .map(|i| &types[i])
    }

    /// The state of the object type named `name`, or `None` when the state
    /// holds no such type or it is of another kind: Java's cast of
    /// `getTypeState(name)` to `HollowObjectTypeReadState`. Absence is
    /// ordinary when reading (a filter or an older data model leaves a type
    /// out), hence an `Option`, where the write side's
    /// [`WriteState::object_type`](crate::write::WriteState::object_type)
    /// returns an error.
    pub fn object_type(&self, name: &str) -> Option<&Arc<ObjectState>> {
        self.type_state(name).and_then(TypeState::as_object)
    }

    /// The state of the list type named `name`, as
    /// [`object_type`](ReadState::object_type) does for objects.
    pub fn list_type(&self, name: &str) -> Option<&Arc<ListState>> {
        self.type_state(name).and_then(TypeState::as_list)
    }

    /// The state of the set type named `name`, as
    /// [`object_type`](ReadState::object_type) does for objects.
    pub fn set_type(&self, name: &str) -> Option<&Arc<SetState>> {
        self.type_state(name).and_then(TypeState::as_set)
    }

    /// The state of the map type named `name`, as
    /// [`object_type`](ReadState::object_type) does for objects.
    pub fn map_type(&self, name: &str) -> Option<&Arc<MapState>> {
        self.type_state(name).and_then(TypeState::as_map)
    }

    /// The states of every type, sorted by type name (Java's
    /// `getTypeStates`, in a defined order). Name order is the order
    /// Hollow's checksum folds types in, and the order of the parity
    /// suite's dumps.
    pub fn types(&self) -> &[TypeState] {
        &self.inner.types
    }

    /// The header tags of the last blob read or applied (Java's
    /// `getHeaderTags`): metadata the producer recorded, such as
    /// `hollow.blob.to.version` or `hollow.schema.hash`.
    pub fn header_tags(&self) -> &BTreeMap<String, String> {
        &self.inner.tags
    }

    /// The randomized tag that identifies this state (Java's
    /// `getCurrentRandomizedTag`): a delta applies to this state only if its
    /// header names this tag as its origin.
    pub fn randomized_tag(&self) -> i64 {
        self.inner.randomized_tag
    }

    /// The options the state was read with, which the states derived from
    /// it by deltas keep.
    pub(crate) fn options(&self) -> &ReadOptions {
        &self.inner.options
    }

    /// Hollow's checksum of the state: Java's
    /// `HollowChecksum.forStateEngineWithCommonSchemas(this, this).intValue()`,
    /// folded over every type in name order. It depends on ordinals: two
    /// states with the same checksum hold, with overwhelming likelihood, the
    /// same records at the same ordinals.
    ///
    /// Computing it reads every record: O(size of the state).
    ///
    /// ```
    /// # use hollow_native::read::ReadState;
    /// # let blob = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/edge-dedup-snapshot-1.blob"))?;
    /// let state = ReadState::read_snapshot(&blob[..])?;
    /// // What Java's HollowChecksum says of the same snapshot.
    /// assert_eq!(state.checksum(), -1_941_499_162);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn checksum(&self) -> i32 {
        super::checksum::checksum(self, self)
    }

    /// Hollow's checksum of the types and fields this state has in common
    /// with `other`: Java's
    /// `HollowChecksum.forStateEngineWithCommonSchemas(this, other)`. It is
    /// what a producer's integrity check compares when the data model
    /// changed between the two states.
    ///
    /// A type is covered when both states have it with the same kind: a
    /// list, set or map type when its schema is the same in both (element
    /// type, key and value types, hash key), an object type over the fields
    /// both have with the same type (a reference, to the same type). Java
    /// throws for the rest: a type of another kind in each state, a list,
    /// set or map whose schema differs, a field of another type in each.
    /// This method omits those types or fields. The producer's integrity
    /// check separately rejects changes to a shared collection's schema.
    pub fn checksum_with_common_schemas(&self, other: &ReadState) -> i32 {
        super::checksum::checksum(self, other)
    }

    /// The records removed and added between `ancestor` and this state,
    /// when this state was derived from `ancestor` by one or more deltas;
    /// `None` when it was not (another delta chain, a snapshot loaded in
    /// between, or `ancestor` is not older than this state).
    ///
    /// This is what Java's version holds compute (`HollowVersionDiff`) and
    /// what an index needs to update itself from one state to the next.
    /// The changes are net: an ordinal whose record was removed and whose
    /// ordinal was then reused is both removed (read it in `ancestor`) and
    /// added (read it in this state). Removed ordinals are ordinals of
    /// `ancestor`; added ordinals are ordinals of this state.
    ///
    /// It works because a state records the changes of the deltas applied
    /// after it for as long as it is alive (see [`ReadState`]): the cost is
    /// O(changed records), not O(size of the state).
    ///
    /// A state records one delta applied to it. Applying the same delta
    /// again leads to the same version, which shares that record. Applying
    /// another one replaces the record when no state derived through it is
    /// alive any more, and otherwise leaves the new state unrecorded: this
    /// method then returns `None` for it, never a wrong answer.
    pub fn changes_since(&self, ancestor: &ReadState) -> Option<StateChanges> {
        changes::changes_since(self, ancestor, |_| true)
    }

    /// [`changes_since`](ReadState::changes_since) for the types named
    /// `types` only: what an index needs, at the cost of the changes of the
    /// types it reads rather than of every type.
    pub(crate) fn changes_since_in<'n>(
        &self,
        ancestor: &ReadState,
        types: impl IntoIterator<Item = &'n str>,
    ) -> Option<StateChanges> {
        let mut types: Vec<&str> = types.into_iter().collect();
        types.sort_unstable();
        changes::changes_since(self, ancestor, |name| types.binary_search(&name).is_ok())
    }
}

impl Default for ReadState {
    /// [`ReadState::empty`].
    fn default() -> ReadState {
        ReadState::empty()
    }
}

impl fmt::Debug for ReadState {
    /// A summary: the randomized tag and each type's name, kind and record
    /// count. Records are not printed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadState")
            .field("randomized_tag", &self.inner.randomized_tag)
            .field("types", &self.inner.types)
            .finish()
    }
}

/// How a snapshot is read, and how the states derived from it by deltas
/// are: the type filter and a bound on threads.
///
/// Options are given once, when the snapshot is read
/// ([`ReadOptions::read_snapshot`]), and every state derived from it by
/// [`ReadState::apply_delta`] inherits them. A consumer takes them from
/// [`ConsumerBuilder::read_options`](crate::consumer::ConsumerBuilder::read_options)
/// (Java's `withTypeFilter` and `withFilterConfig`).
///
/// ```
/// use hollow_native::read::{ReadOptions, TypeFilter};
///
/// let options = ReadOptions::new()
///     .filter(TypeFilter::new().exclude_field_recursive("Movie", "tags"))
///     .max_threads(2);
/// # let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/edge-dedup-snapshot-1.blob");
/// let snapshot = std::fs::read(path)?;
/// let state = options.read_snapshot(&snapshot[..])?;
/// // Movie.tags leads to ListOfString and String, which Movie.title needs
/// // too: excluded recursively, they are gone.
/// assert!(state.list_type("ListOfString").is_none());
/// assert!(state.object_type("String").is_none());
/// let movies = state.object_type("Movie").ok_or("no Movie type")?;
/// assert!(movies.field_index("tags").is_some(), "excluded fields stay in the schema");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, Default)]
pub struct ReadOptions {
    filter: TypeFilter,
    max_threads: Option<usize>,
    max_ordinal: Option<u32>,
}

/// Java's limit on a type's max ordinal: its ordinal map holds 2^29
/// records.
const DEFAULT_MAX_ORDINAL: u32 = (1 << 29) - 1;
/// The limit when a blob's producer used Java's partitioned ordinal map:
/// ordinals are 31-bit.
const PARTITIONED_MAX_ORDINAL: u32 = i32::MAX as u32;

impl ReadOptions {
    /// The defaults: every type and field is kept, and work is spread over
    /// as many threads as [`std::thread::available_parallelism`] reports.
    pub fn new() -> ReadOptions {
        ReadOptions::default()
    }

    /// Keeps only the types and fields `filter` selects, in the snapshot and
    /// in every delta applied to the states derived from it.
    pub fn filter(mut self, filter: TypeFilter) -> ReadOptions {
        self.filter = filter;
        self
    }

    /// Spreads the work of applying a delta (types and shards are
    /// independent) over at most `n` threads, the calling thread included.
    /// `0` and `1` do all the work on the calling thread. Threads are
    /// scoped to the call: none outlives it, and no pool is kept. A
    /// snapshot is read on the calling thread: its data arrives as one
    /// stream, and reading it is bound by that stream.
    pub fn max_threads(mut self, n: usize) -> ReadOptions {
        self.max_threads = Some(n);
        self
    }

    /// Refuses any type whose max ordinal is above `limit`, in the snapshot
    /// and in every delta applied to the states derived from it (a
    /// [`Consumer`](crate::consumer::Consumer) reads with the options it
    /// was given, so it applies the limit to every blob it loads).
    ///
    /// A type's state takes memory for every ordinal up to its max ordinal,
    /// whether or not a record is there: a blob of a few dozen bytes can
    /// declare a type of 2^31 empty records, or a delta can add one record
    /// at a high ordinal, and the state then takes `max ordinal + 1` times
    /// the width of a record. The limit is the control for a consumer of a
    /// store it does not fully trust: lower it to what its data model
    /// needs.
    ///
    /// By default the limit is Java's, 2^29 - 1 (the most records Java's
    /// ordinal map holds), or 2^31 - 1 for a blob whose header tag
    /// [`PARTITIONED_ORDINAL_MAP`](crate::blob::header_tags::PARTITIONED_ORDINAL_MAP)
    /// is `true` (Java's partitioned ordinal map, the only producer of
    /// higher ordinals). A limit set here replaces both. A type above the
    /// limit is a [`DecodeError::MaxOrdinalLimit`](crate::blob::DecodeError::MaxOrdinalLimit).
    ///
    /// ```
    /// use hollow_native::read::ReadOptions;
    ///
    /// // A consumer whose largest type holds a few million records.
    /// let options = ReadOptions::new().max_ordinal(10_000_000);
    /// # let _ = options;
    /// ```
    pub fn max_ordinal(mut self, limit: u32) -> ReadOptions {
        self.max_ordinal = Some(limit);
        self
    }

    /// The highest max ordinal of a type these options accept from a blob
    /// whose header tags are `tags`.
    pub(crate) fn ordinal_limit(&self, tags: &BTreeMap<String, String>) -> u32 {
        self.max_ordinal
            .unwrap_or_else(|| match tags.get(header_tags::PARTITIONED_ORDINAL_MAP) {
                Some(v) if v == "true" => PARTITIONED_MAX_ORDINAL,
                _ => DEFAULT_MAX_ORDINAL,
            })
    }

    /// Reads a snapshot blob into a new state with these options: Java's
    /// `HollowBlobReader.readSnapshot` with a filter configured.
    ///
    /// # Errors
    ///
    /// As [`ReadState::read_snapshot`].
    pub fn read_snapshot<R: Read>(&self, reader: R) -> Result<ReadState, Error> {
        Ok(super::load::read_snapshot(reader, self)?)
    }

    /// The type filter.
    pub(crate) fn type_filter(&self) -> &TypeFilter {
        &self.filter
    }

    /// The bound on threads: [`max_threads`](ReadOptions::max_threads), or
    /// the available parallelism; at least 1.
    pub(crate) fn threads(&self) -> usize {
        self.max_threads
            .unwrap_or_else(super::parallel::default_threads)
            .max(1)
    }
}

/// The state of one type: its schema and records, in one variant per kind of
/// type. Java's `HollowTypeReadState` and its four subclasses.
///
/// Each variant holds its state in an [`Arc`]: cloning a `TypeState` is
/// cheap, and a type a delta did not change is the same allocation in both
/// states ([`TypeState::ptr_eq`]). The accessors common to every kind are
/// methods of this enum; the kind-specific reads are methods of the
/// variant's state.
#[derive(Clone, Debug)]
pub enum TypeState {
    /// An object type: records with named fields.
    Object(Arc<ObjectState>),
    /// A list type: ordered element ordinals.
    List(Arc<ListState>),
    /// A set type: distinct element ordinals in a hash table.
    Set(Arc<SetState>),
    /// A map type: key and value ordinals in a hash table.
    Map(Arc<MapState>),
}

impl TypeState {
    /// The type's name.
    pub fn name(&self) -> &str {
        self.schema().name()
    }

    /// The type's kind.
    pub fn kind(&self) -> SchemaKind {
        match self {
            TypeState::Object(_) => SchemaKind::Object,
            TypeState::List(_) => SchemaKind::List,
            TypeState::Set(_) => SchemaKind::Set,
            TypeState::Map(_) => SchemaKind::Map,
        }
    }

    /// The type's schema, without the fields a filter excluded (see
    /// [`TypeFilter`]). Java's `getSchema`.
    pub fn schema(&self) -> &Schema {
        match self {
            TypeState::Object(s) => s.any_schema(),
            TypeState::List(s) => s.coll().schema(),
            TypeState::Set(s) => s.coll().schema(),
            TypeState::Map(s) => s.coll().schema(),
        }
    }

    /// The ordinals that hold a record in this state (Java's
    /// `getPopulatedOrdinals`), in ascending order when iterated.
    pub fn populated_ordinals(&self) -> &OrdinalSet {
        match self {
            TypeState::Object(s) => s.populated_ordinals(),
            TypeState::List(s) => s.populated_ordinals(),
            TypeState::Set(s) => s.populated_ordinals(),
            TypeState::Map(s) => s.populated_ordinals(),
        }
    }

    /// The highest ordinal the type has room for (Java's `maxOrdinal`), or
    /// `None` when it has none. It may exceed the highest populated ordinal
    /// ([`OrdinalSet::last`]), never the reverse.
    pub fn max_ordinal(&self) -> Option<Ordinal> {
        match self {
            TypeState::Object(s) => s.max_ordinal(),
            TypeState::List(s) => s.max_ordinal(),
            TypeState::Set(s) => s.max_ordinal(),
            TypeState::Map(s) => s.max_ordinal(),
        }
    }

    /// The number of shards the type's records are split into (Java's
    /// `numShards`): a power of two. Shards are invisible when reading by
    /// ordinal; they bound the memory of applying a delta.
    pub fn shard_count(&self) -> u32 {
        match self {
            TypeState::Object(s) => s.shard_count(),
            TypeState::List(s) => s.shard_count(),
            TypeState::Set(s) => s.shard_count(),
            TypeState::Map(s) => s.shard_count(),
        }
    }

    /// Whether `self` and `other` are the same type state: the same
    /// allocation, which two states of one delta chain share when no delta
    /// between them changed the type. Indexes and other values derived from
    /// a type use it to skip work when a delta left the type alone. Two
    /// equal type states that are not the same allocation (loaded
    /// separately) compare false.
    pub fn ptr_eq(&self, other: &TypeState) -> bool {
        match (self, other) {
            (TypeState::Object(a), TypeState::Object(b)) => Arc::ptr_eq(a, b),
            (TypeState::List(a), TypeState::List(b)) => Arc::ptr_eq(a, b),
            (TypeState::Set(a), TypeState::Set(b)) => Arc::ptr_eq(a, b),
            (TypeState::Map(a), TypeState::Map(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// The object state, if this is an object type.
    pub fn as_object(&self) -> Option<&Arc<ObjectState>> {
        match self {
            TypeState::Object(state) => Some(state),
            _ => None,
        }
    }

    /// The list state, if this is a list type.
    pub fn as_list(&self) -> Option<&Arc<ListState>> {
        match self {
            TypeState::List(state) => Some(state),
            _ => None,
        }
    }

    /// The set state, if this is a set type.
    pub fn as_set(&self) -> Option<&Arc<SetState>> {
        match self {
            TypeState::Set(state) => Some(state),
            _ => None,
        }
    }

    /// The map state, if this is a map type.
    pub fn as_map(&self) -> Option<&Arc<MapState>> {
        match self {
            TypeState::Map(state) => Some(state),
            _ => None,
        }
    }
}
