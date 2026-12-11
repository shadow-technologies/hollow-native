// SPDX-License-Identifier: Apache-2.0

//! The samples of `docs/rust/model-data.md`: how Rust types map to Hollow
//! schemas.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::error::Error;
use std::io::Write;
use std::time::SystemTime;

use hollow_native::Hollow;
use hollow_native::model::{HollowType, Model, SetOf};
use hollow_native::producer::{Producer, Publisher};
use hollow_native::schema;
use hollow_native::write::WriteState;

use crate::movie::Actor;

fn print_schemas<T: HollowType>(out: &mut impl Write) -> Result<(), Box<dyn Error>> {
    for schema in Model::<T>::new()?.schemas() {
        writeln!(out, "{schema}")?;
    }
    Ok(())
}

#[derive(Hollow)]
struct Measurement {
    count: i32,
    total: i64,
    ratio: f32,
    precise: f64,
    valid: bool,
    label: String, // a reference to String
    #[hollow(inline)]
    code: String, // stored in the record
    payload: Vec<u8>, // bytes, never null
    attachment: Option<Vec<u8>>, // bytes; None is null
    optional: Option<i32>, // a reference to Integer; None is null
    #[hollow(inline)]
    inlined: Option<i32>, // stored in the record; None is null
    taken: SystemTime, // a reference to Date
}

fn add_refused(out: &mut impl Write) -> Result<(), Box<dyn Error>> {
    let state = WriteState::new();
    let mut writer = state.writer();
    let measurement = Measurement {
        count: i32::MIN, // Hollow reads it as null: refused
        total: 0,
        ratio: 0.0,
        precise: 0.0,
        valid: true,
        label: String::new(),
        code: String::new(),
        payload: Vec::new(),
        attachment: None,
        optional: None,
        inlined: None,
        taken: SystemTime::UNIX_EPOCH,
    };
    if let Err(err) = writer.add(&measurement) {
        writeln!(out, "{err}")?;
    }
    Ok(())
}

#[derive(Hollow)]
#[hollow(primary_key = "show, country")]
struct ShowRating {
    show: Show,
    country: String,
    value: String,
}

#[derive(Hollow)]
struct Award {
    #[hollow(type_name = "AwardName")]
    name: String,
    movie_id: i64,
    actor_id: i64,
}

#[derive(Hollow)]
struct Show {
    #[hollow(key)]
    id: i64,
    #[hollow(type_name = "Genre")]
    category: Category,
    #[hollow(element_type_name = "Tag")]
    tags: BTreeSet<String>,
    #[hollow(key_type_name = "Region", value_type_name = "Rating")]
    ratings: BTreeMap<String, i32>,
    seasons: Vec<Season>,
    #[hollow(skip)]
    cache: Vec<u8>, // not part of the data model
}

#[derive(Hollow)]
struct Category {
    name: String,
}

#[derive(Hollow)]
struct Season {
    number: i32,
    episodes: i32,
}

/// Named by its `name` option rather than by its Rust name.
#[derive(Hollow)]
#[hollow(name = "ProductionCompany")]
struct Studio {
    #[hollow(inline)]
    name: String,
}

#[derive(Hollow)]
struct Credits {
    cast: HashSet<Actor>, // hashed by Actor's primary key
    #[hollow(type_name = "ActorsByName", hash_key = "actorName")]
    by_name: HashSet<Actor>, // hashed by name
    roles: BTreeMap<String, Actor>, // keys hashed by String's value
}

/// A rating with a float, which has no total order: its sets are `SetOf`s.
#[derive(Hollow, Clone, PartialEq)]
struct Score {
    #[hollow(inline)]
    source: String,
    value: f64,
}

#[derive(Hollow)]
struct Review {
    scores: SetOf<Score>, // a set, added in the order of its Vec
    #[hollow(element(type_name = "ScoreSet", hash_key = ""))]
    history: Vec<SetOf<Score>>, // a list of sets hashed by ordinal
}

/// An enum: its type has the single field `_name`. A model shared with
/// Java names the variants as Java's constants are named.
#[derive(Hollow, Debug, PartialEq)]
enum MaturityRating {
    #[hollow(name = "G")]
    General,
    #[hollow(name = "PG")]
    ParentalGuidance,
    #[hollow(name = "R")]
    Restricted,
}

/// The primary key and the shard count, as Java's `@HollowPrimaryKey` and
/// `@HollowShardLargeType` annotations declare them on a class.
#[derive(Hollow)]
#[hollow(primary_key = "showId, number", shards = 4)]
struct Episode {
    show_id: i64,
    number: i32,
    rating: MaturityRating,
    air_date: SystemTime,
}

/// A module that shares part of what it maps.
mod catalog {
    use hollow_native::Hollow;

    /// The handle, `ListingRef`, has the struct's visibility, and each
    /// getter its field's: `title()` is visible in the crate, `cost()` in
    /// this module only.
    #[derive(Hollow)]
    pub(crate) struct Listing {
        #[hollow(key)]
        pub(crate) id: i64,
        #[hollow(inline)]
        pub(crate) title: String,
        pub(crate) region: Region, // at least as visible as Listing
        cost: i64,
    }

    /// A field's type is at least as visible as the struct: `Region` is
    /// `pub(crate)` because `Listing` is.
    #[derive(Hollow)]
    pub(crate) struct Region {
        #[hollow(inline)]
        pub(crate) code: String,
    }

    impl Listing {
        pub(crate) fn new(id: i64, title: &str, region: &str, cost: i64) -> Listing {
            let code = region.to_owned();
            Listing {
                id,
                title: title.to_owned(),
                region: Region { code },
                cost,
            }
        }
    }

    /// What the module offers outside it for its private field.
    pub(crate) fn is_free(listing: ListingRef<'_>) -> bool {
        listing.cost() == Some(0)
    }
}

const MOVIE_SCHEMA_TEXT: &str = "
Movie @PrimaryKey(id) {
    long id;
    string title;
    int releaseYear;
    SetOfActor actors;
}

SetOfActor Set<Actor> @HashKey(actorId);

Actor @PrimaryKey(actorId) {
    long actorId;
    string actorName;
}
";

fn new_producer_from_schema_text(
    publisher: impl Publisher + 'static,
) -> Result<Producer, Box<dyn Error>> {
    let schemas = schema::parse_all(MOVIE_SCHEMA_TEXT)?;
    let mut producer = Producer::builder(publisher).build()?;
    producer.initialize_data_model(&schemas)?;
    Ok(producer)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use hollow_native::producer::InMemoryPublisher;
    use hollow_native::write;

    use super::*;
    use crate::movie::Movie;
    use crate::testing::check_output;

    #[test]
    fn model_data() {
        let mut out = Vec::new();
        print_schemas::<Measurement>(&mut out).unwrap();
        writeln!(out, "--- refused").unwrap();
        add_refused(&mut out).unwrap();
        writeln!(out, "--- keys").unwrap();
        print_schemas::<ShowRating>(&mut out).unwrap();
        writeln!(out, "--- names").unwrap();
        print_schemas::<Award>(&mut out).unwrap();
        writeln!(out, "---").unwrap();
        print_schemas::<Show>(&mut out).unwrap();
        writeln!(out, "---").unwrap();
        print_schemas::<Studio>(&mut out).unwrap();
        writeln!(out, "--- hash keys").unwrap();
        print_schemas::<Credits>(&mut out).unwrap();
        writeln!(out, "--- no total order").unwrap();
        print_schemas::<Review>(&mut out).unwrap();
        writeln!(out, "--- enums").unwrap();
        print_schemas::<Episode>(&mut out).unwrap();
        check_output("model-data", &String::from_utf8(out).unwrap());
    }

    /// A skipped field is not mapped: `read_owned` fills it with its default.
    #[test]
    fn skip() {
        let show = Show {
            id: 1,
            category: Category {
                name: "Drama".into(),
            },
            tags: BTreeSet::new(),
            ratings: BTreeMap::new(),
            seasons: Vec::new(),
            cache: vec![1, 2, 3],
        };
        let state = WriteState::new();
        state.writer().add(&show).unwrap();
        assert_eq!(show.cache.len(), 3);
    }

    /// Getters have their fields' visibility: the crate reads `title()`
    /// and the module's `is_free`, not `cost()`.
    #[test]
    fn visibility() {
        let mut state = WriteState::new();
        state
            .writer()
            .add(&catalog::Listing::new(1, "The Matrix", "US", 0))
            .unwrap();
        let mut snapshot = Vec::new();
        state.write_snapshot(&mut snapshot).unwrap();
        let read = hollow_native::read::ReadState::read_snapshot(&snapshot[..]).unwrap();
        let view = Model::<catalog::Listing>::new().unwrap().bind(&read);
        let listing = view.all().next().unwrap();
        assert_eq!(listing.title().unwrap(), "The Matrix");
        assert_eq!(listing.region().and_then(|r| r.code()).unwrap(), "US");
        assert!(catalog::is_free(listing));
        assert_eq!(listing.id(), Some(1));
    }

    /// The schema text declares the schemas `Movie` maps to, so the
    /// producer accepts `Movie` values.
    #[test]
    fn schema_text() {
        let mut producer = new_producer_from_schema_text(InMemoryPublisher::new()).unwrap();
        producer
            .run_cycle(|cycle| {
                cycle.writer().add(&Movie {
                    id: 1,
                    title: "The Matrix".into(),
                    release_year: 1999,
                    actors: HashSet::new(),
                })?;
                Ok::<(), write::Error>(())
            })
            .unwrap();
        let mut mapped = Model::<Movie>::new().unwrap().schemas().to_vec();
        let mut parsed = schema::parse_all(MOVIE_SCHEMA_TEXT).unwrap();
        mapped.sort_by(|a, b| a.name().cmp(b.name()));
        parsed.sort_by(|a, b| a.name().cmp(b.name()));
        assert_eq!(mapped, parsed);
    }
}
