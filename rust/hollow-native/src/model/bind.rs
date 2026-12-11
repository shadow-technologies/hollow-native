// SPDX-License-Identifier: Apache-2.0

//! Binding a model to a read state: the bound views handles read through.
//!
//! Binding walks the described model from the root, calling each type's
//! [`HollowType::bind`] once per node: it finds the type's state in the read
//! state by name, and each field's position in that state's schema, once.
//! Every bound view is kept, type-erased, in one slot per node, so that a
//! type referenced from many places is bound once and shared, and so that
//! the next version's binding can take over the views of the types that did
//! not change.

use std::any::Any;
use std::collections::HashMap;
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use super::describe::{Described, Shape};
use super::{Field, HollowEnum, HollowType, ListRef, MapRef, Mode, SetRef};
use crate::read::{
    ColumnType, HollowStr, ListRecord, ListState, MapRecord, MapState, ObjectRecord, ObjectState,
    Ordinal, OrdinalSet, ReadState, SetRecord, SetState, reads_as,
};
use crate::schema::FieldType;

/// A bound view, type-erased.
type AnyView = Arc<dyn Any + Send + Sync>;

/// The views of one binding, one slot per node of the model; a node not
/// reached from the root has none.
pub(crate) struct BoundViews {
    slots: Box<[Option<AnyView>]>,
}

/// Whether a node's previous view can be kept for the next state.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reuse {
    Unknown,
    Yes,
    No,
}

/// The read state, the described model, the views bound so far by node,
/// and the previous version's state and views when updating.
pub(crate) struct BindInner {
    state: ReadState,
    model: Arc<Described>,
    slots: Vec<Option<AnyView>>,
    previous: Option<(ReadState, Arc<BoundViews>)>,
    reuse: Vec<Reuse>,
}

/// Binds the model to `state`, reusing what `previous` (an earlier state and
/// its views) bound for every type whose state, and whose referenced types'
/// states, are the same in `state`. Returns the root's view and all views.
pub(crate) fn bind_root<T: HollowType>(
    model: &Arc<Described>,
    state: &ReadState,
    previous: Option<(&ReadState, &Arc<BoundViews>)>,
) -> (Arc<T::TypeView>, Arc<BoundViews>) {
    let nodes = model.nodes.len();
    let mut inner = BindInner {
        state: state.clone(),
        model: Arc::clone(model),
        slots: vec![None; nodes],
        previous: previous.map(|(s, v)| (s.clone(), Arc::clone(v))),
        reuse: vec![Reuse::Unknown; nodes],
    };
    let root = inner.bind_node::<T>(model.root);
    let views = BoundViews {
        slots: inner.slots.into_boxed_slice(),
    };
    (root, Arc::new(views))
}

impl BindInner {
    /// The view of `node`, as `T` binds it: bound already, kept from the
    /// previous version, or bound now.
    fn bind_node<T: HollowType>(&mut self, node: usize) -> Arc<T::TypeView> {
        if self.slots[node].is_none() {
            if self.reusable(node) {
                self.take_over(node);
            } else {
                let view = T::bind(&mut BindContext { inner: self, node });
                self.slots[node] = Some(Arc::new(view));
            }
        }
        let view = Arc::clone(self.slots[node].as_ref().expect("bound above"));
        view.downcast::<T::TypeView>().unwrap_or_else(|_| {
            panic!(
                "type {} is bound as {}, which does not follow its description",
                self.model.nodes[node].name,
                std::any::type_name::<T>()
            )
        })
    }

    /// Whether the previous version's view of `node` reads the same data in
    /// this state: its type state is the same (or absent from both), and so
    /// are those of every type it references.
    fn reusable(&mut self, node: usize) -> bool {
        match self.reuse[node] {
            Reuse::Yes => return true,
            Reuse::No => return false,
            Reuse::Unknown => {}
        }
        let same = match &self.previous {
            Some((previous, views)) if views.slots[node].is_some() => {
                let name = &self.model.nodes[node].name;
                match (previous.type_state(name), self.state.type_state(name)) {
                    (Some(a), Some(b)) => a.ptr_eq(b),
                    (None, None) => true,
                    _ => false,
                }
            }
            _ => false,
        };
        let model = Arc::clone(&self.model);
        let reusable = same
            && model.nodes[node]
                .shape
                .children()
                .collect::<Vec<_>>()
                .into_iter()
                .all(|child| self.reusable(child));
        self.reuse[node] = if reusable { Reuse::Yes } else { Reuse::No };
        reusable
    }

    /// Keeps the previous view of `node`, a reusable node, and of every node
    /// it reaches, so that the next update can keep them too.
    fn take_over(&mut self, node: usize) {
        if self.slots[node].is_some() {
            return;
        }
        let previous = &self.previous.as_ref().expect("reusable nodes have one").1;
        self.slots[node] = previous.slots[node].clone();
        let model = Arc::clone(&self.model);
        for child in model.nodes[node].shape.children() {
            self.take_over(child);
        }
    }

    /// The name of `node`'s type.
    fn name(&self, node: usize) -> &str {
        &self.model.nodes[node].name
    }

    /// The fields of the object node `node`.
    fn fields(&self, node: usize) -> &[super::describe::NodeField] {
        match &self.model.nodes[node].shape {
            Shape::Object { fields, .. } => fields,
            _ => panic!(
                "type {} is bound as an object type, which does not follow its description",
                self.name(node)
            ),
        }
    }

    /// The parts (element, or key and value) of the collection node `node`.
    fn parts(&self, node: usize) -> (usize, usize) {
        match self.model.nodes[node].shape {
            Shape::List { element } | Shape::Set { element } => (element, element),
            Shape::Map { key, value } => (key, value),
            _ => panic!(
                "type {} is bound as a collection, which does not follow its description",
                self.name(node)
            ),
        }
    }
}

/// The position of the field named `name` in `state`'s schema, if it is
/// there with the type `matches` accepts; [`ABSENT`] otherwise.
fn position(
    state: Option<&Arc<ObjectState>>,
    name: &str,
    matches: impl FnOnce(&FieldType) -> bool,
) -> usize {
    let Some(state) = state else {
        return ABSENT;
    };
    let fields = state.schema().fields();
    match fields.iter().position(|f| f.name() == name) {
        Some(i) if matches(fields[i].field_type()) => i,
        _ => ABSENT,
    }
}

/// The items of `inner`, if there is one: `Option::into_iter().flatten()`
/// without the state `Flatten` keeps to iterate from both ends, which the
/// typed scan measurably paid for in every iteration of every type and
/// collection (`bench --workload read-all-typed`).
#[inline]
pub(crate) fn maybe<I: Iterator>(mut inner: Option<I>) -> impl Iterator<Item = I::Item> {
    std::iter::from_fn(move || inner.as_mut()?.next())
}

/// The position of a field the state does not hold: no schema has that
/// many fields, so a read at it finds no field and returns `None`.
const ABSENT: usize = usize::MAX;

/// Binding one type of a model to a read state: what [`HollowType::bind`]
/// is given.
///
/// It knows the Hollow type the Rust type maps to here (from the described
/// model) and its state in the read state, if the state holds it, and keeps
/// the views already bound, so that a type referenced from many places is
/// bound once and shared ([`Arc`]). When a [`View`](super::View) is updated
/// to the next version, a type whose state, and whose referenced types'
/// states, did not change keeps its previous view, and `bind` is not
/// called for it. Exactly one of [`object`](BindContext::object),
/// [`one_field`](BindContext::one_field), [`list`](BindContext::list),
/// [`set`](BindContext::set) and [`map`](BindContext::map) is called.
///
/// # Panics
///
/// Its methods panic when they do not follow the type's description (a
/// type described as a list bound as an object): a bug in a hand-written
/// implementation, never in derived code.
pub struct BindContext<'b> {
    inner: &'b mut BindInner,
    node: usize,
}

impl BindContext<'_> {
    /// Starts binding an object type: its fields follow, by position.
    pub fn object(&mut self) -> ObjectBind<'_> {
        self.inner.fields(self.node);
        let state = self
            .inner
            .state
            .object_type(self.inner.name(self.node))
            .cloned();
        ObjectBind {
            inner: self.inner,
            node: self.node,
            state,
            by_name: None,
        }
    }

    /// Binds a one-field type (the boxed scalars, `String`, `Date`, enums)
    /// to the column of its single field, read as `C`.
    pub fn one_field<C: ColumnType + ?Sized>(&mut self) -> BoxedView<C> {
        let field = &self.inner.fields(self.node)[0].name;
        let state = self
            .inner
            .state
            .object_type(self.inner.name(self.node))
            .cloned();
        let value = position(state.as_ref(), field, reads_as::<C>);
        BoxedView {
            state,
            value,
            value_type: PhantomData,
        }
    }

    /// Binds an enum type: the column of its `_name`, and each record's
    /// variant of `E`, looked up once here (an enum type has a record per
    /// name), so that reading a variant is an array lookup.
    pub fn enumeration<E: HollowEnum>(&mut self) -> EnumView {
        let names = self.one_field::<str>();
        let variants = Variants::of::<E>(&names);
        EnumView { names, variants }
    }

    /// Binds a list type of `T`, and `T`. The state's type binds only if
    /// its elements are of the type the model names: a list of another
    /// type reads as absent, as a field of another type does.
    pub fn list<T: HollowType>(&mut self) -> ListView<T> {
        let (element, _) = self.inner.parts(self.node);
        let state = self
            .inner
            .state
            .list_type(self.inner.name(self.node))
            .filter(|s| s.schema().element_type() == self.inner.name(element))
            .cloned();
        ListView {
            state,
            element: self.inner.bind_node::<T>(element),
        }
    }

    /// Binds a set type of `T`, and `T`, as [`list`](BindContext::list)
    /// does: a set of another element type reads as absent.
    pub fn set<T: HollowType>(&mut self) -> SetView<T> {
        let (element, _) = self.inner.parts(self.node);
        let state = self
            .inner
            .state
            .set_type(self.inner.name(self.node))
            .filter(|s| s.schema().element_type() == self.inner.name(element))
            .cloned();
        SetView {
            state,
            element: self.inner.bind_node::<T>(element),
        }
    }

    /// Binds a map type from `K` to `V`, and `K` and `V`, as
    /// [`list`](BindContext::list) does: a map of other key or value types
    /// reads as absent.
    pub fn map<K: HollowType, V: HollowType>(&mut self) -> MapView<K, V> {
        let (key, value) = self.inner.parts(self.node);
        let state = self
            .inner
            .state
            .map_type(self.inner.name(self.node))
            .filter(|s| {
                let schema = s.schema();
                schema.key_type() == self.inner.name(key)
                    && schema.value_type() == self.inner.name(value)
            })
            .cloned();
        MapView {
            state,
            key: self.inner.bind_node::<K>(key),
            value: self.inner.bind_node::<V>(value),
            types: PhantomData,
        }
    }
}

impl fmt::Debug for BindContext<'_> {
    /// The type being bound.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BindContext")
            .field("type_name", &self.inner.name(self.node))
            .finish()
    }
}

/// Binding the fields of an object type ([`BindContext::object`]), by
/// position.
pub struct ObjectBind<'b> {
    inner: &'b mut BindInner,
    node: usize,
    state: Option<Arc<ObjectState>>,
    /// The state's fields by name, built on the first field that is not
    /// at the model's position in a schema of more than
    /// [`SCAN_FIELDS`] fields.
    by_name: Option<HashMap<String, usize>>,
}

/// Up to this many fields, a field the state holds elsewhere than the
/// model is found by scanning the schema; above, through a map built once
/// per bound type, so that binding stays linear in the fields.
const SCAN_FIELDS: usize = 16;

impl ObjectBind<'_> {
    /// Binds the field at `position` (as described), of the Rust type `F`
    /// mapped in mode `M`: finds it by name in the state's schema, checks
    /// its type once, and binds the type it references.
    ///
    /// # Panics
    ///
    /// When `position` is not a position of the type: a derive bug.
    pub fn field<F: Field<M>, M: Mode>(&mut self, position: usize) -> F::View {
        assert!(
            position < self.inner.fields(self.node).len(),
            "type {} has no field at position {position}",
            self.inner.name(self.node)
        );
        let found = self.find(position);
        F::bind(&mut FieldBind {
            inner: self.inner,
            node: self.node,
            position,
            state: self.state.as_ref(),
            found,
        })
    }

    /// The position in the state's schema of the model's field at
    /// `position`: the same position when the schemas agree there (the
    /// state comes from the same model), found by name otherwise.
    fn find(&mut self, position: usize) -> Option<usize> {
        let fields = self.state.as_deref()?.schema().fields();
        let name = &self.inner.fields(self.node)[position].name;
        if fields.get(position).is_some_and(|f| f.name() == name) {
            return Some(position);
        }
        if fields.len() <= SCAN_FIELDS {
            return fields.iter().position(|f| f.name() == name);
        }
        let by_name = self.by_name.get_or_insert_with(|| {
            fields
                .iter()
                .enumerate()
                .map(|(i, f)| (f.name().to_owned(), i))
                .collect()
        });
        by_name.get(name.as_str()).copied()
    }

    /// Ends the object type: its view, holding the type state and the
    /// fields' views (a tuple, in a derived type).
    pub fn finish<Fs: Send + Sync + 'static>(self, fields: Fs) -> ObjectView<Fs> {
        ObjectView {
            state: self.state,
            fields,
        }
    }
}

impl fmt::Debug for ObjectBind<'_> {
    /// The type being bound.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ObjectBind")
            .field("type_name", &self.inner.name(self.node))
            .field("in_state", &self.state.is_some())
            .finish()
    }
}

/// Binding one field of an object type: what [`Field::bind`] is given.
pub struct FieldBind<'b> {
    inner: &'b mut BindInner,
    node: usize,
    position: usize,
    state: Option<&'b Arc<ObjectState>>,
    /// The field's position in the state's schema, if it holds the field.
    found: Option<usize>,
}

impl FieldBind<'_> {
    /// The field's Hollow name.
    fn name(&self) -> &str {
        &self.inner.fields(self.node)[self.position].name
    }

    /// An inline field, read as `C`: absent (always null) when the state's
    /// type has no field of that name, or holds it with another type
    /// (Java's missing-field behaviour).
    pub fn inline<C: ColumnType + ?Sized>(&mut self) -> InlineView<C> {
        InlineView {
            field: self.found_with(reads_as::<C>),
            value_type: PhantomData,
        }
    }

    /// The field's position in the state's schema, if it holds it with a
    /// type `matches` accepts; [`ABSENT`] otherwise.
    fn found_with(&self, matches: impl FnOnce(&FieldType) -> bool) -> usize {
        match (self.state, self.found) {
            (Some(state), Some(i)) if matches(state.schema().fields()[i].field_type()) => i,
            _ => ABSENT,
        }
    }

    /// A reference field and the bound view of the type it references
    /// (`T`, under the name the model gave it). The field is absent when
    /// the state's type has no field of that name, or has one that is not
    /// a reference to that type.
    ///
    /// # Panics
    ///
    /// When the field was described as inline: a bug in a hand-written
    /// [`Field`] implementation.
    pub fn reference<T: HollowType>(&mut self) -> RefView<T::TypeView> {
        let target = self.inner.fields(self.node)[self.position]
            .target
            .unwrap_or_else(|| {
                panic!(
                    "field {}.{} is bound as a reference but was described as inline",
                    self.inner.name(self.node),
                    self.name()
                )
            });
        let target_name = self.inner.name(target);
        let field = self.found_with(|t| t.referenced_type() == Some(target_name));
        RefView {
            field,
            target: self.inner.bind_node::<T>(target),
        }
    }
}

impl fmt::Debug for FieldBind<'_> {
    /// The type and the field being bound.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FieldBind")
            .field("type_name", &self.inner.name(self.node))
            .field("field", &self.name())
            .finish()
    }
}

/// An object type bound to a read state: the type state (`None` when the
/// state does not hold it) and the bound views of its fields. The
/// [`TypeView`](HollowType::TypeView) of a derived struct, whose handle
/// reads field `i` through `fields().i`, from the record
/// [`record`](ObjectView::record) locates.
pub struct ObjectView<F> {
    state: Option<Arc<ObjectState>>,
    fields: F,
}

impl<F> ObjectView<F> {
    /// The type state, `None` when the read state does not hold the type.
    pub fn state(&self) -> Option<&Arc<ObjectState>> {
        self.state.as_ref()
    }

    /// The fields' views, by position.
    #[inline]
    pub fn fields(&self) -> &F {
        &self.fields
    }

    /// The record at `ordinal`, not located yet: what a handle built from
    /// a reference holds ([`HollowType::get`]). A handle over a state that
    /// does not hold the type (filtered out, say) still has its ordinal,
    /// and its getters read `None`: Java's generated API returns an object
    /// for a reference to a missing type too.
    #[inline]
    pub fn at(&self, ordinal: Ordinal) -> RecordAt<'_> {
        RecordAt::Ordinal(ordinal)
    }

    /// Every record of the type, located, in ascending ordinal order: what
    /// a derived struct's [`HollowType::all`] hands out handles of.
    #[inline]
    pub fn all(&self) -> impl Iterator<Item = RecordAt<'_>> + '_ {
        maybe(self.state.as_deref().map(ObjectState::records)).map(RecordAt::Located)
    }

    /// The record `at` refers to, for its fields to be read ([`Field::get`]):
    /// as located, or located now; `None` when the state holds no record
    /// there, or does not hold the type.
    #[inline]
    pub fn record<'a>(&'a self, at: RecordAt<'a>) -> Option<ObjectRecord<'a>> {
        match at {
            RecordAt::Located(record) => Some(record),
            RecordAt::Ordinal(ordinal) => self.state.as_deref()?.record(ordinal),
        }
    }

    /// `at`, located: the record it refers to found once, so that reads of
    /// several of its fields do not each locate it (a handle from a
    /// reference holds an ordinal). `at` itself when it is located already,
    /// or holds no record.
    #[inline]
    pub fn locate<'a>(&'a self, at: RecordAt<'a>) -> RecordAt<'a> {
        match at {
            RecordAt::Ordinal(_) => self.record(at).map_or(at, RecordAt::Located),
            RecordAt::Located(_) => at,
        }
    }

    /// The ordinals of the type's records, `None` when the state does not
    /// hold the type.
    pub fn populated_ordinals(&self) -> Option<&OrdinalSet> {
        self.state.as_deref().map(ObjectState::populated_ordinals)
    }
}

impl<F> fmt::Debug for ObjectView<F> {
    /// The type state's summary.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ObjectView")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// Where a struct handle's record is: located once, by the iteration that
/// handed the handle out ([`ObjectView::all`]), so that every getter reads
/// its field with no other work; or an ordinal, from a reference, located
/// by each getter, so that following a reference reads nothing until a
/// field is read. `Copy`, three words.
#[derive(Clone, Copy, Debug)]
pub enum RecordAt<'a> {
    /// The located record.
    Located(ObjectRecord<'a>),
    /// The ordinal of a record not located yet.
    Ordinal(Ordinal),
}

impl RecordAt<'_> {
    /// The record's ordinal.
    #[inline]
    pub fn ordinal(self) -> Ordinal {
        match self {
            RecordAt::Located(record) => record.ordinal(),
            RecordAt::Ordinal(ordinal) => ordinal,
        }
    }
}

/// An inline field bound to a read state ([`FieldBind::inline`]): its
/// position in the state's schema, checked once to hold a field read as
/// `C`. The [`View`](Field::View) of a field stored in the record.
pub struct InlineView<C: ColumnType + ?Sized> {
    /// [`ABSENT`] when the state does not hold the field.
    field: usize,
    value_type: PhantomData<fn() -> *const C>,
}

impl<C: ColumnType + ?Sized> InlineView<C> {
    /// The field of `record`: `None` when it is null or the state does not
    /// hold the field.
    #[inline]
    pub fn get<'a>(&self, record: ObjectRecord<'a>) -> Option<C::Value<'a>> {
        record.read_as::<C>(self.field)
    }

    /// The field's position in the state's schema, `None` when the state
    /// does not hold it (or holds it with another type).
    pub fn position(&self) -> Option<usize> {
        (self.field != ABSENT).then_some(self.field)
    }
}

impl<C: ColumnType + ?Sized> fmt::Debug for InlineView<C> {
    /// The position.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InlineView")
            .field("position", &self.position())
            .finish()
    }
}

/// A one-field type bound to a read state ([`BindContext::one_field`]): the
/// [`TypeView`](HollowType::TypeView) of the boxed scalars, `String`,
/// `Date` and enums.
pub struct BoxedView<C: ColumnType + ?Sized> {
    state: Option<Arc<ObjectState>>,
    /// [`ABSENT`] when the state does not hold the field.
    value: usize,
    value_type: PhantomData<fn() -> *const C>,
}

impl<C: ColumnType + ?Sized> BoxedView<C> {
    /// The single field of the record at `ordinal`: `None` when it is null,
    /// or the record or the field is not in the state.
    #[inline]
    pub fn get(&self, ordinal: Ordinal) -> Option<C::Value<'_>> {
        self.state
            .as_deref()?
            .record(ordinal)?
            .read_as::<C>(self.value)
    }

    /// The non-null values of every record, in ascending ordinal order:
    /// what the one-field types' [`HollowType::all`] iterates.
    #[inline]
    pub fn values(&self) -> impl Iterator<Item = C::Value<'_>> + '_ {
        let value = self.value;
        maybe(self.state.as_deref().map(ObjectState::records))
            .filter_map(move |record| record.read_as::<C>(value))
    }

    /// The ordinals of the type's records, `None` when the state does not
    /// hold the type.
    pub fn populated_ordinals(&self) -> Option<&OrdinalSet> {
        self.state.as_deref().map(ObjectState::populated_ordinals)
    }
}

impl<C: ColumnType + ?Sized> fmt::Debug for BoxedView<C> {
    /// The type state's summary.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BoxedView")
            .field("state", &self.state)
            .field("in_state", &(self.value != ABSENT))
            .finish()
    }
}

/// An enum type bound to a read state ([`BindContext::enumeration`]): the
/// [`TypeView`](HollowType::TypeView) of a derived enum. It holds the
/// `_name` column and, for each record, the index of the variant its name
/// names, so that [`EnumRef::get`](super::EnumRef::get) is a lookup.
pub struct EnumView {
    names: BoxedView<str>,
    variants: Variants,
}

impl EnumView {
    /// The `_name` of the record at `ordinal`, `None` when it is null or
    /// there is no record.
    #[inline]
    pub fn name(&self, ordinal: Ordinal) -> Option<HollowStr<'_>> {
        self.names.get(ordinal)
    }

    /// The index (in [`HollowEnum::NAMES`]) of the variant the record at
    /// `ordinal` names; `None` when its name is null or names no variant,
    /// or there is no record.
    #[inline]
    pub fn variant(&self, ordinal: Ordinal) -> Option<usize> {
        self.variants.get(ordinal)
    }

    /// The ordinals of the type's records, `None` when the state does not
    /// hold the type.
    pub fn populated_ordinals(&self) -> Option<&OrdinalSet> {
        self.names.populated_ordinals()
    }
}

impl fmt::Debug for EnumView {
    /// The `_name` column's summary.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EnumView")
            .field("names", &self.names)
            .finish_non_exhaustive()
    }
}

/// The variant of each record of an enum type: one entry per ordinal up to
/// the last populated one (the variant's index plus one, 0 for none), or,
/// when the ordinals are much sparser than the records (a table sized by
/// the largest ordinal would then be large for the data), the populated
/// ordinals with their variants, sorted.
enum Variants {
    Dense(Box<[u32]>),
    Sparse(Box<[(Ordinal, u32)]>),
}

impl Variants {
    fn of<E: HollowEnum>(names: &BoxedView<str>) -> Variants {
        let Some(ordinals) = names.populated_ordinals() else {
            return Variants::Dense(Box::new([]));
        };
        let variant = |ordinal| {
            let name = names.get(ordinal)?;
            let index = E::NAMES.iter().position(|n| name == *n)?;
            u32::try_from(index + 1).ok()
        };
        let last = ordinals.last().map_or(0, |o| o as usize + 1);
        if last <= 4 * ordinals.len() + 64 {
            let mut table = vec![0; last];
            for ordinal in ordinals.iter() {
                table[ordinal as usize] = variant(ordinal).unwrap_or(0);
            }
            Variants::Dense(table.into_boxed_slice())
        } else {
            Variants::Sparse(
                ordinals
                    .iter()
                    .filter_map(|o| Some((o, variant(o)?)))
                    .collect(),
            )
        }
    }

    #[inline]
    fn get(&self, ordinal: Ordinal) -> Option<usize> {
        let entry = match self {
            Variants::Dense(table) => *table.get(ordinal as usize)?,
            Variants::Sparse(entries) => {
                let at = entries.binary_search_by_key(&ordinal, |e| e.0).ok()?;
                entries[at].1
            }
        };
        (entry as usize).checked_sub(1)
    }
}

/// A reference field bound to a read state ([`FieldBind::reference`]): its
/// position, and the bound view of the referenced type, shared.
pub struct RefView<V> {
    /// [`ABSENT`] when the state does not hold the field.
    field: usize,
    target: Arc<V>,
}

impl<V> RefView<V> {
    /// The ordinal the field of `record` refers to, with the referenced
    /// type's view to read it in; `None` when the field is null or not in
    /// the state.
    #[inline]
    pub fn follow(&self, record: ObjectRecord<'_>) -> Option<(&V, Ordinal)> {
        let ordinal = record.read_as::<Ordinal>(self.field)?;
        Some((&self.target, ordinal))
    }

    /// The record the field of `record` refers to, read as `T` (whose bound
    /// view this is): what a reference field's [`Field::get`] returns.
    #[inline]
    pub fn get<'a, T>(&'a self, record: ObjectRecord<'a>) -> Option<T::Value<'a>>
    where
        T: HollowType<TypeView = V>,
    {
        let (target, ordinal) = self.follow(record)?;
        T::get(target, ordinal)
    }

    /// The referenced type's view.
    pub fn target(&self) -> &V {
        &self.target
    }
}

impl<V> fmt::Debug for RefView<V> {
    /// The position.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefView")
            .field("position", &((self.field != ABSENT).then_some(self.field)))
            .finish_non_exhaustive()
    }
}

/// A list type bound to a read state: the
/// [`TypeView`](HollowType::TypeView) of `Vec<T>`.
pub struct ListView<T: HollowType> {
    state: Option<Arc<ListState>>,
    element: Arc<T::TypeView>,
}

impl<T: HollowType> ListView<T> {
    /// The list at `ordinal`: a handle that locates the record when it is
    /// read, and reads as empty when `ordinal` holds none or the state does
    /// not hold the type (its ordinal is still the reference's).
    #[inline]
    pub fn get(&self, ordinal: Ordinal) -> ListRef<'_, T> {
        ListRef::new(self, ordinal)
    }

    /// Every list of the type, located, in ascending ordinal order.
    #[inline]
    pub(crate) fn all(&self) -> impl Iterator<Item = ListRef<'_, T>> + '_ {
        maybe(self.state.as_deref().map(ListState::records))
            .map(move |record| ListRef::located(self, record))
    }

    /// The record at `ordinal`, `None` when it holds none.
    #[inline]
    pub(crate) fn record(&self, ordinal: Ordinal) -> Option<ListRecord<'_>> {
        self.state.as_deref()?.record(ordinal)
    }

    /// The element type's view.
    #[inline]
    pub(crate) fn element(&self) -> &T::TypeView {
        &self.element
    }

    /// The element type's name in the state, for an error (`T`'s default
    /// name when the state does not hold the list type, and so no
    /// element).
    pub(crate) fn element_type(&self) -> String {
        self.state.as_deref().map_or_else(
            || T::type_name().into_owned(),
            |s| s.schema().element_type().to_owned(),
        )
    }

    /// The ordinals of the type's records, `None` when the state does not
    /// hold the type.
    pub fn populated_ordinals(&self) -> Option<&OrdinalSet> {
        self.state.as_deref().map(ListState::populated_ordinals)
    }
}

impl<T: HollowType> fmt::Debug for ListView<T> {
    /// The type state's summary.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ListView")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// A set type bound to a read state: the
/// [`TypeView`](HollowType::TypeView) of `HashSet<T>`, `BTreeSet<T>` and
/// [`SetOf<T>`](super::SetOf).
pub struct SetView<T: HollowType> {
    state: Option<Arc<SetState>>,
    element: Arc<T::TypeView>,
}

impl<T: HollowType> SetView<T> {
    /// The set at `ordinal`: a handle that locates the record when it is
    /// read, and reads as empty when `ordinal` holds none or the state does
    /// not hold the type (its ordinal is still the reference's).
    #[inline]
    pub fn get(&self, ordinal: Ordinal) -> SetRef<'_, T> {
        SetRef::new(self, ordinal)
    }

    /// Every set of the type, located, in ascending ordinal order.
    #[inline]
    pub(crate) fn all(&self) -> impl Iterator<Item = SetRef<'_, T>> + '_ {
        maybe(self.state.as_deref().map(SetState::records))
            .map(move |record| SetRef::located(self, record))
    }

    /// The record at `ordinal`, `None` when it holds none.
    #[inline]
    pub(crate) fn record(&self, ordinal: Ordinal) -> Option<SetRecord<'_>> {
        self.state.as_deref()?.record(ordinal)
    }

    /// The element type's view.
    #[inline]
    pub(crate) fn element(&self) -> &T::TypeView {
        &self.element
    }

    /// The element type's name in the state, as
    /// [`ListView::element_type`] gives it.
    pub(crate) fn element_type(&self) -> String {
        self.state.as_deref().map_or_else(
            || T::type_name().into_owned(),
            |s| s.schema().element_type().to_owned(),
        )
    }

    /// The ordinals of the type's records, `None` when the state does not
    /// hold the type.
    pub fn populated_ordinals(&self) -> Option<&OrdinalSet> {
        self.state.as_deref().map(SetState::populated_ordinals)
    }
}

impl<T: HollowType> fmt::Debug for SetView<T> {
    /// The type state's summary.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetView")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// A map type bound to a read state: the
/// [`TypeView`](HollowType::TypeView) of `HashMap<K, V>`, `BTreeMap<K, V>`
/// and [`MapOf<K, V>`](super::MapOf).
pub struct MapView<K: HollowType, V: HollowType> {
    state: Option<Arc<MapState>>,
    key: Arc<K::TypeView>,
    value: Arc<V::TypeView>,
    types: PhantomData<fn() -> (K, V)>,
}

impl<K: HollowType, V: HollowType> MapView<K, V> {
    /// The map at `ordinal`: a handle that locates the record when it is
    /// read, and reads as empty when `ordinal` holds none or the state does
    /// not hold the type (its ordinal is still the reference's).
    #[inline]
    pub fn get(&self, ordinal: Ordinal) -> MapRef<'_, K, V> {
        MapRef::new(self, ordinal)
    }

    /// Every map of the type, located, in ascending ordinal order.
    #[inline]
    pub(crate) fn all(&self) -> impl Iterator<Item = MapRef<'_, K, V>> + '_ {
        maybe(self.state.as_deref().map(MapState::records))
            .map(move |record| MapRef::located(self, record))
    }

    /// The record at `ordinal`, `None` when it holds none.
    #[inline]
    pub(crate) fn record(&self, ordinal: Ordinal) -> Option<MapRecord<'_>> {
        self.state.as_deref()?.record(ordinal)
    }

    /// The key type's view.
    #[inline]
    pub(crate) fn key(&self) -> &K::TypeView {
        &self.key
    }

    /// The value type's view.
    #[inline]
    pub(crate) fn value(&self) -> &V::TypeView {
        &self.value
    }

    /// The key type's name in the state, as [`ListView::element_type`]
    /// gives an element's.
    pub(crate) fn key_type(&self) -> String {
        self.state.as_deref().map_or_else(
            || K::type_name().into_owned(),
            |s| s.schema().key_type().to_owned(),
        )
    }

    /// The value type's name in the state.
    pub(crate) fn value_type(&self) -> String {
        self.state.as_deref().map_or_else(
            || V::type_name().into_owned(),
            |s| s.schema().value_type().to_owned(),
        )
    }

    /// The ordinals of the type's records, `None` when the state does not
    /// hold the type.
    pub fn populated_ordinals(&self) -> Option<&OrdinalSet> {
        self.state.as_deref().map(MapState::populated_ordinals)
    }
}

impl<K: HollowType, V: HollowType> fmt::Debug for MapView<K, V> {
    /// The type state's summary.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MapView")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}
