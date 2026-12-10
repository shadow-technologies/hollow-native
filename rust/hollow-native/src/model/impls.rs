// SPDX-License-Identifier: Apache-2.0

//! The mapping of the standard library's types: scalars, strings, bytes,
//! `SystemTime`, `Option`, `Box`, `Arc` and the collections.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{BuildHasher, Hash};
use std::sync::Arc;
use std::time::SystemTime;

use super::{
    AddContext, BindContext, BoxedView, Describe, Error, Field, FieldBind, FieldDescribe,
    FieldWriter, HollowType, Inline, KeyField, ListRef, ListView, Map, MapRef, MapView, Mode,
    RefView, Set, SetRef, SetView, Standard,
};
use crate::read::{Column, HollowStr, Ordinal, OrdinalSet};
use crate::schema::FieldType;
use crate::write;

// -------------------------------------------------------------------- //
// Scalars

/// Implements, for each scalar type: `HollowType` (its boxed type, `$boxed
/// { $field value; }`, read as the column type `$col`), `Field` and
/// `Field<Inline>` (an inline field), `Field<Inline>` for its `Option` (a
/// nullable inline field; `Field` for the `Option` is the blanket nullable
/// reference), and `KeyField`.
macro_rules! scalars {
    ($($ty:ty => $boxed:literal, $field:expr, $col:ty;)*) => {$(
        impl HollowType for $ty {
            type TypeView = BoxedView<$col>;
            type Value<'a> = $col;

            fn type_name() -> Cow<'static, str> {
                Cow::Borrowed($boxed)
            }

            fn describe(cx: &mut Describe<'_>) -> Result<(), Error> {
                cx.one_field("value", $field)
            }

            fn add(&self, cx: &mut AddContext<'_, '_>) -> Result<Ordinal, write::Error> {
                let mut record = cx.object()?;
                Field::<Standard>::write(self, &mut record.field(0))?;
                record.add()
            }

            fn bind(cx: &mut BindContext<'_>) -> BoxedView<$col> {
                cx.one_field()
            }

            fn populated_ordinals(view: &BoxedView<$col>) -> Option<&OrdinalSet> {
                view.populated_ordinals()
            }

            fn get(view: &BoxedView<$col>, ordinal: Ordinal) -> Option<$col> {
                view.get(ordinal)
            }

            fn read_owned(value: $col) -> Result<$ty, Error> {
                <$ty as Field>::read_owned(Some(value))
            }
        }

        inline_scalar!($ty, $field, $col);

        impl Field<Inline> for Option<$ty> {
            type View = Option<Column<$col>>;
            type Value<'a> = $col;

            fn describe(cx: &mut FieldDescribe<'_>) -> Result<(), Error> {
                cx.inline($field)
            }

            fn write(&self, out: &mut FieldWriter<'_, '_>) -> Result<(), write::Error> {
                match self {
                    Some(value) => Field::<Standard>::write(value, out),
                    None => {
                        out.set_null();
                        Ok(())
                    }
                }
            }

            fn bind(cx: &mut FieldBind<'_>) -> Option<Column<$col>> {
                cx.inline()
            }

            fn get(view: &Option<Column<$col>>, ordinal: Ordinal) -> Option<$col> {
                view.as_ref()?.get(ordinal)
            }

            fn read_owned(value: Option<$col>) -> Result<Option<$ty>, Error> {
                value.map(|v| <$ty as Field>::read_owned(Some(v))).transpose()
            }
        }
    )*};
}

/// Implements `Field`, `Field<Inline>` and `KeyField` for a scalar stored
/// inline, read as the column type `$col`.
macro_rules! inline_scalar {
    ($ty:ty, $field:expr, $col:ty) => {
        impl Field for $ty {
            type View = Option<Column<$col>>;
            type Value<'a> = $col;

            fn describe(cx: &mut FieldDescribe<'_>) -> Result<(), Error> {
                cx.inline($field)
            }

            fn write(&self, out: &mut FieldWriter<'_, '_>) -> Result<(), write::Error> {
                todo!()
            }

            fn bind(cx: &mut FieldBind<'_>) -> Option<Column<$col>> {
                cx.inline()
            }

            fn get(view: &Option<Column<$col>>, ordinal: Ordinal) -> Option<$col> {
                view.as_ref()?.get(ordinal)
            }

            /// Converts the stored value, with a range check for the types
            /// narrower than their field.
            fn read_owned(value: Option<$col>) -> Result<$ty, Error> {
                todo!()
            }
        }

        impl Field<Inline> for $ty {
            type View = Option<Column<$col>>;
            type Value<'a> = $col;

            fn describe(cx: &mut FieldDescribe<'_>) -> Result<(), Error> {
                <$ty as Field>::describe(cx)
            }

            fn write(&self, out: &mut FieldWriter<'_, '_>) -> Result<(), write::Error> {
                <$ty as Field>::write(self, out)
            }

            fn bind(cx: &mut FieldBind<'_>) -> Option<Column<$col>> {
                <$ty as Field>::bind(cx)
            }

            fn get(view: &Option<Column<$col>>, ordinal: Ordinal) -> Option<$col> {
                <$ty as Field>::get(view, ordinal)
            }

            fn read_owned(value: Option<$col>) -> Result<$ty, Error> {
                <$ty as Field>::read_owned(value)
            }
        }

        impl KeyField for $ty {
            type Key<'k> = $col;
        }
    };
}

scalars! {
    bool => "Boolean", FieldType::Boolean, bool;
    i8 => "Byte", FieldType::Int, i32;
    i16 => "Short", FieldType::Int, i32;
    i32 => "Integer", FieldType::Int, i32;
    u16 => "Character", FieldType::Int, i32;
    i64 => "Long", FieldType::Long, i64;
    u32 => "Long", FieldType::Long, i64;
    u64 => "Long", FieldType::Long, i64;
    f32 => "Float", FieldType::Float, f32;
    f64 => "Double", FieldType::Double, f64;
}

// `u8` is an inline `int` field, and its `Option` a reference to `Integer`,
// as Go maps `uint8`; it is not a `HollowType`, so that `Vec<u8>` is
// `bytes` and not a list of `Integer`.
inline_scalar!(u8, FieldType::Int, i32);

impl Field for Option<u8> {
    type View = RefView<BoxedView<i32>>;
    type Value<'a> = i32;

    fn describe(cx: &mut FieldDescribe<'_>) -> Result<(), Error> {
        cx.reference::<i32>()
    }

    fn write(&self, out: &mut FieldWriter<'_, '_>) -> Result<(), write::Error> {
        match self {
            Some(value) => out.set_reference(|cx| i32::from(*value).add(cx)),
            None => {
                out.set_null();
                Ok(())
            }
        }
    }

    fn bind(cx: &mut FieldBind<'_>) -> RefView<BoxedView<i32>> {
        cx.reference::<i32>()
    }

    fn get(view: &RefView<BoxedView<i32>>, ordinal: Ordinal) -> Option<i32> {
        let (target, referenced) = view.follow(ordinal)?;
        target.get(referenced)
    }

    fn read_owned(value: Option<i32>) -> Result<Option<u8>, Error> {
        value
            .map(|v| <u8 as Field>::read_owned(Some(v)))
            .transpose()
    }
}

impl Field<Inline> for Option<u8> {
    type View = Option<Column<i32>>;
    type Value<'a> = i32;

    fn describe(cx: &mut FieldDescribe<'_>) -> Result<(), Error> {
        cx.inline(FieldType::Int)
    }

    fn write(&self, out: &mut FieldWriter<'_, '_>) -> Result<(), write::Error> {
        match self {
            Some(value) => Field::<Standard>::write(value, out),
            None => {
                out.set_null();
                Ok(())
            }
        }
    }

    fn bind(cx: &mut FieldBind<'_>) -> Option<Column<i32>> {
        cx.inline()
    }

    fn get(view: &Option<Column<i32>>, ordinal: Ordinal) -> Option<i32> {
        view.as_ref()?.get(ordinal)
    }

    fn read_owned(value: Option<i32>) -> Result<Option<u8>, Error> {
        value
            .map(|v| <u8 as Field>::read_owned(Some(v)))
            .transpose()
    }
}

// -------------------------------------------------------------------- //
// Strings and bytes

impl HollowType for String {
    type TypeView = BoxedView<str>;
    type Value<'a> = HollowStr<'a>;

    fn type_name() -> Cow<'static, str> {
        Cow::Borrowed("String")
    }

    fn describe(cx: &mut Describe<'_>) -> Result<(), Error> {
        cx.one_field("value", FieldType::String)
    }

    fn add(&self, cx: &mut AddContext<'_, '_>) -> Result<Ordinal, write::Error> {
        let mut record = cx.object()?;
        record.field(0).set_str(self);
        record.add()
    }

    fn bind(cx: &mut BindContext<'_>) -> BoxedView<str> {
        cx.one_field()
    }

    fn populated_ordinals(view: &BoxedView<str>) -> Option<&OrdinalSet> {
        view.populated_ordinals()
    }

    fn get(view: &BoxedView<str>, ordinal: Ordinal) -> Option<HollowStr<'_>> {
        view.get(ordinal)
    }

    /// Decodes the text; unpaired surrogates become U+FFFD (see
    /// [`HollowStr`]).
    fn read_owned(value: HollowStr<'_>) -> Result<String, Error> {
        Ok(String::from(value))
    }
}

/// A `String` field references the `String` type, as Java's does.
impl Field for String {
    type View = RefView<BoxedView<str>>;
    type Value<'a> = HollowStr<'a>;

    fn describe(cx: &mut FieldDescribe<'_>) -> Result<(), Error> {
        cx.reference::<String>()
    }

    fn write(&self, out: &mut FieldWriter<'_, '_>) -> Result<(), write::Error> {
        out.set_reference(|cx| self.add(cx))
    }

    fn bind(cx: &mut FieldBind<'_>) -> RefView<BoxedView<str>> {
        cx.reference::<String>()
    }

    fn get(view: &RefView<BoxedView<str>>, ordinal: Ordinal) -> Option<HollowStr<'_>> {
        let (target, referenced) = view.follow(ordinal)?;
        target.get(referenced)
    }

    fn read_owned(value: Option<HollowStr<'_>>) -> Result<String, Error> {
        value.map(String::from).ok_or(Error::Null)
    }
}

/// `#[hollow(inline)]` on a `String`: a `string` field.
impl Field<Inline> for String {
    type View = Option<Column<str>>;
    type Value<'a> = HollowStr<'a>;

    fn describe(cx: &mut FieldDescribe<'_>) -> Result<(), Error> {
        cx.inline(FieldType::String)
    }

    fn write(&self, out: &mut FieldWriter<'_, '_>) -> Result<(), write::Error> {
        out.set_str(self);
        Ok(())
    }

    fn bind(cx: &mut FieldBind<'_>) -> Option<Column<str>> {
        cx.inline()
    }

    fn get(view: &Option<Column<str>>, ordinal: Ordinal) -> Option<HollowStr<'_>> {
        view.as_ref()?.get(ordinal)
    }

    fn read_owned(value: Option<HollowStr<'_>>) -> Result<String, Error> {
        value.map(String::from).ok_or(Error::Null)
    }
}

/// `#[hollow(inline)]` on an `Option<String>`: a nullable `string` field.
impl Field<Inline> for Option<String> {
    type View = Option<Column<str>>;
    type Value<'a> = HollowStr<'a>;

    fn describe(cx: &mut FieldDescribe<'_>) -> Result<(), Error> {
        cx.inline(FieldType::String)
    }

    fn write(&self, out: &mut FieldWriter<'_, '_>) -> Result<(), write::Error> {
        match self {
            Some(value) => out.set_str(value),
            None => out.set_null(),
        }
        Ok(())
    }

    fn bind(cx: &mut FieldBind<'_>) -> Option<Column<str>> {
        cx.inline()
    }

    fn get(view: &Option<Column<str>>, ordinal: Ordinal) -> Option<HollowStr<'_>> {
        view.as_ref()?.get(ordinal)
    }

    fn read_owned(value: Option<HollowStr<'_>>) -> Result<Option<String>, Error> {
        Ok(value.map(String::from))
    }
}

impl KeyField for String {
    type Key<'k> = &'k str;
}

/// Bytes are stored in the record (Java's `byte[]`), in either mode.
macro_rules! bytes_field {
    ($($mode:ty),*) => {$(
        impl Field<$mode> for Vec<u8> {
            type View = Option<Column<[u8]>>;
            type Value<'a> = &'a [u8];

            fn describe(cx: &mut FieldDescribe<'_>) -> Result<(), Error> {
                cx.inline(FieldType::Bytes)
            }

            fn write(&self, out: &mut FieldWriter<'_, '_>) -> Result<(), write::Error> {
                out.set_bytes(self);
                Ok(())
            }

            fn bind(cx: &mut FieldBind<'_>) -> Option<Column<[u8]>> {
                cx.inline()
            }

            fn get(view: &Option<Column<[u8]>>, ordinal: Ordinal) -> Option<&[u8]> {
                view.as_ref()?.get(ordinal)
            }

            fn read_owned(value: Option<&[u8]>) -> Result<Vec<u8>, Error> {
                value.map(<[u8]>::to_vec).ok_or(Error::Null)
            }
        }

        impl Field<$mode> for Option<Vec<u8>> {
            type View = Option<Column<[u8]>>;
            type Value<'a> = &'a [u8];

            fn describe(cx: &mut FieldDescribe<'_>) -> Result<(), Error> {
                cx.inline(FieldType::Bytes)
            }

            fn write(&self, out: &mut FieldWriter<'_, '_>) -> Result<(), write::Error> {
                match self {
                    Some(value) => out.set_bytes(value),
                    None => out.set_null(),
                }
                Ok(())
            }

            fn bind(cx: &mut FieldBind<'_>) -> Option<Column<[u8]>> {
                cx.inline()
            }

            fn get(view: &Option<Column<[u8]>>, ordinal: Ordinal) -> Option<&[u8]> {
                view.as_ref()?.get(ordinal)
            }

            fn read_owned(value: Option<&[u8]>) -> Result<Option<Vec<u8>>, Error> {
                Ok(value.map(<[u8]>::to_vec))
            }
        }
    )*};
}

bytes_field!(Standard, Inline);

impl KeyField for Vec<u8> {
    type Key<'k> = &'k [u8];
}

// -------------------------------------------------------------------- //
// Dates

/// Java's `Date`: a reference to `Date { long value; }`, in milliseconds
/// since the epoch. A time with a part below the millisecond, or beyond
/// `i64` milliseconds, is refused when added.
impl HollowType for SystemTime {
    type TypeView = BoxedView<i64>;
    type Value<'a> = SystemTime;

    fn type_name() -> Cow<'static, str> {
        Cow::Borrowed("Date")
    }

    fn describe(cx: &mut Describe<'_>) -> Result<(), Error> {
        cx.one_field("value", FieldType::Long)
    }

    fn add(&self, cx: &mut AddContext<'_, '_>) -> Result<Ordinal, write::Error> {
        todo!()
    }

    fn bind(cx: &mut BindContext<'_>) -> BoxedView<i64> {
        cx.one_field()
    }

    fn populated_ordinals(view: &BoxedView<i64>) -> Option<&OrdinalSet> {
        view.populated_ordinals()
    }

    /// The time, `None` when it is null or beyond `SystemTime`'s range.
    fn get(view: &BoxedView<i64>, ordinal: Ordinal) -> Option<SystemTime> {
        todo!()
    }

    fn read_owned(value: SystemTime) -> Result<SystemTime, Error> {
        Ok(value)
    }
}

impl Field for SystemTime {
    type View = RefView<BoxedView<i64>>;
    type Value<'a> = SystemTime;

    fn describe(cx: &mut FieldDescribe<'_>) -> Result<(), Error> {
        cx.reference::<SystemTime>()
    }

    fn write(&self, out: &mut FieldWriter<'_, '_>) -> Result<(), write::Error> {
        out.set_reference(|cx| self.add(cx))
    }

    fn bind(cx: &mut FieldBind<'_>) -> RefView<BoxedView<i64>> {
        cx.reference::<SystemTime>()
    }

    fn get(view: &RefView<BoxedView<i64>>, ordinal: Ordinal) -> Option<SystemTime> {
        let (target, referenced) = view.follow(ordinal)?;
        <SystemTime as HollowType>::get(target, referenced)
    }

    fn read_owned(value: Option<SystemTime>) -> Result<SystemTime, Error> {
        value.ok_or(Error::Null)
    }
}

/// A date key is its `Date` record's milliseconds.
impl KeyField for SystemTime {
    type Key<'k> = i64;
}

// -------------------------------------------------------------------- //
// Option, Box, Arc

/// `Option<T>` of a type with a Hollow type of its own: a nullable
/// reference, `None` written as null.
impl<T: HollowType> Field for Option<T> {
    type View = RefView<T::TypeView>;
    type Value<'a> = T::Value<'a>;

    fn describe(cx: &mut FieldDescribe<'_>) -> Result<(), Error> {
        cx.reference::<T>()
    }

    fn write(&self, out: &mut FieldWriter<'_, '_>) -> Result<(), write::Error> {
        match self {
            Some(value) => out.set_reference(|cx| value.add(cx)),
            None => {
                out.set_null();
                Ok(())
            }
        }
    }

    fn bind(cx: &mut FieldBind<'_>) -> RefView<T::TypeView> {
        cx.reference::<T>()
    }

    fn get(view: &RefView<T::TypeView>, ordinal: Ordinal) -> Option<T::Value<'_>> {
        let (target, referenced) = view.follow(ordinal)?;
        T::get(target, referenced)
    }

    fn read_owned(value: Option<T::Value<'_>>) -> Result<Option<T>, Error> {
        value.map(T::read_owned).transpose()
    }
}

impl<T: KeyField> KeyField for Option<T> {
    type Key<'k> = T::Key<'k>;
}

/// Implements the transparent mapping of a smart pointer: `$ptr<T>` maps as
/// `T`, in every role.
macro_rules! transparent {
    ($($ptr:ident),*) => {$(
        impl<T: HollowType> HollowType for $ptr<T> {
            type TypeView = T::TypeView;
            type Value<'a> = T::Value<'a>;

            fn type_name() -> Cow<'static, str> {
                T::type_name()
            }

            fn describe(cx: &mut Describe<'_>) -> Result<(), Error> {
                T::describe(cx)
            }

            fn add(&self, cx: &mut AddContext<'_, '_>) -> Result<Ordinal, write::Error> {
                T::add(self, cx)
            }

            fn bind(cx: &mut BindContext<'_>) -> T::TypeView {
                T::bind(cx)
            }

            fn populated_ordinals(view: &T::TypeView) -> Option<&OrdinalSet> {
                T::populated_ordinals(view)
            }

            fn get(view: &T::TypeView, ordinal: Ordinal) -> Option<T::Value<'_>> {
                T::get(view, ordinal)
            }

            fn read_owned(value: T::Value<'_>) -> Result<$ptr<T>, Error> {
                T::read_owned(value).map($ptr::new)
            }
        }

        impl<T: Field<M>, M: Mode> Field<M> for $ptr<T> {
            type View = T::View;
            type Value<'a> = T::Value<'a>;

            fn describe(cx: &mut FieldDescribe<'_>) -> Result<(), Error> {
                T::describe(cx)
            }

            fn write(&self, out: &mut FieldWriter<'_, '_>) -> Result<(), write::Error> {
                T::write(self, out)
            }

            fn bind(cx: &mut FieldBind<'_>) -> T::View {
                T::bind(cx)
            }

            fn get(view: &T::View, ordinal: Ordinal) -> Option<T::Value<'_>> {
                T::get(view, ordinal)
            }

            fn read_owned(value: Option<T::Value<'_>>) -> Result<$ptr<T>, Error> {
                T::read_owned(value).map($ptr::new)
            }
        }

        impl<T: KeyField> KeyField for $ptr<T> {
            type Key<'k> = T::Key<'k>;
        }
    )*};
}

transparent!(Box, Arc);

// -------------------------------------------------------------------- //
// Collections

/// Implements `Field` (a non-null reference to the type itself) for a
/// collection type, given its generics and where clause.
macro_rules! referenced_collection {
    ([$($gen:tt)*] $ty:ty, where $($bounds:tt)*) => {
        impl<$($gen)*> Field for $ty where $($bounds)* {
            type View = RefView<<$ty as HollowType>::TypeView>;
            type Value<'a> = <$ty as HollowType>::Value<'a>;

            fn describe(cx: &mut FieldDescribe<'_>) -> Result<(), Error> {
                cx.reference::<$ty>()
            }

            fn write(&self, out: &mut FieldWriter<'_, '_>) -> Result<(), write::Error> {
                out.set_reference(|cx| self.add(cx))
            }

            fn bind(cx: &mut FieldBind<'_>) -> Self::View {
                cx.reference::<$ty>()
            }

            fn get(view: &Self::View, ordinal: Ordinal) -> Option<Self::Value<'_>> {
                let (target, referenced) = view.follow(ordinal)?;
                <$ty as HollowType>::get(target, referenced)
            }

            fn read_owned(value: Option<Self::Value<'_>>) -> Result<$ty, Error> {
                <$ty as HollowType>::read_owned(value.ok_or(Error::Null)?)
            }
        }
    };
}

/// Java's `List<T>`: `ListOf<T> List<T>`, elements added in order.
impl<T: HollowType> HollowType for Vec<T> {
    type TypeView = ListView<T>;
    type Value<'a> = ListRef<'a, T>;

    fn type_name() -> Cow<'static, str> {
        Cow::Owned(format!("ListOf{}", T::type_name()))
    }

    fn describe(cx: &mut Describe<'_>) -> Result<(), Error> {
        cx.list::<T>()
    }

    fn add(&self, cx: &mut AddContext<'_, '_>) -> Result<Ordinal, write::Error> {
        cx.list(self)
    }

    fn bind(cx: &mut BindContext<'_>) -> ListView<T> {
        cx.list()
    }

    fn populated_ordinals(view: &ListView<T>) -> Option<&OrdinalSet> {
        view.populated_ordinals()
    }

    fn get(view: &ListView<T>, ordinal: Ordinal) -> Option<ListRef<'_, T>> {
        view.get(ordinal)
    }

    fn read_owned(value: ListRef<'_, T>) -> Result<Vec<T>, Error> {
        value.read_owned()
    }
}

referenced_collection!([T] Vec<T>, where T: HollowType);

/// Java's `Set<T>`: `SetOf<T> Set<T>`, elements added in [`Ord`] order so
/// that the same set gives the same blobs.
impl<T, S> HollowType for HashSet<T, S>
where
    T: HollowType + Ord + Hash + Eq,
    S: BuildHasher + Default + 'static,
{
    type TypeView = SetView<T>;
    type Value<'a> = SetRef<'a, T>;

    fn type_name() -> Cow<'static, str> {
        Cow::Owned(format!("SetOf{}", T::type_name()))
    }

    fn describe(cx: &mut Describe<'_>) -> Result<(), Error> {
        cx.set::<T>()
    }

    /// Sorts the elements, then adds them.
    fn add(&self, cx: &mut AddContext<'_, '_>) -> Result<Ordinal, write::Error> {
        let mut sorted: Vec<&T> = self.iter().collect();
        sorted.sort_unstable();
        cx.set(sorted)
    }

    fn bind(cx: &mut BindContext<'_>) -> SetView<T> {
        cx.set()
    }

    fn populated_ordinals(view: &SetView<T>) -> Option<&OrdinalSet> {
        view.populated_ordinals()
    }

    fn get(view: &SetView<T>, ordinal: Ordinal) -> Option<SetRef<'_, T>> {
        view.get(ordinal)
    }

    fn read_owned(value: SetRef<'_, T>) -> Result<HashSet<T, S>, Error> {
        Ok(value.read_owned()?.into_iter().collect())
    }
}

referenced_collection!([T, S] HashSet<T, S>, where T: HollowType + Ord + Hash + Eq, S: BuildHasher + Default + 'static);

/// Java's `Set<T>`, added in the set's order.
impl<T: HollowType + Ord> HollowType for BTreeSet<T> {
    type TypeView = SetView<T>;
    type Value<'a> = SetRef<'a, T>;

    fn type_name() -> Cow<'static, str> {
        Cow::Owned(format!("SetOf{}", T::type_name()))
    }

    fn describe(cx: &mut Describe<'_>) -> Result<(), Error> {
        cx.set::<T>()
    }

    fn add(&self, cx: &mut AddContext<'_, '_>) -> Result<Ordinal, write::Error> {
        cx.set(self)
    }

    fn bind(cx: &mut BindContext<'_>) -> SetView<T> {
        cx.set()
    }

    fn populated_ordinals(view: &SetView<T>) -> Option<&OrdinalSet> {
        view.populated_ordinals()
    }

    fn get(view: &SetView<T>, ordinal: Ordinal) -> Option<SetRef<'_, T>> {
        view.get(ordinal)
    }

    fn read_owned(value: SetRef<'_, T>) -> Result<BTreeSet<T>, Error> {
        Ok(value.read_owned()?.into_iter().collect())
    }
}

referenced_collection!([T] BTreeSet<T>, where T: HollowType + Ord);

/// Java's `Map<K, V>`: `MapOf<K>To<V> Map<K, V>`, entries added in the
/// [`Ord`] order of their keys.
impl<K, V, S> HollowType for HashMap<K, V, S>
where
    K: HollowType + Ord + Hash + Eq,
    V: HollowType,
    S: BuildHasher + Default + 'static,
{
    type TypeView = MapView<K, V>;
    type Value<'a> = MapRef<'a, K, V>;

    fn type_name() -> Cow<'static, str> {
        Cow::Owned(format!("MapOf{}To{}", K::type_name(), V::type_name()))
    }

    fn describe(cx: &mut Describe<'_>) -> Result<(), Error> {
        cx.map::<K, V>()
    }

    /// Sorts the entries by key, then adds them.
    fn add(&self, cx: &mut AddContext<'_, '_>) -> Result<Ordinal, write::Error> {
        let mut sorted: Vec<(&K, &V)> = self.iter().collect();
        sorted.sort_unstable_by(|a, b| a.0.cmp(b.0));
        cx.map(sorted)
    }

    fn bind(cx: &mut BindContext<'_>) -> MapView<K, V> {
        cx.map()
    }

    fn populated_ordinals(view: &MapView<K, V>) -> Option<&OrdinalSet> {
        view.populated_ordinals()
    }

    fn get(view: &MapView<K, V>, ordinal: Ordinal) -> Option<MapRef<'_, K, V>> {
        view.get(ordinal)
    }

    fn read_owned(value: MapRef<'_, K, V>) -> Result<HashMap<K, V, S>, Error> {
        Ok(value.read_owned()?.into_iter().collect())
    }
}

referenced_collection!([K, V, S] HashMap<K, V, S>, where K: HollowType + Ord + Hash + Eq, V: HollowType, S: BuildHasher + Default + 'static);

/// Java's `Map<K, V>`, added in the map's order.
impl<K: HollowType + Ord, V: HollowType> HollowType for BTreeMap<K, V> {
    type TypeView = MapView<K, V>;
    type Value<'a> = MapRef<'a, K, V>;

    fn type_name() -> Cow<'static, str> {
        Cow::Owned(format!("MapOf{}To{}", K::type_name(), V::type_name()))
    }

    fn describe(cx: &mut Describe<'_>) -> Result<(), Error> {
        cx.map::<K, V>()
    }

    fn add(&self, cx: &mut AddContext<'_, '_>) -> Result<Ordinal, write::Error> {
        cx.map(self)
    }

    fn bind(cx: &mut BindContext<'_>) -> MapView<K, V> {
        cx.map()
    }

    fn populated_ordinals(view: &MapView<K, V>) -> Option<&OrdinalSet> {
        view.populated_ordinals()
    }

    fn get(view: &MapView<K, V>, ordinal: Ordinal) -> Option<MapRef<'_, K, V>> {
        view.get(ordinal)
    }

    fn read_owned(value: MapRef<'_, K, V>) -> Result<BTreeMap<K, V>, Error> {
        Ok(value.read_owned()?.into_iter().collect())
    }
}

referenced_collection!([K, V] BTreeMap<K, V>, where K: HollowType + Ord, V: HollowType);

/// `#[hollow(set)]` on a `Vec<T>`: a reference to `SetOf<T> Set<T>`,
/// elements added in `Vec` order, for elements without a total order. Read
/// back in the set's bucket order.
impl<T: HollowType> Field<Set> for Vec<T> {
    type View = RefView<SetView<T>>;
    type Value<'a> = SetRef<'a, T>;

    fn describe(cx: &mut FieldDescribe<'_>) -> Result<(), Error> {
        cx.set_reference::<T>()
    }

    fn write(&self, out: &mut FieldWriter<'_, '_>) -> Result<(), write::Error> {
        out.set_reference(|cx| cx.set(self))
    }

    fn bind(cx: &mut FieldBind<'_>) -> RefView<SetView<T>> {
        cx.set_reference::<T>()
    }

    fn get(view: &RefView<SetView<T>>, ordinal: Ordinal) -> Option<SetRef<'_, T>> {
        let (target, referenced) = view.follow(ordinal)?;
        target.get(referenced)
    }

    fn read_owned(value: Option<SetRef<'_, T>>) -> Result<Vec<T>, Error> {
        value.ok_or(Error::Null)?.read_owned()
    }
}

/// `#[hollow(set)]` on an `Option<Vec<T>>`: a nullable set reference.
impl<T: HollowType> Field<Set> for Option<Vec<T>> {
    type View = RefView<SetView<T>>;
    type Value<'a> = SetRef<'a, T>;

    fn describe(cx: &mut FieldDescribe<'_>) -> Result<(), Error> {
        cx.set_reference::<T>()
    }

    fn write(&self, out: &mut FieldWriter<'_, '_>) -> Result<(), write::Error> {
        match self {
            Some(elements) => out.set_reference(|cx| cx.set(elements)),
            None => {
                out.set_null();
                Ok(())
            }
        }
    }

    fn bind(cx: &mut FieldBind<'_>) -> RefView<SetView<T>> {
        cx.set_reference::<T>()
    }

    fn get(view: &RefView<SetView<T>>, ordinal: Ordinal) -> Option<SetRef<'_, T>> {
        let (target, referenced) = view.follow(ordinal)?;
        target.get(referenced)
    }

    fn read_owned(value: Option<SetRef<'_, T>>) -> Result<Option<Vec<T>>, Error> {
        value.map(SetRef::read_owned).transpose()
    }
}

/// `#[hollow(map)]` on a `Vec<(K, V)>`: a reference to
/// `MapOf<K>To<V> Map<K, V>`, entries added in `Vec` order, for keys
/// without a total order. Read back in the map's bucket order.
impl<K: HollowType, V: HollowType> Field<Map> for Vec<(K, V)> {
    type View = RefView<MapView<K, V>>;
    type Value<'a> = MapRef<'a, K, V>;

    fn describe(cx: &mut FieldDescribe<'_>) -> Result<(), Error> {
        cx.map_reference::<K, V>()
    }

    fn write(&self, out: &mut FieldWriter<'_, '_>) -> Result<(), write::Error> {
        out.set_reference(|cx| cx.map(self.iter().map(|(k, v)| (k, v))))
    }

    fn bind(cx: &mut FieldBind<'_>) -> RefView<MapView<K, V>> {
        cx.map_reference::<K, V>()
    }

    fn get(view: &RefView<MapView<K, V>>, ordinal: Ordinal) -> Option<MapRef<'_, K, V>> {
        let (target, referenced) = view.follow(ordinal)?;
        target.get(referenced)
    }

    fn read_owned(value: Option<MapRef<'_, K, V>>) -> Result<Vec<(K, V)>, Error> {
        value.ok_or(Error::Null)?.read_owned()
    }
}

/// `#[hollow(map)]` on an `Option<Vec<(K, V)>>`: a nullable map reference.
impl<K: HollowType, V: HollowType> Field<Map> for Option<Vec<(K, V)>> {
    type View = RefView<MapView<K, V>>;
    type Value<'a> = MapRef<'a, K, V>;

    fn describe(cx: &mut FieldDescribe<'_>) -> Result<(), Error> {
        cx.map_reference::<K, V>()
    }

    fn write(&self, out: &mut FieldWriter<'_, '_>) -> Result<(), write::Error> {
        match self {
            Some(entries) => out.set_reference(|cx| cx.map(entries.iter().map(|(k, v)| (k, v)))),
            None => {
                out.set_null();
                Ok(())
            }
        }
    }

    fn bind(cx: &mut FieldBind<'_>) -> RefView<MapView<K, V>> {
        cx.map_reference::<K, V>()
    }

    fn get(view: &RefView<MapView<K, V>>, ordinal: Ordinal) -> Option<MapRef<'_, K, V>> {
        let (target, referenced) = view.follow(ordinal)?;
        target.get(referenced)
    }

    fn read_owned(value: Option<MapRef<'_, K, V>>) -> Result<Option<Vec<(K, V)>>, Error> {
        value.map(MapRef::read_owned).transpose()
    }
}
