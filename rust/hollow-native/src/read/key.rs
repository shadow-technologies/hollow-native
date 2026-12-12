// SPDX-License-Identifier: Apache-2.0

//! Keys: the values looked up by hash key in sets and maps, and by the
//! indexes of [`crate::index`].

use super::Ordinal;
use super::object::FieldKind;

/// One value of a key, dynamically typed: what a key field is compared
/// with.
///
/// Typed code passes Rust values as keys directly (see [`Key`]); a slice of
/// `KeyValue`s is the form for code that builds keys at run time, such as a
/// tool reading keys from text.
///
/// # Conversions
///
/// A lookup converts each value to its field's type, once per lookup, and
/// finds nothing when a value does not convert (it never panics):
///
/// | Field type | Accepts |
/// | --- | --- |
/// | `int` | `Int`; `Long` within `i32`'s range |
/// | `long` | `Long`; `Int` |
/// | `float` | `Float`; `Double`, rounded to `f32` |
/// | `double` | `Double`; `Float`, widened |
/// | `boolean` | `Bool` |
/// | `string` | `String` |
/// | `bytes` | `Bytes` |
/// | reference (a path ending in `!`, or a hash index path ending at a reference) | `Ref`; `Int` or `Long` within `i32`'s range |
///
/// A reference compares as Java compares it, as an `int` ordinal: -1 stands
/// for a null reference, and other negative values match nothing.
///
/// `Null` stands for a null field. Where it matches, and the values Hollow
/// reads nulls as (a null `int` is indexed as `i32::MIN`), are documented
/// on each lookup; it follows Java.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum KeyValue<'a> {
    /// An `int` value.
    Int(i32),
    /// A `long` value.
    Long(i64),
    /// A `boolean` value.
    Bool(bool),
    /// A `float` value.
    Float(f32),
    /// A `double` value.
    Double(f64),
    /// A `string` value.
    String(&'a str),
    /// A `bytes` value.
    Bytes(&'a [u8]),
    /// The ordinal of a referenced record.
    Ref(Ordinal),
    /// A null field.
    Null,
}

/// A key: the values of one or more key fields, in key field order.
///
/// Every lookup by key in this crate takes a `K: Key` and is monomorphized
/// for it: a lookup with a typed key does not allocate and does not box
/// values ([`SetRecord::find`](super::SetRecord::find),
/// [`MapRecord::find`](super::MapRecord::find),
/// [`UniqueKeyIndex::find`](crate::index::UniqueKeyIndex::find),
/// [`HashIndex::find_matches`](crate::index::HashIndex::find_matches)).
///
/// It is implemented for:
///
/// - the scalars `i32`, `i64`, `bool`, `f32`, `f64`, `str`, `String`,
///   `[u8]` and `Vec<u8>`, each a key of one field;
/// - a reference is given explicitly, as [`KeyValue::Ref`]: a bare `u32`
///   is not a key, because it would read as a number where it means an
///   ordinal;
/// - [`KeyValue`], one field of any type;
/// - `[KeyValue]`, a key of as many fields as the slice is long, for keys
///   built at run time;
/// - tuples of up to twelve keys, whose fields are their members' fields in
///   order: `(i64, &str)` is a compound key of a `long` and a `string`;
/// - references to any of these.
///
/// ```
/// use hollow_native::read::{Key, KeyValue};
///
/// let key = ("The Matrix", 1999);
/// assert_eq!(key.field_count(), 2);
/// assert_eq!(key.field(0), KeyValue::String("The Matrix"));
/// assert_eq!(key.field(1), KeyValue::Int(1999));
///
/// let dynamic = [KeyValue::Long(6)];
/// assert_eq!(dynamic[..].field_count(), 1);
/// ```
///
/// Implement it for a key type of your own (a derive macro does for
/// generated keys); a lookup finds nothing for a key whose values do not
/// match the fields, so an implementation cannot cause anything worse than
/// a miss.
pub trait Key {
    /// The number of values.
    fn field_count(&self) -> usize;

    /// The value at `index`, which is below
    /// [`field_count`](Key::field_count); lookups never ask for another.
    /// An implementation may panic for an `index` out of range.
    fn field(&self, index: usize) -> KeyValue<'_>;
}

impl<K: Key + ?Sized> Key for &K {
    fn field_count(&self) -> usize {
        (**self).field_count()
    }

    fn field(&self, index: usize) -> KeyValue<'_> {
        (**self).field(index)
    }
}

impl Key for KeyValue<'_> {
    fn field_count(&self) -> usize {
        1
    }

    fn field(&self, _index: usize) -> KeyValue<'_> {
        *self
    }
}

impl Key for [KeyValue<'_>] {
    fn field_count(&self) -> usize {
        self.len()
    }

    fn field(&self, index: usize) -> KeyValue<'_> {
        self[index]
    }
}

/// Implements [`Key`] for a scalar: one field, converted by `$convert`.
macro_rules! scalar_key {
    ($($ty:ty => |$v:ident| $convert:expr;)*) => {$(
        impl Key for $ty {
            fn field_count(&self) -> usize {
                1
            }

            fn field(&self, _index: usize) -> KeyValue<'_> {
                let $v = self;
                $convert
            }
        }
    )*};
}

scalar_key! {
    i32 => |v| KeyValue::Int(*v);
    i64 => |v| KeyValue::Long(*v);
    bool => |v| KeyValue::Bool(*v);
    f32 => |v| KeyValue::Float(*v);
    f64 => |v| KeyValue::Double(*v);
    str => |v| KeyValue::String(v);
    String => |v| KeyValue::String(v);
    [u8] => |v| KeyValue::Bytes(v);
    Vec<u8> => |v| KeyValue::Bytes(v);
}

/// Implements [`Key`] for a tuple: its members' fields, in order.
macro_rules! tuple_key {
    ($($name:ident)+) => {
        impl<$($name: Key),+> Key for ($($name,)+) {
            fn field_count(&self) -> usize {
                #[allow(non_snake_case, reason = "the members are named after their types")]
                let ($($name,)+) = self;
                0 $(+ $name.field_count())+
            }

            fn field(&self, index: usize) -> KeyValue<'_> {
                #[allow(non_snake_case, reason = "the members are named after their types")]
                let ($($name,)+) = self;
                let mut index = index;
                $(
                    let count = $name.field_count();
                    if index < count {
                        return $name.field(index);
                    }
                    index -= count;
                )+
                panic!("key field {index} past the end of the key")
            }
        }
    };
}

tuple_key!(A);
tuple_key!(A B);
tuple_key!(A B C);
tuple_key!(A B C D);
tuple_key!(A B C D E);
tuple_key!(A B C D E F);
tuple_key!(A B C D E F G);
tuple_key!(A B C D E F G H);
tuple_key!(A B C D E F G H I);
tuple_key!(A B C D E F G H I J);
tuple_key!(A B C D E F G H I J K);
tuple_key!(A B C D E F G H I J K L);

/// A key value converted to the type of the field it is compared with, as
/// the table on [`KeyValue`] converts it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Converted<'a> {
    Int(i32),
    Long(i64),
    Bool(bool),
    Float(f32),
    Double(f64),
    Str(&'a str),
    Bytes(&'a [u8]),
    /// A reference: an ordinal, or -1 (Java's null ordinal) and the other
    /// negative values Java's lookups take.
    Ref(i32),
    /// [`KeyValue::Null`], for a field of any type: each lookup says what
    /// it matches.
    Null,
}

/// `v` as an `int`, or `None` when it is out of an `int`'s range.
///
/// Never inlined, on purpose. Inlined into a lookup whose key is a string
/// literal, the range check (`v + 2^31 < 2^32`) is hoisted above the test of
/// which value the key holds and computed on the literal's address, and
/// LLVM folds the 2^31 into the reference to the literal: a relocation that
/// cannot be resolved, so the program fails to link ("relocation
/// R_X86_64_PC32 out of range", seen with rustc 1.100.1 at `opt-level = 1`
/// with incremental compilation off). A call is never hoisted, and only a
/// `long` given for an `int` or a reference pays for it.
#[inline(never)]
pub(crate) fn narrow(v: i64) -> Option<i32> {
    i32::try_from(v).ok()
}

impl<'a> KeyValue<'a> {
    /// The value converted for a field of `kind`, or `None` when it does
    /// not convert.
    #[inline]
    pub(crate) fn convert(self, kind: FieldKind) -> Option<Converted<'a>> {
        use KeyValue as V;
        Some(match (kind, self) {
            (_, V::Null) => Converted::Null,
            (FieldKind::Int, V::Int(v)) => Converted::Int(v),
            (FieldKind::Int, V::Long(v)) => Converted::Int(narrow(v)?),
            (FieldKind::Long, V::Long(v)) => Converted::Long(v),
            (FieldKind::Long, V::Int(v)) => Converted::Long(i64::from(v)),
            (FieldKind::Float, V::Float(v)) => Converted::Float(v),
            (FieldKind::Float, V::Double(v)) => Converted::Float(v as f32),
            (FieldKind::Double, V::Double(v)) => Converted::Double(v),
            (FieldKind::Double, V::Float(v)) => Converted::Double(f64::from(v)),
            (FieldKind::Boolean, V::Bool(v)) => Converted::Bool(v),
            (FieldKind::String, V::String(s)) => Converted::Str(s),
            (FieldKind::Bytes, V::Bytes(b)) => Converted::Bytes(b),
            (FieldKind::Reference, V::Ref(o)) => Converted::Ref(i32::try_from(o).ok()?),
            (FieldKind::Reference, V::Int(v)) => Converted::Ref(v),
            (FieldKind::Reference, V::Long(v)) => Converted::Ref(narrow(v)?),
            _ => return None,
        })
    }
}
