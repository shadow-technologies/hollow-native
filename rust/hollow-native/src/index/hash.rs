// SPDX-License-Identifier: Apache-2.0

//! The hash index: every record matching a key.
//!
//! Building the index walks, from every record of the queried type, the
//! *traversal tree* of its paths (Java's `HollowPreindexer`): each match
//! path splits after its last collection segment into a *base* path, which
//! the traversal binds to an ordinal, and object fields read from that
//! ordinal; the select path is all base. Every combination of bindings is a
//! match: the elements of a collection give one each, and the children of
//! a record or a map entry combine as a cross product, so that fields under
//! the same element match jointly and fields under different collections
//! independently.
//!
//! Matches are grouped by key. The index is four packed arrays: an
//! open-addressed table of groups by key hash, each group's
//! *representative* (the base ordinals of one of its matches, from which a
//! lookup reads the key to compare), each group's offset, and the selected
//! ordinals of every group, ascending and without duplicates.

use std::fmt;
use std::iter::FusedIterator;
use std::sync::Arc;

use super::table::{Packed, PackedMut, bits_for};
use super::value::{FieldReader, KEY_SEED, Mode, Query, Value, bucket_of, fold};
use super::{Error, Rebuild, Updatable, Update, object_type};
use crate::read::path::{self, KeyPath, PathRules, Segment, find_type};
use crate::read::{Key, Ordinal, ReadState, TypeState};
use crate::schema::FieldType;

/// Finds the records of an object type whose match fields equal a key, and
/// selects from each a record along a select path: Java's
/// `HollowHashIndex`.
///
/// The match paths may step into lists and sets (`element`) and maps
/// (`key`, `value`): `actors.element.actorId` matches a movie by any of its
/// actors' ids. Match paths under the same collection element are matched
/// together (both on one actor), paths under different collections
/// independently. Paths are never expanded: one that ends at a reference
/// matches the referenced ordinal.
///
/// A match returns the matching records ([`new`](HashIndex::new)), or the
/// records a select path reaches from them
/// ([`with_select`](HashIndex::with_select)): a path through references and
/// collections selects the records of the type it leads to
/// (`actors.element` selects actors from movies); a path that ends at a
/// value field selects the record holding the field. Each key returns each
/// selected ordinal once, in ascending order.
///
/// The index groups selected ordinals by key in packed tables and reads
/// key values from the state it holds ([`state`](HashIndex::state)), whose
/// ordinals it returns. It is immutable and `Send + Sync`; see the
/// [module](super) documentation for key conversions and nulls.
///
/// ```
/// use hollow_native::index::HashIndex;
/// use hollow_native::read::ReadState;
///
/// # let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/edge-dedup-snapshot-1.blob");
/// let state = ReadState::read_snapshot(std::fs::File::open(path)?)?;
/// // Movie @PrimaryKey(id) { long id; String title; ListOfString tags; }
/// let by_tag = HashIndex::new(&state, "Movie", ["tags.element.value"])?;
/// let movies = state.object_type("Movie").ok_or("no Movie type")?;
/// for movie in by_tag.find_matches("a") {
///     assert!(movies.read_long(movie, 0).is_some());
/// }
/// // Select the titles of the movies with a given id.
/// let titles = HashIndex::with_select(&state, "Movie", "title", ["id"])?;
/// assert_eq!(titles.find_matches(1i64).len(), 1);
/// assert!(titles.find_matches(99i64).is_empty());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use = "an index is immutable: updated returns the new index rather than changing this one"]
pub struct HashIndex {
    inner: HashInner,
}

/// The state an index reads, what it was asked for, and its tables.
struct HashInner {
    state: ReadState,
    shape: Arc<Shape>,
    table: Arc<Table>,
}

/// What the index was asked for: the same for every state it follows.
#[derive(Debug)]
struct Shape {
    type_name: String,
    select_path: String,
    match_paths: Box<[String]>,
    match_types: Box<[FieldType]>,
}

/// The paths bound to a state, and the tables of its matches. Shared by the
/// indexes of the states that hold the same type states; the tables are
/// also shared by the indexes of states that hold the same records in other
/// type states.
struct Table {
    plan: Plan,
    arrays: Arc<Arrays>,
}

/// The packed tables of an index's matches.
struct Arrays {
    /// Group + 1 per bucket; 0 is empty.
    buckets: Packed,
    size: u64,
    /// For group `g`, the representative's base ordinals at
    /// `g * plan.match_bases.len()`.
    reps: Packed,
    /// Group `g` selects `selects[offsets[g]..offsets[g + 1]]`.
    offsets: Packed,
    /// The selected ordinals, ascending within each group.
    selects: Packed,
    groups: u64,
}

/// The compiled form of an index's paths for one state.
struct Plan {
    /// The traversal tree; the root, the queried type, is node 0.
    nodes: Vec<Node>,
    /// The number of distinct base paths.
    bases: usize,
    /// The bases of the match fields, each once.
    match_bases: Vec<usize>,
    /// The match fields, in key order.
    fields: Vec<MatchField>,
    select_base: usize,
    /// Every base is the root: one match per record, which selects itself.
    flat: bool,
}

/// A node of the traversal tree: a type, the base bound at it, and the
/// nodes the paths lead to from it.
struct Node {
    state: TypeState,
    base: Option<usize>,
    /// Object nodes: the reference fields followed, and their nodes.
    refs: Vec<(usize, usize)>,
    /// List and set nodes.
    element: Option<usize>,
    /// Map nodes.
    key: Option<usize>,
    value: Option<usize>,
    /// The children by segment name.
    names: Vec<(String, usize)>,
}

impl Node {
    fn new(state: TypeState) -> Node {
        Node {
            state,
            base: None,
            refs: Vec::new(),
            element: None,
            key: None,
            value: None,
            names: Vec::new(),
        }
    }
}

/// A match field: what it reads from the ordinal bound to its base.
struct MatchField {
    /// The base's position in [`Plan::match_bases`].
    slot: usize,
    reader: FieldReader,
}

impl HashIndex {
    /// Indexes the object type `type_name` of `state` by `match_paths`: a
    /// match returns the matching records themselves (Java's
    /// `HollowHashIndex(engine, type, "", matchFields...)`). A match path
    /// `""` matches the record's own ordinal.
    ///
    /// O(records of the type, and of the collections the paths cross).
    ///
    /// # Errors
    ///
    /// [`Error::NoSuchType`], [`Error::NotAnObjectType`],
    /// [`Error::NoFieldPaths`] (no match path),
    /// [`Error::InvalidFieldPath`] (a match path does not resolve), or
    /// [`Error::TooManyMatches`].
    pub fn new<I>(state: &ReadState, type_name: &str, match_paths: I) -> Result<HashIndex, Error>
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        HashIndex::with_select(state, type_name, "", match_paths)
    }

    /// Indexes the object type `type_name` of `state` by `match_paths`,
    /// selecting along `select_path`: a match returns the records the path
    /// reaches from the matching ones (Java's `HollowHashIndex(engine,
    /// type, selectField, matchFields...)`). An empty select path selects
    /// the matching records, as [`new`](HashIndex::new) does.
    ///
    /// O(records of the type, and of the collections the paths cross).
    ///
    /// # Errors
    ///
    /// As [`new`](HashIndex::new); [`Error::InvalidFieldPath`] also when
    /// the select path does not resolve.
    pub fn with_select<I>(
        state: &ReadState,
        type_name: &str,
        select_path: &str,
        match_paths: I,
    ) -> Result<HashIndex, Error>
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        let match_paths: Box<[String]> = match_paths
            .into_iter()
            .map(|p| p.as_ref().to_owned())
            .collect();
        object_type(state, type_name)?;
        if match_paths.is_empty() {
            return Err(Error::NoFieldPaths);
        }
        let (plan, match_types) = Plan::compile(state, type_name, select_path, &match_paths)?;
        let shape = Arc::new(Shape {
            type_name: type_name.to_owned(),
            select_path: select_path.to_owned(),
            match_paths,
            match_types,
        });
        let table = Table::build(&shape, plan)?;
        Ok(HashIndex {
            inner: HashInner {
                state: state.clone(),
                shape,
                table: Arc::new(table),
            },
        })
    }

    /// The ordinals selected by the records whose match fields equal `key`,
    /// in match path order (Java's `findMatches`): empty when none matches,
    /// and when `key` cannot match (the wrong number of values, a value that
    /// does not convert).
    ///
    /// Values convert as [`KeyValue`](crate::read::KeyValue) documents. As
    /// in Java's hash index, NaN matches NaN and null `float` and `double`
    /// fields, a null `int`, `long` or reference matches `i32::MIN`,
    /// `i64::MIN` or -1, and [`Null`](crate::read::KeyValue::Null) matches
    /// nothing.
    ///
    /// O(1) expected, plus nothing per match: the result reads the index's
    /// table in place. No allocation for any key.
    #[inline]
    pub fn find_matches<K: Key>(&self, key: K) -> Matches<'_> {
        match self.inner.table.find(&key) {
            Some((start, len)) => Matches {
                index: Some(self),
                start,
                len,
            },
            None => Matches::default(),
        }
    }

    /// The state the index was built over (or updated to): the ordinals a
    /// lookup returns are ordinals of this state.
    pub fn state(&self) -> &ReadState {
        &self.inner.state
    }

    /// The queried object type's name (Java's `getType`).
    pub fn type_name(&self) -> &str {
        &self.inner.shape.type_name
    }

    /// The select path, `""` when the matching records are selected (Java's
    /// `getSelectField`).
    pub fn select_path(&self) -> &str {
        &self.inner.shape.select_path
    }

    /// The match paths, in key order (Java's `getMatchFields`).
    pub fn match_paths(&self) -> &[String] {
        &self.inner.shape.match_paths
    }

    /// The types of the match fields, in key order: the type of the field
    /// each path ends at, a reference for a path that ends at a reference or
    /// a collection element (or at the queried record, for `""`).
    pub fn match_field_types(&self) -> &[FieldType] {
        &self.inner.shape.match_types
    }

    /// The approximate memory the index holds, in bytes, excluding the
    /// state it reads (Java's `approxHeapFootprintInBytes`): its four
    /// tables.
    pub fn approx_heap_size(&self) -> usize {
        let t = &self.inner.table.arrays;
        t.buckets.heap_size() + t.reps.heap_size() + t.offsets.heap_size() + t.selects.heap_size()
    }

    /// The index over `next`, reusing what it can:
    ///
    /// - When the types the paths cross are the same type states in `next`
    ///   ([`TypeState::ptr_eq`]), the result shares this index's tables:
    ///   O(paths).
    /// - When they hold the same records ([`ReadState::changes_since`]
    ///   reports no change in them), the paths are bound to `next` again
    ///   and the tables shared: O(paths). A set or map type whose hash key
    ///   reads a type a delta changed is a new type state with the same
    ///   records, for example.
    /// - Otherwise it is rebuilt over `next`, as Java's listening hash
    ///   index rebuilds after every delta.
    ///
    /// # Errors
    ///
    /// The errors of [`HashIndex::new`] over `next`.
    pub fn updated(&self, next: &ReadState) -> Result<HashIndex, Error> {
        self.update(next).map(|(index, _)| index)
    }

    /// [`updated`](HashIndex::updated), and how it was done.
    pub(crate) fn update(&self, next: &ReadState) -> Result<(HashIndex, Update), Error> {
        let HashInner {
            state,
            shape,
            table,
        } = &self.inner;
        let index = |shape: &Arc<Shape>, table: Arc<Table>| HashIndex {
            inner: HashInner {
                state: next.clone(),
                shape: Arc::clone(shape),
                table,
            },
        };
        if table.plan.is_bound_to(next) {
            return Ok((index(shape, Arc::clone(table)), Update::Shared));
        }
        let (plan, match_types) = Plan::compile(
            next,
            &shape.type_name,
            &shape.select_path,
            &shape.match_paths,
        )?;
        let reason = if match_types != shape.match_types || !plan.reads_like(&table.plan) {
            Rebuild::KeyChanged
        } else {
            match next.changes_since_in(state, table.plan.types_read()) {
                None => Rebuild::Unrelated,
                Some(changes) if table.plan.types_read().all(|t| changes.get(t).is_none()) => {
                    let rebound = Table {
                        plan,
                        arrays: Arc::clone(&table.arrays),
                    };
                    return Ok((index(shape, Arc::new(rebound)), Update::Rebound));
                }
                Some(_) => Rebuild::Changed,
            }
        };
        let shape = if match_types == shape.match_types {
            Arc::clone(shape)
        } else {
            Arc::new(Shape {
                type_name: shape.type_name.clone(),
                select_path: shape.select_path.clone(),
                match_paths: shape.match_paths.clone(),
                match_types,
            })
        };
        let table = Table::build(&shape, plan)?;
        Ok((index(&shape, Arc::new(table)), Update::Rebuilt(reason)))
    }
}

impl Plan {
    /// Binds the index's paths to `state`, as Java's `HollowPreindexer`
    /// does; returns the plan and the match fields' types.
    fn compile(
        state: &ReadState,
        type_name: &str,
        select_path: &str,
        match_paths: &[String],
    ) -> Result<(Plan, Box<[FieldType]>), Error> {
        let root = object_type(state, type_name)?;
        let mut plan = Plan {
            nodes: vec![Node::new(TypeState::Object(Arc::clone(root)))],
            bases: 0,
            match_bases: Vec::new(),
            fields: Vec::new(),
            select_base: 0,
            flat: false,
        };
        let types = state.types();
        let invalid = |path: &str, reason: String| Error::InvalidFieldPath {
            type_name: type_name.to_owned(),
            path: path.to_owned(),
            reason,
        };
        let resolve = |path: &str| {
            path::resolve(types, type_name, path, PathRules::HASH_INDEX)
                .map_err(|e| invalid(path, e.reason().to_owned()))
        };
        // Each base path once, by its text.
        let mut base_paths: Vec<String> = Vec::new();
        let mut base_of = |plan: &mut Plan, path: &str, segments: &[Segment<'_>]| {
            let text = segments
                .iter()
                .map(Segment::name)
                .collect::<Vec<_>>()
                .join(".");
            if let Some(base) = base_paths.iter().position(|b| *b == text) {
                return Ok(base);
            }
            let node = plan.walk(types, segments).map_err(|r| invalid(path, r))?;
            let base = base_paths.len();
            base_paths.push(text);
            plan.nodes[node].base = Some(base);
            Ok(base)
        };
        let mut match_types = Vec::with_capacity(match_paths.len());
        for path in match_paths {
            let segments = resolve(path)?;
            let split = segments
                .iter()
                .rposition(|s| !s.is_field())
                .map_or(0, |i| i + 1);
            let base = base_of(&mut plan, path, &segments[..split])?;
            let slot = match plan.match_bases.iter().position(|&b| b == base) {
                Some(slot) => slot,
                None => {
                    plan.match_bases.push(base);
                    plan.match_bases.len() - 1
                }
            };
            let (reader, field_type) = if split == segments.len() {
                // The path ends at a collection element, or is the record.
                let node = plan
                    .nodes
                    .iter()
                    .find(|n| n.base == Some(base))
                    .map_or(type_name, |n| n.state.name());
                (
                    FieldReader::ordinal(),
                    FieldType::Reference(node.to_owned()),
                )
            } else {
                let key_path = KeyPath::new(&segments[split..])
                    .ok_or_else(|| invalid(path, "the path names no field".to_owned()))?;
                let field_type = key_path.field_type().clone();
                (FieldReader::new(key_path), field_type)
            };
            plan.fields.push(MatchField { slot, reader });
            match_types.push(field_type);
        }
        let mut segments = resolve(select_path)?;
        if segments.last().is_some_and(|s| s.leads_to().is_none()) {
            // A value field selects the record holding it.
            segments.pop();
        }
        plan.select_base = base_of(&mut plan, select_path, &segments)?;
        plan.bases = base_paths.len();
        plan.flat = plan.bases == 1 && plan.nodes[0].base == Some(0);
        Ok((plan, match_types.into_boxed_slice()))
    }

    /// The node a base path leads to from the root, adding nodes as needed;
    /// why not when a type it crosses is not in the state.
    fn walk(&mut self, types: &[TypeState], segments: &[Segment<'_>]) -> Result<usize, String> {
        let mut n = 0;
        for segment in segments {
            let name = segment.name();
            if let Some(&(_, child)) = self.nodes[n].names.iter().find(|(s, _)| s == name) {
                n = child;
                continue;
            }
            let Some(type_name) = segment.leads_to() else {
                return Err(format!("{name} is a value, which a path cannot step into"));
            };
            let Some(t) = find_type(types, type_name) else {
                return Err(format!("type {type_name} is not in the state"));
            };
            let child = self.nodes.len();
            self.nodes.push(Node::new(t.clone()));
            let node = &mut self.nodes[n];
            node.names.push((name.to_owned(), child));
            match segment {
                Segment::Field { index, .. } => node.refs.push((*index, child)),
                Segment::Element(_) => node.element = Some(child),
                Segment::MapKey(_) => node.key = Some(child),
                Segment::MapValue(_) => node.value = Some(child),
            }
            n = child;
        }
        Ok(n)
    }

    /// The names of the types the plan reads.
    fn types_read(&self) -> impl Iterator<Item = &str> {
        self.nodes.iter().map(|n| n.state.name()).chain(
            self.fields
                .iter()
                .filter_map(|f| f.reader.path())
                .flat_map(|p| p.states().map(|s| s.schema().name())),
        )
    }

    /// Whether `other` (bound to another state) crosses the same types
    /// along the same paths, binds its bases at the same nodes and reads
    /// the same fields: then the tables built with either fit both.
    fn reads_like(&self, other: &Plan) -> bool {
        let same_node = |a: &Node, b: &Node| {
            a.state.name() == b.state.name()
                && a.state.kind() == b.state.kind()
                && a.base == b.base
                && a.refs == b.refs
                && (a.element, a.key, a.value) == (b.element, b.key, b.value)
                && a.names == b.names
        };
        self.nodes.len() == other.nodes.len()
            && self
                .nodes
                .iter()
                .zip(&other.nodes)
                .all(|(a, b)| same_node(a, b))
            && (self.bases, self.select_base, self.flat)
                == (other.bases, other.select_base, other.flat)
            && self.match_bases == other.match_bases
            && self.fields.len() == other.fields.len()
            && self
                .fields
                .iter()
                .zip(&other.fields)
                .all(|(a, b)| a.slot == b.slot && a.reader.same_shape(&b.reader))
    }

    /// Whether `next` holds every type state the plan reads.
    fn is_bound_to(&self, next: &ReadState) -> bool {
        self.nodes.iter().all(|n| {
            next.type_state(n.state.name())
                .is_some_and(|t| t.ptr_eq(&n.state))
        }) && self
            .fields
            .iter()
            .all(|f| f.reader.path().is_none_or(|p| p.is_bound_to(next.types())))
    }

    /// Binds ordinal `o` at node `n` and calls `next` once for every
    /// combination of bindings of `n`'s subtree, as Java's
    /// `HollowIndexerTraversalNode` does: the elements of a collection each
    /// give their own combinations, the children of a record or a map entry
    /// combine as a cross product, and a null reference gives none.
    fn visit(
        &self,
        n: usize,
        o: Ordinal,
        row: &mut [Ordinal],
        next: &mut dyn FnMut(&mut [Ordinal]),
    ) {
        let node = &self.nodes[n];
        if let Some(base) = node.base {
            row[base] = o;
        }
        match &node.state {
            TypeState::Object(_) => self.visit_refs(n, o, 0, row, next),
            TypeState::List(list) => match node.element {
                None => next(row),
                Some(element) => {
                    for e in list.record(o).into_iter().flatten() {
                        self.visit(element, e, row, next);
                    }
                }
            },
            TypeState::Set(set) => match node.element {
                None => next(row),
                Some(element) => {
                    for e in set.record(o).into_iter().flatten() {
                        self.visit(element, e, row, next);
                    }
                }
            },
            TypeState::Map(map) => {
                if node.key.is_none() && node.value.is_none() {
                    next(row);
                    return;
                }
                for (k, v) in map.record(o).into_iter().flatten() {
                    match (node.key, node.value) {
                        (Some(key), Some(value)) => {
                            self.visit(key, k, row, &mut |row| self.visit(value, v, row, next));
                        }
                        (Some(key), None) => self.visit(key, k, row, next),
                        (None, Some(value)) => self.visit(value, v, row, next),
                        (None, None) => {}
                    }
                }
            }
        }
    }

    /// Follows the references of object node `n` from reference `i` on.
    fn visit_refs(
        &self,
        n: usize,
        o: Ordinal,
        i: usize,
        row: &mut [Ordinal],
        next: &mut dyn FnMut(&mut [Ordinal]),
    ) {
        let node = &self.nodes[n];
        let Some(&(field, child)) = node.refs.get(i) else {
            next(row);
            return;
        };
        let Some(target) = node.state.as_object().and_then(|s| s.read_ref(o, field)) else {
            return;
        };
        self.visit(child, target, row, &mut |row| {
            self.visit_refs(n, o, i + 1, row, next)
        });
    }
}

/// Groups matches by key while an index is built.
struct Groups<'p> {
    plan: &'p Plan,
    /// Open-addressed, a power of two of buckets: group + 1, 0 is empty.
    slots: Vec<u32>,
    hashes: Vec<u64>,
    /// `plan.match_bases.len()` base ordinals per group.
    reps: Vec<Ordinal>,
    /// `plan.fields.len()` key values per group, so that a match is
    /// compared with its group without reading the representative again.
    keys: Vec<Value<'p>>,
    /// The key of the match being grouped.
    values: Vec<Value<'p>>,
}

impl<'p> Groups<'p> {
    fn new(plan: &'p Plan) -> Groups<'p> {
        Groups {
            plan,
            slots: Vec::new(),
            hashes: Vec::new(),
            reps: Vec::new(),
            keys: Vec::new(),
            values: Vec::with_capacity(plan.fields.len()),
        }
    }

    /// The group of the match whose base ordinals are `row`, added if new;
    /// `None` when no lookup can find the match (a null `boolean`, `string`
    /// or `bytes` field, or a field behind a null reference).
    #[inline]
    fn group(&mut self, row: &[Ordinal]) -> Option<u32> {
        let plan = self.plan;
        self.values.clear();
        let mut h = KEY_SEED;
        for field in &plan.fields {
            let value = field.reader.read(row[plan.match_bases[field.slot]])?;
            if !value.is_matchable(field.reader.kind()) {
                return None;
            }
            h = fold(h, value.hash());
            self.values.push(value);
        }
        if self.hashes.len() * 2 >= self.slots.len() {
            self.grow();
        }
        let mask = self.slots.len() - 1;
        let fields = plan.fields.len();
        let mut b = h as usize & mask;
        loop {
            let slot = self.slots[b];
            if slot == 0 {
                let id = self.hashes.len() as u32;
                self.slots[b] = id + 1;
                self.hashes.push(h);
                self.reps
                    .extend(plan.match_bases.iter().map(|&base| row[base]));
                self.keys.extend_from_slice(&self.values);
                return Some(id);
            }
            let id = slot as usize - 1;
            if self.hashes[id] == h && self.keys[id * fields..(id + 1) * fields] == self.values[..]
            {
                return Some(id as u32);
            }
            b = (b + 1) & mask;
        }
    }

    fn grow(&mut self) {
        let size = (2 * self.slots.len()).max(64);
        self.slots = vec![0; size];
        let mask = size - 1;
        for (id, &h) in self.hashes.iter().enumerate() {
            let mut b = h as usize & mask;
            while self.slots[b] != 0 {
                b = (b + 1) & mask;
            }
            self.slots[b] = id as u32 + 1;
        }
    }
}

impl Table {
    /// Indexes the records of the plan's root.
    fn build(shape: &Shape, plan: Plan) -> Result<Table, Error> {
        let too_many = || Error::TooManyMatches {
            type_name: shape.type_name.clone(),
        };
        let root = plan.nodes[0].state.populated_ordinals();
        let mut groups = Groups::new(&plan);
        let mut group_of: Vec<u32> = Vec::with_capacity(root.len());
        let mut selected: Vec<Ordinal> = Vec::with_capacity(root.len());
        if plan.flat {
            let mut row = [0];
            for o in root {
                row[0] = o;
                if let Some(id) = groups.group(&row) {
                    group_of.push(id);
                    selected.push(o);
                }
            }
        } else {
            let mut row = vec![0; plan.bases];
            let mut full = false;
            for o in root {
                plan.visit(0, o, &mut row, &mut |row| {
                    if group_of.len() >= u32::MAX as usize {
                        full = true;
                    } else if let Some(id) = groups.group(row) {
                        group_of.push(id);
                        selected.push(row[plan.select_base]);
                    }
                });
                if full {
                    return Err(too_many());
                }
            }
        }
        if groups.hashes.len() >= u32::MAX as usize {
            return Err(too_many());
        }
        let Groups { hashes, reps, .. } = groups;
        Ok(Table::pack(plan, &hashes, &reps, &group_of, &selected))
    }

    /// Packs grouped matches into the index's tables.
    fn pack(
        plan: Plan,
        hashes: &[u64],
        reps: &[Ordinal],
        group_of: &[u32],
        selected: &[Ordinal],
    ) -> Table {
        let groups = hashes.len();
        // A counting sort of the selected ordinals by group, keeping their
        // order.
        let mut starts = vec![0u32; groups + 1];
        for &id in group_of {
            starts[id as usize + 1] += 1;
        }
        for id in 1..=groups {
            starts[id] += starts[id - 1];
        }
        let mut sorted = vec![0; selected.len()];
        let mut fill = starts[..groups].to_vec();
        for (&id, &o) in group_of.iter().zip(selected) {
            sorted[fill[id as usize] as usize] = o;
            fill[id as usize] += 1;
        }
        if !plan.flat {
            // A record can select the same ordinal several times, and in
            // any order: sort and deduplicate each group.
            let mut out = 0;
            for id in 0..groups {
                let (start, end) = (starts[id] as usize, starts[id + 1] as usize);
                sorted[start..end].sort_unstable();
                starts[id] = out as u32;
                let mut last = None;
                for i in start..end {
                    if last != Some(sorted[i]) {
                        last = Some(sorted[i]);
                        sorted[out] = sorted[i];
                        out += 1;
                    }
                }
            }
            starts[groups] = out as u32;
            sorted.truncate(out);
        }
        let size = groups as u64 * 10 / 7 + 1; // a load of at most 0.7, as Java's
        let mut buckets = PackedMut::new(size, bits_for(groups as u64));
        for (id, &h) in hashes.iter().enumerate() {
            let mut b = bucket_of(h, size);
            while buckets.get(b) != 0 {
                b += 1;
                if b == size {
                    b = 0;
                }
            }
            buckets.set(b, id as u64 + 1);
        }
        Table {
            arrays: Arc::new(Arrays {
                buckets: buckets.freeze(),
                size,
                reps: PackedMut::of(reps),
                offsets: PackedMut::of(&starts),
                selects: PackedMut::of(&sorted),
                groups: groups as u64,
            }),
            plan,
        }
    }

    /// Base ordinal `slot` of group `id`'s representative.
    #[inline]
    fn rep(&self, id: u64, slot: usize) -> Ordinal {
        self.arrays
            .reps
            .get(id * self.plan.match_bases.len() as u64 + slot as u64) as Ordinal
    }

    /// The selected ordinals of the group with key `key`, as their start in
    /// `selects` and their number.
    #[inline]
    fn find<K: Key + ?Sized>(&self, key: &K) -> Option<(u64, usize)> {
        let fields = &self.plan.fields;
        if key.field_count() != fields.len() {
            return None;
        }
        if let [field] = &fields[..] {
            // One field: the value is converted once.
            let query = Query::new(field.reader.kind(), key.field(0), Mode::Hash)?;
            return self.probe(fold(KEY_SEED, query.hash()), |id| {
                field
                    .reader
                    .read(self.rep(id, field.slot))
                    .is_some_and(|v| query.matches(&v))
            });
        }
        let mut h = KEY_SEED;
        for (i, field) in fields.iter().enumerate() {
            h = fold(
                h,
                Query::new(field.reader.kind(), key.field(i), Mode::Hash)?.hash(),
            );
        }
        self.probe(h, |id| {
            fields.iter().enumerate().all(|(i, field)| {
                let query = Query::new(field.reader.kind(), key.field(i), Mode::Hash);
                let value = field.reader.read(self.rep(id, field.slot));
                matches!((query, value), (Some(q), Some(v)) if q.matches(&v))
            })
        })
    }

    /// Probes the table from the bucket of hash `h` for the group `matches`
    /// accepts, visiting each bucket at most once.
    #[inline]
    fn probe(&self, h: u64, mut matches: impl FnMut(u64) -> bool) -> Option<(u64, usize)> {
        let a = &*self.arrays;
        let mut b = bucket_of(h, a.size);
        for _ in 0..a.size {
            let slot = a.buckets.get(b);
            if slot == 0 {
                return None;
            }
            let id = slot - 1;
            if id < a.groups && matches(id) {
                let start = a.offsets.get(id);
                let end = a.offsets.get(id + 1);
                return Some((start, end.saturating_sub(start) as usize));
            }
            b += 1;
            if b == a.size {
                b = 0;
            }
        }
        None
    }
}

impl HashIndex {
    /// Whether the two indexes share their tables.
    #[cfg(test)]
    pub(super) fn shares_table_with(&self, other: &HashIndex) -> bool {
        Arc::ptr_eq(&self.inner.table, &other.inner.table)
    }
}

impl Updatable for HashIndex {
    fn updated(&self, next: &ReadState) -> Result<HashIndex, Error> {
        HashIndex::updated(self, next)
    }
}

impl fmt::Debug for HashIndex {
    /// The type, the select and match paths, and the number of keys.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HashIndex")
            .field("type_name", &self.inner.shape.type_name)
            .field("select_path", &self.inner.shape.select_path)
            .field("match_paths", &self.inner.shape.match_paths)
            .field("keys", &self.inner.table.arrays.groups)
            .finish()
    }
}

/// The result of a [`HashIndex`] lookup (Java's `HollowHashIndexResult`):
/// the selected ordinals, ascending, read in place from the index. They are
/// ordinals of the index's [`state`](HashIndex::state). The default value is
/// an empty result.
#[derive(Clone, Copy, Default)]
pub struct Matches<'a> {
    index: Option<&'a HashIndex>,
    start: u64,
    len: usize,
}

impl<'a> Matches<'a> {
    /// The number of ordinals (Java's `numResults`).
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether nothing matched.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The ordinal at `index`, or `None` when `index` is not below
    /// [`len`](Matches::len).
    #[inline]
    pub fn get(&self, index: usize) -> Option<Ordinal> {
        let arrays = &self.index?.inner.table.arrays;
        (index < self.len).then(|| arrays.selects.get(self.start + index as u64) as Ordinal)
    }

    /// Whether `ordinal` was selected (Java's `contains`). O(log len): the
    /// ordinals are sorted.
    pub fn contains(&self, ordinal: Ordinal) -> bool {
        let (mut low, mut high) = (0, self.len);
        while low < high {
            let mid = low + (high - low) / 2;
            match self.get(mid) {
                Some(o) if o < ordinal => low = mid + 1,
                Some(o) if o > ordinal => high = mid,
                Some(_) => return true,
                None => return false,
            }
        }
        false
    }

    /// The ordinals, ascending.
    pub fn iter(&self) -> MatchIter<'a> {
        MatchIter {
            matches: *self,
            front: 0,
            back: self.len,
        }
    }
}

impl<'a> IntoIterator for Matches<'a> {
    type Item = Ordinal;
    type IntoIter = MatchIter<'a>;

    fn into_iter(self) -> MatchIter<'a> {
        self.iter()
    }
}

impl fmt::Debug for Matches<'_> {
    /// The ordinals.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(*self).finish()
    }
}

/// The ordinals of a [`Matches`], ascending, from either end. It allocates
/// nothing.
#[derive(Clone, Debug)]
pub struct MatchIter<'a> {
    matches: Matches<'a>,
    front: usize,
    back: usize,
}

impl Iterator for MatchIter<'_> {
    type Item = Ordinal;

    #[inline]
    fn next(&mut self) -> Option<Ordinal> {
        if self.front == self.back {
            return None;
        }
        self.front += 1;
        self.matches.get(self.front - 1)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.back - self.front;
        (n, Some(n))
    }

    // Fold the unconsumed range, including after next_back.
    #[inline]
    fn fold<B, F>(self, init: B, mut f: F) -> B
    where
        F: FnMut(B, Ordinal) -> B,
    {
        let Some(index) = self.matches.index else {
            return init;
        };
        let selects = &index.inner.table.arrays.selects;
        let start = self.matches.start + self.front as u64;
        let len = self.back - self.front;
        match len {
            0 => return init,
            1 => return f(init, selects.get(start) as Ordinal),
            _ => {}
        }
        selects.fold_ordinals(start, len, init, |acc, o| f(acc, o as Ordinal))
    }
}

impl DoubleEndedIterator for MatchIter<'_> {
    #[inline]
    fn next_back(&mut self) -> Option<Ordinal> {
        if self.front == self.back {
            return None;
        }
        self.back -= 1;
        self.matches.get(self.back)
    }
}

impl ExactSizeIterator for MatchIter<'_> {}

impl FusedIterator for MatchIter<'_> {}
