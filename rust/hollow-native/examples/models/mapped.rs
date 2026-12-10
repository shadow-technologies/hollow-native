// SPDX-License-Identifier: Apache-2.0

//! The parity suite's object-mapper model (`produce-mapped`, defined in
//! `parity/java/src/com/shadow/hollow/parity/Mapped.java` and
//! `go/parity/godriver/mapped.go`) as Rust types, with one of each mapping
//! feature, and what `#[derive(Hollow)]` expands it to, written out by
//! hand.
//!
//! The model, as the Rust driver writes it. Each type is the counterpart of
//! the Java class of the same name, with Rust's default mapping where it is
//! Java's and an option where Java has an annotation; the schemas are
//! Java's, schema for schema:
//!
//! ```ignore
//! #[derive(Hollow, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
//! pub(crate) enum Genre {                      // enum Genre
//!     #[hollow(name = "DRAMA")]
//!     Drama,
//!     #[hollow(name = "COMEDY")]
//!     Comedy,
//!     #[hollow(name = "ACTION")]
//!     Action,
//!     #[hollow(name = "DOCUMENTARY")]
//!     Documentary,
//! }
//!
//! #[derive(Hollow, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
//! pub(crate) struct Person {                   // @HollowPrimaryKey(fields = {"id"})
//!     #[hollow(key)]
//!     pub(crate) id: i64,
//!     #[hollow(inline)]
//!     pub(crate) name: String,                 // @HollowInline String name
//! }
//!
//! #[derive(Hollow, Clone, Debug, PartialEq)]
//! pub(crate) struct Studio {
//!     pub(crate) name: String,                 // String name: a reference to String
//!     #[hollow(inline)]
//!     pub(crate) country: String,
//! }
//!
//! #[derive(Hollow, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
//! pub(crate) struct Country {
//!     #[hollow(inline)]
//!     pub(crate) code: String,
//! }
//!
//! #[derive(Hollow, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
//! #[hollow(name = "Release", primary_key = "country.code, year", shards = 4)]
//! pub(crate) struct ReleaseInfo {
//!     pub(crate) country: Country,
//!     pub(crate) year: i32,
//! }
//!
//! #[derive(Hollow, Clone, Debug, PartialEq)]
//! pub(crate) struct Movie {                    // @HollowPrimaryKey(fields = {"id"})
//!     #[hollow(key)]
//!     pub(crate) id: i64,                      // long
//!     pub(crate) year: i32,                    // int
//!     pub(crate) runtime: i16,                 // short
//!     pub(crate) age_rating: i8,               // byte
//!     pub(crate) grade: u16,                   // char
//!     pub(crate) released: bool,               // boolean
//!     pub(crate) rating: f32,                  // float
//!     pub(crate) score: f64,                   // double
//!     pub(crate) title: String,                // String
//!     #[hollow(inline)]
//!     pub(crate) code: String,                 // @HollowInline String
//!     #[hollow(type_name = "MovieTitle")]
//!     pub(crate) original_title: String,       // @HollowTypeName(name = "MovieTitle") String
//!     pub(crate) tagline: Option<String>,      // String, null
//!     pub(crate) budget: Option<i32>,          // Integer
//!     #[hollow(inline)]
//!     pub(crate) box_office: Option<i64>,      // @HollowInline Long
//!     pub(crate) sequel_number: Option<i16>,   // Short
//!     pub(crate) region: Option<i8>,           // Byte
//!     pub(crate) initial: Option<u16>,         // Character
//!     pub(crate) color: Option<bool>,          // Boolean
//!     pub(crate) aspect: Option<f32>,          // Float
//!     pub(crate) gross: Option<f64>,           // Double
//!     pub(crate) views: Option<i64>,           // Long
//!     pub(crate) poster: Option<Vec<u8>>,      // byte[]
//!     pub(crate) genre: Genre,                 // Genre
//!     pub(crate) premiere: Option<SystemTime>, // Date
//!     pub(crate) studio: Option<Arc<Studio>>,  // Studio, shared by several movies
//!     pub(crate) cast: Option<Vec<Person>>,    // List<Person>
//!     pub(crate) tags: HashSet<String>,        // Set<String>
//!     pub(crate) crew: HashSet<Person>,        // Set<Person>
//!     #[hollow(type_name = "CrewByName", hash_key = "name")]
//!     pub(crate) crew_by_name: HashSet<Person>,
//!     pub(crate) ratings: HashMap<String, i32>, // Map<String, Integer>
//!     #[hollow(type_name = "Awards", key_type_name = "AwardName", value_type_name = "AwardYear")]
//!     pub(crate) awards: HashMap<String, i32>,
//!     #[hollow(element_type_name = "Keyword")]
//!     pub(crate) keywords: Vec<String>,        // @HollowCollectionTypeName(elementTypeName = "Keyword")
//!     #[hollow(shards = 2)]
//!     pub(crate) releases: HashSet<ReleaseInfo>, // @HollowShardLargeType(numShards = 2) Set<ReleaseInfo>
//!     #[hollow(skip)]
//!     pub(crate) cache: String,                // transient
//!     #[hollow(skip)]
//!     pub(crate) note: String,                 // @HollowTransient
//! }
//! ```
//!
//! It maps to these schemas (each type after the types it references),
//! with `Release` pinned to 4 shards and `SetOfRelease` to 2:
//!
//! ```text
//! String { string value; }
//! Short { int value; }
//! ...
//! Genre { string _name; }
//! Date { long value; }
//! Studio { String name; string country; }
//! Person @PrimaryKey(id) { long id; string name; }
//! ListOfPerson List<Person>;
//! SetOfString Set<String> @HashKey(value);
//! SetOfPerson Set<Person> @HashKey(id);
//! CrewByName Set<Person> @HashKey(name);
//! MapOfStringToInteger Map<String,Integer> @HashKey(value);
//! AwardName { string value; }
//! AwardYear { int value; }
//! Awards Map<AwardName,AwardYear> @HashKey(value);
//! Keyword { string value; }
//! ListOfString List<Keyword>;
//! Country { string code; }
//! Release @PrimaryKey(country.code, year) { Country country; int year; }
//! SetOfRelease Set<Release> @HashKey(country.code, year);
//! Movie @PrimaryKey(id) { long id; int year; int runtime; int ageRating; int grade; boolean released;
//!     float rating; double score; String title; string code; MovieTitle originalTitle; String tagline;
//!     Integer budget; long boxOffice; Short sequelNumber; Byte region; Character initial;
//!     Boolean color; Float aspect; Double gross; Long views; bytes poster; Genre genre; Date premiere;
//!     Studio studio; ListOfPerson cast; SetOfString tags; SetOfPerson crew; CrewByName crewByName;
//!     MapOfStringToInteger ratings; Awards awards; ListOfString keywords; SetOfRelease releases; }
//! ```
//!
//! What the expansion shows beyond `models/movie.rs`: an enum, a struct
//! named by `name` with a key through a reference (`primary_key`, so no
//! typed key) and pinned shards, `skip` fields (`read_owned` fills them
//! with `Default::default()`), and fields of every option. Field types
//! decide the rest through their trait implementations: the macro emits the
//! same three calls (describe, write, bind) and one getter for each.

#![allow(dead_code, reason = "each example uses part of the shared model")]

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;

/// Java's `enum Genre`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Genre {
    /// `DRAMA`.
    Drama,
    /// `COMEDY`.
    Comedy,
    /// `ACTION`.
    Action,
    /// `DOCUMENTARY`.
    Documentary,
}

/// Java's `Person`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Person {
    pub(crate) id: i64,
    pub(crate) name: String,
}

/// Java's `Studio`, a nested object several movies share.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Studio {
    pub(crate) name: String,
    pub(crate) country: String,
}

/// Java's `Country`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Country {
    pub(crate) code: String,
}

/// Java's `ReleaseInfo`, named `Release`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct ReleaseInfo {
    pub(crate) country: Country,
    pub(crate) year: i32,
}

/// Java's `Movie`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Movie {
    pub(crate) id: i64,
    pub(crate) year: i32,
    pub(crate) runtime: i16,
    pub(crate) age_rating: i8,
    pub(crate) grade: u16,
    pub(crate) released: bool,
    pub(crate) rating: f32,
    pub(crate) score: f64,
    pub(crate) title: String,
    pub(crate) code: String,
    pub(crate) original_title: String,
    pub(crate) tagline: Option<String>,
    pub(crate) budget: Option<i32>,
    pub(crate) box_office: Option<i64>,
    pub(crate) sequel_number: Option<i16>,
    pub(crate) region: Option<i8>,
    pub(crate) initial: Option<u16>,
    pub(crate) color: Option<bool>,
    pub(crate) aspect: Option<f32>,
    pub(crate) gross: Option<f64>,
    pub(crate) views: Option<i64>,
    pub(crate) poster: Option<Vec<u8>>,
    pub(crate) genre: Genre,
    pub(crate) premiere: Option<SystemTime>,
    pub(crate) studio: Option<Arc<Studio>>,
    pub(crate) cast: Option<Vec<Person>>,
    pub(crate) tags: HashSet<String>,
    pub(crate) crew: HashSet<Person>,
    pub(crate) crew_by_name: HashSet<Person>,
    pub(crate) ratings: HashMap<String, i32>,
    pub(crate) awards: HashMap<String, i32>,
    pub(crate) keywords: Vec<String>,
    pub(crate) releases: HashSet<ReleaseInfo>,
    pub(crate) cache: String,
    pub(crate) note: String,
}

// ------------------------------------------------------------------------
// #[derive(Hollow)] on Genre: an enum maps to `Genre { string _name; }`.

const _: () = {
    use ::hollow_native::model as __model;
    use ::hollow_native::read::{HollowStr, Ordinal, OrdinalSet};
    use ::hollow_native::schema::FieldType;
    use ::std::borrow::Cow;

    impl __model::HollowType for Genre {
        type TypeView = __model::BoxedView<str>;
        type Value<'a> = __model::EnumRef<'a, Genre>;

        fn type_name() -> Cow<'static, str> {
            Cow::Borrowed("Genre")
        }

        fn describe(cx: &mut __model::Describe<'_>) -> Result<(), __model::Error> {
            cx.one_field("_name", FieldType::String)
        }

        fn add(
            &self,
            cx: &mut __model::AddContext<'_, '_>,
        ) -> Result<Ordinal, ::hollow_native::write::Error> {
            let mut record = cx.object()?;
            record
                .field(0)
                .set_str(<Genre as __model::HollowEnum>::name(*self));
            record.add()
        }

        fn bind(cx: &mut __model::BindContext<'_>) -> __model::BoxedView<str> {
            cx.one_field()
        }

        fn populated_ordinals(view: &__model::BoxedView<str>) -> Option<&OrdinalSet> {
            view.populated_ordinals()
        }

        fn get(
            view: &__model::BoxedView<str>,
            ordinal: Ordinal,
        ) -> Option<__model::EnumRef<'_, Genre>> {
            Some(__model::EnumRef::new(view, ordinal))
        }

        fn read_owned(value: __model::EnumRef<'_, Genre>) -> Result<Genre, __model::Error> {
            value.read_owned()
        }
    }

    impl __model::HollowEnum for Genre {
        fn name(self) -> &'static str {
            match self {
                Genre::Drama => "DRAMA",
                Genre::Comedy => "COMEDY",
                Genre::Action => "ACTION",
                Genre::Documentary => "DOCUMENTARY",
            }
        }

        fn from_name(name: HollowStr<'_>) -> Option<Genre> {
            if name == "DRAMA" {
                Some(Genre::Drama)
            } else if name == "COMEDY" {
                Some(Genre::Comedy)
            } else if name == "ACTION" {
                Some(Genre::Action)
            } else if name == "DOCUMENTARY" {
                Some(Genre::Documentary)
            } else {
                None
            }
        }
    }

    /// A `Genre` field is a non-null reference to `Genre`'s type.
    impl __model::Field for Genre {
        type View = __model::RefView<__model::BoxedView<str>>;
        type Value<'a> = __model::EnumRef<'a, Genre>;

        fn describe(cx: &mut __model::FieldDescribe<'_>) -> Result<(), __model::Error> {
            cx.reference::<Genre>()
        }

        fn write(
            &self,
            out: &mut __model::FieldWriter<'_, '_>,
        ) -> Result<(), ::hollow_native::write::Error> {
            out.set_reference(|cx| __model::HollowType::add(self, cx))
        }

        fn bind(cx: &mut __model::FieldBind<'_>) -> Self::View {
            cx.reference::<Genre>()
        }

        fn get(view: &Self::View, ordinal: Ordinal) -> Option<__model::EnumRef<'_, Genre>> {
            let (target, referenced) = view.follow(ordinal)?;
            <Genre as __model::HollowType>::get(target, referenced)
        }

        fn read_owned(value: Option<__model::EnumRef<'_, Genre>>) -> Result<Genre, __model::Error> {
            <Genre as __model::HollowType>::read_owned(value.ok_or(__model::Error::Null)?)
        }
    }

    /// An enum key is its `_name`.
    impl __model::KeyField for Genre {
        type Key<'k> = &'k str;
    }
};

// ------------------------------------------------------------------------
// The derive's output for a struct, as a declarative macro so that the five
// small structs below read as what is specific to each. `#[derive(Hollow)]`
// emits exactly the expansion this macro produces, item for item (see
// `models/movie.rs` for one written out without it); `Movie` is written out
// in full further down.

/// Expands a struct's derive: `$name` names its handle, `$hollow` its type,
/// `$options` its `ObjectOptions`; each field is
/// `$position, $field: $ty as $mode, "$hollow_field", $field_options`.
macro_rules! derived_struct {
    (
        $ty:ident, handle $handle:ident, type $hollow:literal, $options:expr,
        primary key $($key:ty)?,
        fields { $($pos:tt => $field:ident: $fty:ty as $mode:ident, $fname:literal, $fopts:expr;)* }
    ) => {
        /// A record read in place: generated by `#[derive(Hollow)]`.
        #[derive(Clone, Copy)]
        pub(crate) struct $handle<'a> {
            view: &'a <$ty as ::hollow_native::model::HollowType>::TypeView,
            ordinal: ::hollow_native::read::Ordinal,
        }

        const _: () = {
            use ::hollow_native::model as __model;
            use ::hollow_native::read::{Ordinal, OrdinalSet};
            use ::std::borrow::Cow;

            impl __model::HollowType for $ty {
                type TypeView = __model::ObjectView<(
                    $(<$fty as __model::Field<__model::$mode>>::View,)*
                )>;
                type Value<'a> = $handle<'a>;

                fn type_name() -> Cow<'static, str> {
                    Cow::Borrowed($hollow)
                }

                fn describe(cx: &mut __model::Describe<'_>) -> Result<(), __model::Error> {
                    const OPTIONS: __model::ObjectOptions = $options;
                    let mut object = cx.object(&OPTIONS);
                    $(object.field::<$fty, __model::$mode>($fname, &$fopts)?;)*
                    object.finish()
                }

                fn add(
                    &self,
                    cx: &mut __model::AddContext<'_, '_>,
                ) -> Result<Ordinal, ::hollow_native::write::Error> {
                    let mut record = cx.object()?;
                    $(
                        <$fty as __model::Field<__model::$mode>>::write(
                            &self.$field,
                            &mut record.field($pos),
                        )?;
                    )*
                    record.add()
                }

                fn bind(cx: &mut __model::BindContext<'_>) -> Self::TypeView {
                    let mut object = cx.object();
                    let fields = ($(object.field::<$fty, __model::$mode>($pos),)*);
                    object.finish(fields)
                }

                fn populated_ordinals(view: &Self::TypeView) -> Option<&OrdinalSet> {
                    view.populated_ordinals()
                }

                fn get(view: &Self::TypeView, ordinal: Ordinal) -> Option<$handle<'_>> {
                    Some($handle { view, ordinal })
                }

                fn read_owned(value: $handle<'_>) -> Result<$ty, __model::Error> {
                    Ok($ty {
                        $($field: <$fty as __model::Field<__model::$mode>>::read_owned(
                            value.$field(),
                        )
                        .map_err(|e| e.in_field($hollow, $fname))?,)*
                    })
                }
            }

            /// A field of this type is a non-null reference to it.
            impl __model::Field for $ty {
                type View = __model::RefView<<$ty as __model::HollowType>::TypeView>;
                type Value<'a> = $handle<'a>;

                fn describe(cx: &mut __model::FieldDescribe<'_>) -> Result<(), __model::Error> {
                    cx.reference::<$ty>()
                }

                fn write(
                    &self,
                    out: &mut __model::FieldWriter<'_, '_>,
                ) -> Result<(), ::hollow_native::write::Error> {
                    out.set_reference(|cx| __model::HollowType::add(self, cx))
                }

                fn bind(cx: &mut __model::FieldBind<'_>) -> Self::View {
                    cx.reference::<$ty>()
                }

                fn get(view: &Self::View, ordinal: Ordinal) -> Option<$handle<'_>> {
                    let (target, referenced) = view.follow(ordinal)?;
                    <$ty as __model::HollowType>::get(target, referenced)
                }

                fn read_owned(value: Option<$handle<'_>>) -> Result<$ty, __model::Error> {
                    <$ty as __model::HollowType>::read_owned(value.ok_or(__model::Error::Null)?)
                }
            }

            $(
                /// The key of the struct's `key` fields.
                impl __model::PrimaryKey for $ty {
                    type Key<'k> = $key;
                }
            )?

            impl<'a> $handle<'a> {
                /// The record's ordinal.
                pub(crate) fn ordinal(self) -> Ordinal {
                    self.ordinal
                }

                $(
                    #[doc = concat!("The `", $fname, "` field.")]
                    pub(crate) fn $field(
                        self,
                    ) -> Option<<$fty as __model::Field<__model::$mode>>::Value<'a>> {
                        <$fty as __model::Field<__model::$mode>>::get(
                            &self.view.fields().$pos,
                            self.ordinal,
                        )
                    }
                )*

                /// Reads the record into an owned value.
                pub(crate) fn read_owned(self) -> Result<$ty, __model::Error> {
                    <$ty as __model::HollowType>::read_owned(self)
                }
            }
        };
    };
}

derived_struct! {
    Person, handle PersonRef, type "Person",
    __model::ObjectOptions::new().with_primary_key(&["id"]),
    primary key <i64 as __model::KeyField>::Key<'k>,
    fields {
        0 => id: i64 as Standard, "id", __model::FieldOptions::new();
        1 => name: String as Inline, "name", __model::FieldOptions::new();
    }
}

derived_struct! {
    Studio, handle StudioRef, type "Studio",
    __model::ObjectOptions::new(),
    primary key,
    fields {
        0 => name: String as Standard, "name", __model::FieldOptions::new();
        1 => country: String as Inline, "country", __model::FieldOptions::new();
    }
}

derived_struct! {
    Country, handle CountryRef, type "Country",
    __model::ObjectOptions::new(),
    primary key,
    fields {
        0 => code: String as Inline, "code", __model::FieldOptions::new();
    }
}

// `#[hollow(name = "Release", primary_key = "country.code, year", shards = 4)]`:
// a key through a reference is declared as paths, and gets no typed key.
derived_struct! {
    ReleaseInfo, handle ReleaseInfoRef, type "Release",
    __model::ObjectOptions::new()
        .with_primary_key(&["country.code", "year"])
        .with_shards(4),
    primary key,
    fields {
        0 => country: Country as Standard, "country", __model::FieldOptions::new();
        1 => year: i32 as Standard, "year", __model::FieldOptions::new();
    }
}

// ------------------------------------------------------------------------
// #[derive(Hollow)] on Movie, written out.

/// A record of `Movie` read in place: generated by `#[derive(Hollow)]`.
#[derive(Clone, Copy)]
pub(crate) struct MovieRef<'a> {
    view: &'a <Movie as ::hollow_native::model::HollowType>::TypeView,
    ordinal: ::hollow_native::read::Ordinal,
}

const _: () = {
    use ::hollow_native::model as __model;
    use ::hollow_native::model::{FieldOptions, Inline, Standard};
    use ::hollow_native::read::{Ordinal, OrdinalSet};
    use ::std::borrow::Cow;
    use ::std::collections::{HashMap, HashSet};
    use ::std::sync::Arc;
    use ::std::time::SystemTime;

    // The field options, one constant per field that has any.
    const ORIGINAL_TITLE: FieldOptions = FieldOptions::new().with_type_name("MovieTitle");
    const CREW_BY_NAME: FieldOptions = FieldOptions::new()
        .with_type_name("CrewByName")
        .with_hash_key(&["name"]);
    const AWARDS: FieldOptions = FieldOptions::new()
        .with_type_name("Awards")
        .with_key_type_name("AwardName")
        .with_value_type_name("AwardYear");
    const KEYWORDS: FieldOptions = FieldOptions::new().with_element_type_name("Keyword");
    const RELEASES: FieldOptions = FieldOptions::new().with_shards(2);
    const NONE: FieldOptions = FieldOptions::new();

    impl __model::HollowType for Movie {
        type TypeView = __model::ObjectView<(
            <i64 as __model::Field<Standard>>::View,
            <i32 as __model::Field<Standard>>::View,
            <i16 as __model::Field<Standard>>::View,
            <i8 as __model::Field<Standard>>::View,
            <u16 as __model::Field<Standard>>::View,
            <bool as __model::Field<Standard>>::View,
            <f32 as __model::Field<Standard>>::View,
            <f64 as __model::Field<Standard>>::View,
            <String as __model::Field<Standard>>::View,
            <String as __model::Field<Inline>>::View,
            <String as __model::Field<Standard>>::View,
            <Option<String> as __model::Field<Standard>>::View,
            <Option<i32> as __model::Field<Standard>>::View,
            <Option<i64> as __model::Field<Inline>>::View,
            <Option<i16> as __model::Field<Standard>>::View,
            <Option<i8> as __model::Field<Standard>>::View,
            <Option<u16> as __model::Field<Standard>>::View,
            <Option<bool> as __model::Field<Standard>>::View,
            <Option<f32> as __model::Field<Standard>>::View,
            <Option<f64> as __model::Field<Standard>>::View,
            <Option<i64> as __model::Field<Standard>>::View,
            <Option<Vec<u8>> as __model::Field<Standard>>::View,
            <Genre as __model::Field<Standard>>::View,
            <Option<SystemTime> as __model::Field<Standard>>::View,
            <Option<Arc<Studio>> as __model::Field<Standard>>::View,
            <Option<Vec<Person>> as __model::Field<Standard>>::View,
            <HashSet<String> as __model::Field<Standard>>::View,
            <HashSet<Person> as __model::Field<Standard>>::View,
            <HashSet<Person> as __model::Field<Standard>>::View,
            <HashMap<String, i32> as __model::Field<Standard>>::View,
            <HashMap<String, i32> as __model::Field<Standard>>::View,
            <Vec<String> as __model::Field<Standard>>::View,
            <HashSet<ReleaseInfo> as __model::Field<Standard>>::View,
        )>;
        type Value<'a> = MovieRef<'a>;

        fn type_name() -> Cow<'static, str> {
            Cow::Borrowed("Movie")
        }

        fn describe(cx: &mut __model::Describe<'_>) -> Result<(), __model::Error> {
            const OPTIONS: __model::ObjectOptions =
                __model::ObjectOptions::new().with_primary_key(&["id"]);
            let mut o = cx.object(&OPTIONS);
            o.field::<i64, Standard>("id", &NONE)?;
            o.field::<i32, Standard>("year", &NONE)?;
            o.field::<i16, Standard>("runtime", &NONE)?;
            o.field::<i8, Standard>("ageRating", &NONE)?;
            o.field::<u16, Standard>("grade", &NONE)?;
            o.field::<bool, Standard>("released", &NONE)?;
            o.field::<f32, Standard>("rating", &NONE)?;
            o.field::<f64, Standard>("score", &NONE)?;
            o.field::<String, Standard>("title", &NONE)?;
            o.field::<String, Inline>("code", &NONE)?;
            o.field::<String, Standard>("originalTitle", &ORIGINAL_TITLE)?;
            o.field::<Option<String>, Standard>("tagline", &NONE)?;
            o.field::<Option<i32>, Standard>("budget", &NONE)?;
            o.field::<Option<i64>, Inline>("boxOffice", &NONE)?;
            o.field::<Option<i16>, Standard>("sequelNumber", &NONE)?;
            o.field::<Option<i8>, Standard>("region", &NONE)?;
            o.field::<Option<u16>, Standard>("initial", &NONE)?;
            o.field::<Option<bool>, Standard>("color", &NONE)?;
            o.field::<Option<f32>, Standard>("aspect", &NONE)?;
            o.field::<Option<f64>, Standard>("gross", &NONE)?;
            o.field::<Option<i64>, Standard>("views", &NONE)?;
            o.field::<Option<Vec<u8>>, Standard>("poster", &NONE)?;
            o.field::<Genre, Standard>("genre", &NONE)?;
            o.field::<Option<SystemTime>, Standard>("premiere", &NONE)?;
            o.field::<Option<Arc<Studio>>, Standard>("studio", &NONE)?;
            o.field::<Option<Vec<Person>>, Standard>("cast", &NONE)?;
            o.field::<HashSet<String>, Standard>("tags", &NONE)?;
            o.field::<HashSet<Person>, Standard>("crew", &NONE)?;
            o.field::<HashSet<Person>, Standard>("crewByName", &CREW_BY_NAME)?;
            o.field::<HashMap<String, i32>, Standard>("ratings", &NONE)?;
            o.field::<HashMap<String, i32>, Standard>("awards", &AWARDS)?;
            o.field::<Vec<String>, Standard>("keywords", &KEYWORDS)?;
            o.field::<HashSet<ReleaseInfo>, Standard>("releases", &RELEASES)?;
            // `cache` and `note` are `skip`: not mapped.
            o.finish()
        }

        fn add(
            &self,
            cx: &mut __model::AddContext<'_, '_>,
        ) -> Result<Ordinal, ::hollow_native::write::Error> {
            use __model::Field as F;
            let mut r = cx.object()?;
            <i64 as F<Standard>>::write(&self.id, &mut r.field(0))?;
            <i32 as F<Standard>>::write(&self.year, &mut r.field(1))?;
            <i16 as F<Standard>>::write(&self.runtime, &mut r.field(2))?;
            <i8 as F<Standard>>::write(&self.age_rating, &mut r.field(3))?;
            <u16 as F<Standard>>::write(&self.grade, &mut r.field(4))?;
            <bool as F<Standard>>::write(&self.released, &mut r.field(5))?;
            <f32 as F<Standard>>::write(&self.rating, &mut r.field(6))?;
            <f64 as F<Standard>>::write(&self.score, &mut r.field(7))?;
            <String as F<Standard>>::write(&self.title, &mut r.field(8))?;
            <String as F<Inline>>::write(&self.code, &mut r.field(9))?;
            <String as F<Standard>>::write(&self.original_title, &mut r.field(10))?;
            <Option<String> as F<Standard>>::write(&self.tagline, &mut r.field(11))?;
            <Option<i32> as F<Standard>>::write(&self.budget, &mut r.field(12))?;
            <Option<i64> as F<Inline>>::write(&self.box_office, &mut r.field(13))?;
            <Option<i16> as F<Standard>>::write(&self.sequel_number, &mut r.field(14))?;
            <Option<i8> as F<Standard>>::write(&self.region, &mut r.field(15))?;
            <Option<u16> as F<Standard>>::write(&self.initial, &mut r.field(16))?;
            <Option<bool> as F<Standard>>::write(&self.color, &mut r.field(17))?;
            <Option<f32> as F<Standard>>::write(&self.aspect, &mut r.field(18))?;
            <Option<f64> as F<Standard>>::write(&self.gross, &mut r.field(19))?;
            <Option<i64> as F<Standard>>::write(&self.views, &mut r.field(20))?;
            <Option<Vec<u8>> as F<Standard>>::write(&self.poster, &mut r.field(21))?;
            <Genre as F<Standard>>::write(&self.genre, &mut r.field(22))?;
            <Option<SystemTime> as F<Standard>>::write(&self.premiere, &mut r.field(23))?;
            <Option<Arc<Studio>> as F<Standard>>::write(&self.studio, &mut r.field(24))?;
            <Option<Vec<Person>> as F<Standard>>::write(&self.cast, &mut r.field(25))?;
            <HashSet<String> as F<Standard>>::write(&self.tags, &mut r.field(26))?;
            <HashSet<Person> as F<Standard>>::write(&self.crew, &mut r.field(27))?;
            <HashSet<Person> as F<Standard>>::write(&self.crew_by_name, &mut r.field(28))?;
            <HashMap<String, i32> as F<Standard>>::write(&self.ratings, &mut r.field(29))?;
            <HashMap<String, i32> as F<Standard>>::write(&self.awards, &mut r.field(30))?;
            <Vec<String> as F<Standard>>::write(&self.keywords, &mut r.field(31))?;
            <HashSet<ReleaseInfo> as F<Standard>>::write(&self.releases, &mut r.field(32))?;
            r.add()
        }

        fn bind(cx: &mut __model::BindContext<'_>) -> Self::TypeView {
            let mut o = cx.object();
            let fields = (
                o.field::<i64, Standard>(0),
                o.field::<i32, Standard>(1),
                o.field::<i16, Standard>(2),
                o.field::<i8, Standard>(3),
                o.field::<u16, Standard>(4),
                o.field::<bool, Standard>(5),
                o.field::<f32, Standard>(6),
                o.field::<f64, Standard>(7),
                o.field::<String, Standard>(8),
                o.field::<String, Inline>(9),
                o.field::<String, Standard>(10),
                o.field::<Option<String>, Standard>(11),
                o.field::<Option<i32>, Standard>(12),
                o.field::<Option<i64>, Inline>(13),
                o.field::<Option<i16>, Standard>(14),
                o.field::<Option<i8>, Standard>(15),
                o.field::<Option<u16>, Standard>(16),
                o.field::<Option<bool>, Standard>(17),
                o.field::<Option<f32>, Standard>(18),
                o.field::<Option<f64>, Standard>(19),
                o.field::<Option<i64>, Standard>(20),
                o.field::<Option<Vec<u8>>, Standard>(21),
                o.field::<Genre, Standard>(22),
                o.field::<Option<SystemTime>, Standard>(23),
                o.field::<Option<Arc<Studio>>, Standard>(24),
                o.field::<Option<Vec<Person>>, Standard>(25),
                o.field::<HashSet<String>, Standard>(26),
                o.field::<HashSet<Person>, Standard>(27),
                o.field::<HashSet<Person>, Standard>(28),
                o.field::<HashMap<String, i32>, Standard>(29),
                o.field::<HashMap<String, i32>, Standard>(30),
                o.field::<Vec<String>, Standard>(31),
                o.field::<HashSet<ReleaseInfo>, Standard>(32),
            );
            o.finish(fields)
        }

        fn populated_ordinals(view: &Self::TypeView) -> Option<&OrdinalSet> {
            view.populated_ordinals()
        }

        fn get(view: &Self::TypeView, ordinal: Ordinal) -> Option<MovieRef<'_>> {
            Some(MovieRef { view, ordinal })
        }

        fn read_owned(m: MovieRef<'_>) -> Result<Movie, __model::Error> {
            use __model::Field as F;
            /// Adds the field to a read error, as every generated
            /// `read_owned` does.
            fn at(field: &'static str) -> impl Fn(__model::Error) -> __model::Error {
                move |e| e.in_field("Movie", field)
            }
            Ok(Movie {
                id: <i64 as F<Standard>>::read_owned(m.id()).map_err(at("id"))?,
                year: <i32 as F<Standard>>::read_owned(m.year()).map_err(at("year"))?,
                runtime: <i16 as F<Standard>>::read_owned(m.runtime()).map_err(at("runtime"))?,
                age_rating: <i8 as F<Standard>>::read_owned(m.age_rating())
                    .map_err(at("ageRating"))?,
                grade: <u16 as F<Standard>>::read_owned(m.grade()).map_err(at("grade"))?,
                released: <bool as F<Standard>>::read_owned(m.released())
                    .map_err(at("released"))?,
                rating: <f32 as F<Standard>>::read_owned(m.rating()).map_err(at("rating"))?,
                score: <f64 as F<Standard>>::read_owned(m.score()).map_err(at("score"))?,
                title: <String as F<Standard>>::read_owned(m.title()).map_err(at("title"))?,
                code: <String as F<Inline>>::read_owned(m.code()).map_err(at("code"))?,
                original_title: <String as F<Standard>>::read_owned(m.original_title())
                    .map_err(at("originalTitle"))?,
                tagline: <Option<String> as F<Standard>>::read_owned(m.tagline())
                    .map_err(at("tagline"))?,
                budget: <Option<i32> as F<Standard>>::read_owned(m.budget())
                    .map_err(at("budget"))?,
                box_office: <Option<i64> as F<Inline>>::read_owned(m.box_office())
                    .map_err(at("boxOffice"))?,
                sequel_number: <Option<i16> as F<Standard>>::read_owned(m.sequel_number())
                    .map_err(at("sequelNumber"))?,
                region: <Option<i8> as F<Standard>>::read_owned(m.region())
                    .map_err(at("region"))?,
                initial: <Option<u16> as F<Standard>>::read_owned(m.initial())
                    .map_err(at("initial"))?,
                color: <Option<bool> as F<Standard>>::read_owned(m.color()).map_err(at("color"))?,
                aspect: <Option<f32> as F<Standard>>::read_owned(m.aspect())
                    .map_err(at("aspect"))?,
                gross: <Option<f64> as F<Standard>>::read_owned(m.gross()).map_err(at("gross"))?,
                views: <Option<i64> as F<Standard>>::read_owned(m.views()).map_err(at("views"))?,
                poster: <Option<Vec<u8>> as F<Standard>>::read_owned(m.poster())
                    .map_err(at("poster"))?,
                genre: <Genre as F<Standard>>::read_owned(m.genre()).map_err(at("genre"))?,
                premiere: <Option<SystemTime> as F<Standard>>::read_owned(m.premiere())
                    .map_err(at("premiere"))?,
                studio: <Option<Arc<Studio>> as F<Standard>>::read_owned(m.studio())
                    .map_err(at("studio"))?,
                cast: <Option<Vec<Person>> as F<Standard>>::read_owned(m.cast())
                    .map_err(at("cast"))?,
                tags: <HashSet<String> as F<Standard>>::read_owned(m.tags()).map_err(at("tags"))?,
                crew: <HashSet<Person> as F<Standard>>::read_owned(m.crew()).map_err(at("crew"))?,
                crew_by_name: <HashSet<Person> as F<Standard>>::read_owned(m.crew_by_name())
                    .map_err(at("crewByName"))?,
                ratings: <HashMap<String, i32> as F<Standard>>::read_owned(m.ratings())
                    .map_err(at("ratings"))?,
                awards: <HashMap<String, i32> as F<Standard>>::read_owned(m.awards())
                    .map_err(at("awards"))?,
                keywords: <Vec<String> as F<Standard>>::read_owned(m.keywords())
                    .map_err(at("keywords"))?,
                releases: <HashSet<ReleaseInfo> as F<Standard>>::read_owned(m.releases())
                    .map_err(at("releases"))?,
                // `skip` fields.
                cache: Default::default(),
                note: Default::default(),
            })
        }
    }

    /// A `Movie` field is a non-null reference to `Movie`'s type.
    impl __model::Field for Movie {
        type View = __model::RefView<<Movie as __model::HollowType>::TypeView>;
        type Value<'a> = MovieRef<'a>;

        fn describe(cx: &mut __model::FieldDescribe<'_>) -> Result<(), __model::Error> {
            cx.reference::<Movie>()
        }

        fn write(
            &self,
            out: &mut __model::FieldWriter<'_, '_>,
        ) -> Result<(), ::hollow_native::write::Error> {
            out.set_reference(|cx| __model::HollowType::add(self, cx))
        }

        fn bind(cx: &mut __model::FieldBind<'_>) -> Self::View {
            cx.reference::<Movie>()
        }

        fn get(view: &Self::View, ordinal: Ordinal) -> Option<MovieRef<'_>> {
            let (target, referenced) = view.follow(ordinal)?;
            <Movie as __model::HollowType>::get(target, referenced)
        }

        fn read_owned(value: Option<MovieRef<'_>>) -> Result<Movie, __model::Error> {
            <Movie as __model::HollowType>::read_owned(value.ok_or(__model::Error::Null)?)
        }
    }

    /// The key of `#[hollow(key)] id: i64`.
    impl __model::PrimaryKey for Movie {
        type Key<'k> = <i64 as __model::KeyField>::Key<'k>;
    }

    /// One getter per field: `$getter, $position, $type as $mode`.
    macro_rules! getters {
        ($($getter:ident, $pos:tt, $ty:ty, $mode:ident, $doc:literal;)*) => {
            impl<'a> MovieRef<'a> {
                $(
                    #[doc = $doc]
                    pub(crate) fn $getter(
                        self,
                    ) -> Option<<$ty as __model::Field<$mode>>::Value<'a>> {
                        <$ty as __model::Field<$mode>>::get(&self.view.fields().$pos, self.ordinal)
                    }
                )*
            }
        };
    }

    getters! {
        id, 0, i64, Standard, "The `id` field (`long`).";
        year, 1, i32, Standard, "The `year` field (`int`).";
        runtime, 2, i16, Standard, "The `runtime` field (`int`).";
        age_rating, 3, i8, Standard, "The `ageRating` field (`int`).";
        grade, 4, u16, Standard, "The `grade` field (`int`).";
        released, 5, bool, Standard, "The `released` field (`boolean`).";
        rating, 6, f32, Standard, "The `rating` field (`float`).";
        score, 7, f64, Standard, "The `score` field (`double`).";
        title, 8, String, Standard, "The `title` field, read through its `String` record.";
        code, 9, String, Inline, "The `code` field (`string`).";
        original_title, 10, String, Standard, "The `originalTitle` field, through its `MovieTitle` record.";
        tagline, 11, Option<String>, Standard, "The `tagline` field, through its `String` record.";
        budget, 12, Option<i32>, Standard, "The `budget` field, through its `Integer` record.";
        box_office, 13, Option<i64>, Inline, "The `boxOffice` field (`long`).";
        sequel_number, 14, Option<i16>, Standard, "The `sequelNumber` field, through its `Short` record.";
        region, 15, Option<i8>, Standard, "The `region` field, through its `Byte` record.";
        initial, 16, Option<u16>, Standard, "The `initial` field, through its `Character` record.";
        color, 17, Option<bool>, Standard, "The `color` field, through its `Boolean` record.";
        aspect, 18, Option<f32>, Standard, "The `aspect` field, through its `Float` record.";
        gross, 19, Option<f64>, Standard, "The `gross` field, through its `Double` record.";
        views, 20, Option<i64>, Standard, "The `views` field, through its `Long` record.";
        poster, 21, Option<Vec<u8>>, Standard, "The `poster` field (`bytes`).";
        genre, 22, Genre, Standard, "The `genre` field: the `Genre` record.";
        premiere, 23, Option<SystemTime>, Standard, "The `premiere` field, through its `Date` record.";
        studio, 24, Option<Arc<Studio>>, Standard, "The `studio` field: the `Studio` record's handle.";
        cast, 25, Option<Vec<Person>>, Standard, "The `cast` field: the `ListOfPerson` record.";
        tags, 26, HashSet<String>, Standard, "The `tags` field: the `SetOfString` record.";
        crew, 27, HashSet<Person>, Standard, "The `crew` field: the `SetOfPerson` record.";
        crew_by_name, 28, HashSet<Person>, Standard, "The `crewByName` field: the `CrewByName` record.";
        ratings, 29, HashMap<String, i32>, Standard, "The `ratings` field: the `MapOfStringToInteger` record.";
        awards, 30, HashMap<String, i32>, Standard, "The `awards` field: the `Awards` record.";
        keywords, 31, Vec<String>, Standard, "The `keywords` field: the `ListOfString` record of `Keyword`s.";
        releases, 32, HashSet<ReleaseInfo>, Standard, "The `releases` field: the `SetOfRelease` record.";
    }

    impl MovieRef<'_> {
        /// The record's ordinal.
        pub(crate) fn ordinal(self) -> Ordinal {
            self.ordinal
        }

        /// Reads the record, and everything it references, into an owned
        /// `Movie`; `cache` and `note` are left empty.
        pub(crate) fn read_owned(self) -> Result<Movie, __model::Error> {
            <Movie as __model::HollowType>::read_owned(self)
        }
    }
};
