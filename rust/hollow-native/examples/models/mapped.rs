// SPDX-License-Identifier: Apache-2.0

//! The parity suite's object-mapper model (`produce-mapped`, defined in
//! `parity/java/src/com/shadow/hollow/parity/Mapped.java` and
//! `go/parity/godriver/mapped.go`) as Rust types, with one of each mapping
//! feature, derived. Each type is the counterpart of
//! the Java class of the same name, with Rust's default mapping where it is
//! Java's and an option where Java has an annotation; the schemas are
//! Java's, schema for schema.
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
//! The parity driver's `produce-mapped` publishes this model through the
//! derive, and the suite's `produce/object-mapper` check compares the blobs
//! with Java's object mapper's.

#![allow(dead_code, reason = "each example uses part of the shared model")]

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;

use hollow_native::Hollow;

/// Java's `enum Genre`.
#[derive(Hollow, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Genre {
    /// `DRAMA`.
    #[hollow(name = "DRAMA")]
    Drama,
    /// `COMEDY`.
    #[hollow(name = "COMEDY")]
    Comedy,
    /// `ACTION`.
    #[hollow(name = "ACTION")]
    Action,
    /// `DOCUMENTARY`.
    #[hollow(name = "DOCUMENTARY")]
    Documentary,
}

/// Java's `Person`: `@HollowPrimaryKey(fields = {"id"})`.
#[derive(Hollow, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Person {
    #[hollow(key)]
    pub(crate) id: i64,
    /// `@HollowInline String name`.
    #[hollow(inline)]
    pub(crate) name: String,
}

/// Java's `Studio`, a nested object several movies share.
#[derive(Hollow, Clone, Debug, PartialEq)]
pub(crate) struct Studio {
    /// `String name`: a reference to `String`.
    pub(crate) name: String,
    #[hollow(inline)]
    pub(crate) country: String,
}

/// Java's `Country`.
#[derive(Hollow, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Country {
    #[hollow(inline)]
    pub(crate) code: String,
}

/// Java's `ReleaseInfo`, named `Release`, with a key through a reference
/// (so no typed key) and four shards.
#[derive(Hollow, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[hollow(name = "Release", primary_key = "country.code, year", shards = 4)]
pub(crate) struct ReleaseInfo {
    pub(crate) country: Country,
    pub(crate) year: i32,
}

/// Java's `Movie`: `@HollowPrimaryKey(fields = {"id"})`, a field of every
/// mapping, each commented with its Java declaration.
#[derive(Hollow, Clone, Debug, PartialEq)]
pub(crate) struct Movie {
    #[hollow(key)]
    pub(crate) id: i64, // long
    pub(crate) year: i32,      // int
    pub(crate) runtime: i16,   // short
    pub(crate) age_rating: i8, // byte
    pub(crate) grade: u16,     // char
    pub(crate) released: bool, // boolean
    pub(crate) rating: f32,    // float
    pub(crate) score: f64,     // double
    pub(crate) title: String,  // String
    #[hollow(inline)]
    pub(crate) code: String, // @HollowInline String
    #[hollow(type_name = "MovieTitle")]
    pub(crate) original_title: String, // @HollowTypeName(name = "MovieTitle") String
    pub(crate) tagline: Option<String>, // String, null
    pub(crate) budget: Option<i32>, // Integer
    #[hollow(inline)]
    pub(crate) box_office: Option<i64>, // @HollowInline Long
    pub(crate) sequel_number: Option<i16>, // Short
    pub(crate) region: Option<i8>, // Byte
    pub(crate) initial: Option<u16>, // Character
    pub(crate) color: Option<bool>, // Boolean
    pub(crate) aspect: Option<f32>, // Float
    pub(crate) gross: Option<f64>, // Double
    pub(crate) views: Option<i64>, // Long
    pub(crate) poster: Option<Vec<u8>>, // byte[]
    pub(crate) genre: Genre,   // Genre
    pub(crate) premiere: Option<SystemTime>, // Date
    pub(crate) studio: Option<Arc<Studio>>, // Studio, shared by several movies
    pub(crate) cast: Option<Vec<Person>>, // List<Person>
    pub(crate) tags: HashSet<String>, // Set<String>
    pub(crate) crew: HashSet<Person>, // Set<Person>
    #[hollow(type_name = "CrewByName", hash_key = "name")]
    pub(crate) crew_by_name: HashSet<Person>, // @HollowTypeName @HollowHashKey Set<Person>
    pub(crate) ratings: HashMap<String, i32>, // Map<String, Integer>
    #[hollow(
        type_name = "Awards",
        key_type_name = "AwardName",
        value_type_name = "AwardYear"
    )]
    pub(crate) awards: HashMap<String, i32>, // @HollowMapTypeName Map<String, Integer>
    #[hollow(element_type_name = "Keyword")]
    pub(crate) keywords: Vec<String>, // @HollowCollectionTypeName(elementTypeName = "Keyword")
    #[hollow(shards = 2)]
    pub(crate) releases: HashSet<ReleaseInfo>, // @HollowShardLargeType(numShards = 2) Set<ReleaseInfo>
    #[hollow(skip)]
    pub(crate) cache: String, // transient
    #[hollow(skip)]
    pub(crate) note: String, // @HollowTransient
}
