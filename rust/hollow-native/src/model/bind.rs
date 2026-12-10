// SPDX-License-Identifier: Apache-2.0

//! Binding a model to a read state: the bound views handles read through.

use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use super::{Field, HollowType, ListRef, MapRef, Mode, SetRef};
use crate::read::{
    Column, ColumnType, ListState, MapState, ObjectState, Ordinal, OrdinalSet, SetState,
};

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
pub struct BindContext<'b> {
    inner: &'b mut BindInner,
}

/// The read state, the described model, the views bound so far by node
/// (type-erased `Arc`s), the previous version's views, and the current
/// node. Designed by the implementation.
pub(crate) struct BindInner {}

impl BindContext<'_> {
    /// Starts binding an object type: its fields follow, by position.
    pub fn object(&mut self) -> ObjectBind<'_> {
        todo!()
    }

    /// Binds a one-field type (the boxed scalars, `String`, `Date`, enums)
    /// to the column of its single field, read as `C`.
    pub fn one_field<C: ColumnType + ?Sized>(&mut self) -> BoxedView<C> {
        todo!()
    }

    /// Binds a list type of `T`, and `T`.
    pub fn list<T: HollowType>(&mut self) -> ListView<T> {
        todo!()
    }

    /// Binds a set type of `T`, and `T`.
    pub fn set<T: HollowType>(&mut self) -> SetView<T> {
        todo!()
    }

    /// Binds a map type from `K` to `V`, and `K` and `V`.
    pub fn map<K: HollowType, V: HollowType>(&mut self) -> MapView<K, V> {
        todo!()
    }
}

impl fmt::Debug for BindContext<'_> {
    /// The type being bound.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// Binding the fields of an object type ([`BindContext::object`]), by
/// position.
pub struct ObjectBind<'b> {
    inner: &'b mut BindInner,
}

impl ObjectBind<'_> {
    /// Binds the field at `position` (as described), of the Rust type `F`
    /// mapped in mode `M`: finds it by name in the state's schema, checks
    /// its type once, and binds the type it references.
    ///
    /// # Panics
    ///
    /// When `position` is not a position of the type: a derive bug.
    pub fn field<F: Field<M>, M: Mode>(&mut self, position: usize) -> F::View {
        todo!()
    }

    /// Ends the object type: its view, holding the type state and the
    /// fields' views (a tuple, in a derived type).
    pub fn finish<Fs: Send + Sync + 'static>(self, fields: Fs) -> ObjectView<Fs> {
        todo!()
    }
}

impl fmt::Debug for ObjectBind<'_> {
    /// The type being bound.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// Binding one field of an object type: what [`Field::bind`] is given.
pub struct FieldBind<'b> {
    inner: &'b mut BindInner,
}

impl FieldBind<'_> {
    /// The column of an inline field, read as `C`: `None` when the state's
    /// type has no field of that name, or holds it with another type, so
    /// that the field reads as null (Java's missing-field behaviour).
    pub fn inline<C: ColumnType + ?Sized>(&mut self) -> Option<Column<C>> {
        todo!()
    }

    /// The column of a reference field and the bound view of the type it
    /// references (`T`, under the name the model gave it).
    pub fn reference<T: HollowType>(&mut self) -> RefView<T::TypeView> {
        todo!()
    }

    /// As [`reference`](FieldBind::reference), for a `Vec<T>` mapped as a
    /// set.
    pub fn set_reference<T: HollowType>(&mut self) -> RefView<SetView<T>> {
        todo!()
    }

    /// As [`reference`](FieldBind::reference), for a `Vec<(K, V)>` mapped
    /// as a map.
    pub fn map_reference<K: HollowType, V: HollowType>(&mut self) -> RefView<MapView<K, V>> {
        todo!()
    }
}

impl fmt::Debug for FieldBind<'_> {
    /// The type and the field being bound.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// An object type bound to a read state: the type state (`None` when the
/// state does not hold it) and the bound views of its fields. The
/// [`TypeView`](HollowType::TypeView) of a derived struct, whose handle
/// reads field `i` through `fields().i`.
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
    pub fn fields(&self) -> &F {
        &self.fields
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
        todo!()
    }
}

/// A one-field type bound to a read state ([`BindContext::one_field`]): the
/// [`TypeView`](HollowType::TypeView) of the boxed scalars, `String`,
/// `Date` and enums.
pub struct BoxedView<C: ColumnType + ?Sized> {
    state: Option<Arc<ObjectState>>,
    value: Option<Column<C>>,
}

impl<C: ColumnType + ?Sized> BoxedView<C> {
    /// The single field of the record at `ordinal`: `None` when it is null,
    /// or the record or the field is not in the state.
    pub fn get(&self, ordinal: Ordinal) -> Option<C::Value<'_>> {
        todo!()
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
        todo!()
    }
}

/// A reference field bound to a read state ([`FieldBind::reference`]): its
/// column, and the bound view of the referenced type, shared.
pub struct RefView<V> {
    column: Option<Column<Ordinal>>,
    target: Arc<V>,
}

impl<V> RefView<V> {
    /// The ordinal the field of the record at `ordinal` refers to, with the
    /// referenced type's view to read it in; `None` when the field is null
    /// or not in the state.
    pub fn follow(&self, ordinal: Ordinal) -> Option<(&V, Ordinal)> {
        todo!()
    }

    /// The referenced type's view.
    pub fn target(&self) -> &V {
        &self.target
    }
}

impl<V> fmt::Debug for RefView<V> {
    /// The column.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

/// A list type bound to a read state: the
/// [`TypeView`](HollowType::TypeView) of `Vec<T>`.
pub struct ListView<T: HollowType> {
    state: Option<Arc<ListState>>,
    element: Arc<T::TypeView>,
}

impl<T: HollowType> ListView<T> {
    /// The list at `ordinal`, `None` when it holds no record.
    pub fn get(&self, ordinal: Ordinal) -> Option<ListRef<'_, T>> {
        todo!()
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
        todo!()
    }
}

/// A set type bound to a read state: the
/// [`TypeView`](HollowType::TypeView) of `HashSet<T>`, `BTreeSet<T>`, and
/// `Vec<T>` mapped as a set.
pub struct SetView<T: HollowType> {
    state: Option<Arc<SetState>>,
    element: Arc<T::TypeView>,
}

impl<T: HollowType> SetView<T> {
    /// The set at `ordinal`, `None` when it holds no record.
    pub fn get(&self, ordinal: Ordinal) -> Option<SetRef<'_, T>> {
        todo!()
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
        todo!()
    }
}

/// A map type bound to a read state: the
/// [`TypeView`](HollowType::TypeView) of `HashMap<K, V>`, `BTreeMap<K, V>`,
/// and `Vec<(K, V)>` mapped as a map.
pub struct MapView<K: HollowType, V: HollowType> {
    state: Option<Arc<MapState>>,
    key: Arc<K::TypeView>,
    value: Arc<V::TypeView>,
    types: PhantomData<fn() -> (K, V)>,
}

impl<K: HollowType, V: HollowType> MapView<K, V> {
    /// The map at `ordinal`, `None` when it holds no record.
    pub fn get(&self, ordinal: Ordinal) -> Option<MapRef<'_, K, V>> {
        todo!()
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
        todo!()
    }
}
