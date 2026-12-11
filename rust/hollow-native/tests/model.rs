// SPDX-License-Identifier: Apache-2.0

//! The typed layer end to end, on the derived models of `examples/models/`
//! and small ones: describing models (Java's mapping rules and their
//! errors), adding values with the object mapper (and what it refuses),
//! writing snapshots and deltas, and reading back through typed handles and
//! `read_owned`, with typed indexes and view updates.

#![allow(dead_code, reason = "each test uses part of the models")]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use hollow_native::index;
use hollow_native::model::{self, HashIndex, Model, PrimaryKeyIndex, UniqueIndex, View};
use hollow_native::read::ReadState;
use hollow_native::schema::{self, Schema};
use hollow_native::write::{self, WriteState};

#[path = "../examples/models/mapped.rs"]
mod mapped;
#[path = "../examples/models/mapped_data.rs"]
mod mapped_data;
#[path = "../examples/models/movie.rs"]
mod movie;
#[path = "../src/test_util.rs"]
mod test_util;

use test_util::Rng;

/// Small models for the rules the two big ones do not show.
mod small {
    #![allow(dead_code)]

    use std::collections::{HashMap, HashSet};

    use hollow_native::Hollow;

    /// Every integer type, inline.
    #[derive(Hollow, Clone, Debug, PartialEq)]
    pub(crate) struct Integers {
        pub(crate) i8_: i8,
        pub(crate) i16_: i16,
        pub(crate) i32_: i32,
        pub(crate) i64_: i64,
        pub(crate) u8_: u8,
        pub(crate) u16_: u16,
        pub(crate) u32_: u32,
        pub(crate) u64_: u64,
    }

    /// Floats, boxed scalars in lists, dates.
    #[derive(Hollow, Clone, Debug)]
    pub(crate) struct Values {
        pub(crate) f: f32,
        pub(crate) d: f64,
        pub(crate) numbers: Vec<i32>,
        pub(crate) when: std::time::SystemTime,
        pub(crate) maybe: Option<i64>,
    }

    /// `X { int x; }` and, named `X` too, `{ long y; }`: a name conflict.
    #[derive(Hollow)]
    #[hollow(name = "X")]
    pub(crate) struct ShortX {
        pub(crate) x: i32,
    }
    #[derive(Hollow)]
    #[hollow(name = "X")]
    pub(crate) struct LongX {
        pub(crate) y: i64,
    }
    #[derive(Hollow)]
    pub(crate) struct Conflict {
        pub(crate) a: ShortX,
        pub(crate) b: LongX,
    }

    /// The same schema under one name twice: not a conflict.
    #[derive(Hollow)]
    pub(crate) struct Same {
        pub(crate) a: ShortX,
        pub(crate) b: ShortX,
    }

    /// A struct with one field `v` of type `$fty`, with the field options
    /// and the struct options the test gives, to check them.
    macro_rules! with_options {
        ($ty:ident, $fty:ty, #[hollow($($field:tt)*)] $(, #[hollow($($object:tt)*)])?) => {
            #[derive(Hollow)]
            $(#[hollow($($object)*)])?
            pub(crate) struct $ty {
                #[hollow($($field)*)]
                pub(crate) v: $fty,
            }
        };
    }

    with_options!(TypeNameInline, i32, #[hollow(type_name = "N")]);
    with_options!(HashKeyList, Vec<i32>, #[hollow(hash_key = "value")]);
    with_options!(ElementOnMap, HashMap<String, i32>, #[hollow(element_type_name = "E")]);
    with_options!(KeyNameOnSet, HashSet<String>, #[hollow(key_type_name = "K")]);
    with_options!(ShardsOnObject, ShortX, #[hollow(shards = 2)]);
    with_options!(BadPrimaryKey, ShortX, #[hollow()], #[hollow(primary_key = "v.nope")]);
    with_options!(GoodPathKey, ShortX, #[hollow()], #[hollow(primary_key = "v")]);
    with_options!(BadHashKey, HashSet<String>, #[hollow(hash_key = "text")]);
    with_options!(NoHashKey, HashSet<String>, #[hollow(hash_key = "")]);
    with_options!(ShardsTwo, Vec<ShortX>, #[hollow(shards = 2)]);
    with_options!(ShardsFour, Vec<ShortX>, #[hollow(shards = 4)]);

    /// Two pins of `ListOfX` that differ.
    #[derive(Hollow)]
    pub(crate) struct ShardConflict {
        pub(crate) a: ShardsTwo,
        pub(crate) b: ShardsFour,
    }
}

/// Two fields with one name: refused by the derive at compile time, and by
/// describing for an implementation written by hand, as this one is.
struct Twice;

impl model::HollowType for Twice {
    type TypeView = ();
    type Value<'a> = ();

    fn type_name() -> std::borrow::Cow<'static, str> {
        "Twice".into()
    }

    fn describe(cx: &mut model::Describe<'_>) -> Result<(), model::Error> {
        let mut o = cx.object(&model::ObjectOptions::new());
        o.field::<i32, model::Standard>("same", &model::FieldOptions::new())?;
        o.field::<i32, model::Standard>("same", &model::FieldOptions::new())?;
        o.finish()
    }

    fn add(&self, _: &mut model::AddContext<'_, '_>) -> Result<u32, write::Error> {
        unreachable!("never added")
    }

    fn bind(_: &mut model::BindContext<'_>) {}

    fn populated_ordinals(_: &()) -> Option<&hollow_native::read::OrdinalSet> {
        None
    }

    fn get(_: &(), _: u32) -> Option<()> {
        None
    }

    fn read_owned(_: ()) -> Result<Twice, model::Error> {
        Ok(Twice)
    }
}

/// A type referring to itself. A derived one does not compile (its bound
/// view would be infinitely nested), so this one is written by hand with a
/// view that is not, to check that describing reports the cycle.
struct Loop;

impl model::HollowType for Loop {
    type TypeView = ();
    type Value<'a> = ();

    fn type_name() -> std::borrow::Cow<'static, str> {
        "Loop".into()
    }

    fn describe(cx: &mut model::Describe<'_>) -> Result<(), model::Error> {
        let mut o = cx.object(&model::ObjectOptions::new());
        o.field::<Loop, model::Standard>("next", &model::FieldOptions::new())?;
        o.finish()
    }

    fn add(&self, _: &mut model::AddContext<'_, '_>) -> Result<u32, write::Error> {
        unreachable!("never added")
    }

    fn bind(_: &mut model::BindContext<'_>) {}

    fn populated_ordinals(_: &()) -> Option<&hollow_native::read::OrdinalSet> {
        None
    }

    fn get(_: &(), _: u32) -> Option<()> {
        None
    }

    fn read_owned(_: ()) -> Result<Loop, model::Error> {
        Ok(Loop)
    }
}

impl model::Field for Loop {
    type View = ();
    type Value<'a> = ();

    fn describe(cx: &mut model::FieldDescribe<'_>) -> Result<(), model::Error> {
        cx.reference::<Loop>()
    }

    fn write(&self, _: &mut model::FieldWriter<'_, '_>) -> Result<(), write::Error> {
        unreachable!("never added")
    }

    fn bind(_: &mut model::FieldBind<'_>) {}

    fn get<'a>(_: &'a (), _: hollow_native::read::ObjectRecord<'a>) -> Option<()> {
        None
    }

    fn read_owned(_: Option<()>) -> Result<Loop, model::Error> {
        Ok(Loop)
    }
}

/// The schemas' text, one per line.
fn text(schemas: &[Schema]) -> Vec<String> {
    schemas
        .iter()
        .map(|s| {
            s.to_string()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

/// Writes `state`'s snapshot and reads it back.
fn snapshot(state: &mut WriteState) -> ReadState {
    let mut blob = Vec::new();
    state.write_snapshot(&mut blob).expect("snapshot");
    ReadState::read_snapshot(&blob[..]).expect("read snapshot")
}

/// Writes `state`'s delta and applies it to `previous`.
fn delta(state: &mut WriteState, previous: &ReadState) -> ReadState {
    let mut blob = Vec::new();
    state.write_delta(&mut blob).expect("delta");
    previous.apply_delta(&blob[..]).expect("apply delta")
}

// -------------------------------------------------------------------- //
// Describing

#[test]
fn the_movie_model_maps_to_the_documentations_schemas() {
    let movies = Model::<movie::Movie>::new().unwrap();
    assert_eq!(movies.type_name(), "Movie");
    assert_eq!(
        text(movies.schemas()),
        [
            "Actor @PrimaryKey(actorId) { long actorId; string actorName; }",
            "SetOfActor Set<Actor> @HashKey(actorId);",
            "Movie @PrimaryKey(id) { long id; string title; int releaseYear; SetOfActor actors; }",
        ]
    );
    assert_eq!(movies.shard_counts().count(), 0);
}

/// Java's `HollowObjectMapper` gives these schemas for `Mapped.java` (the
/// parity suite's `produce/object-mapper` compares them with Java's): the
/// boxed types, renamed types and elements, collection names from the
/// default element names, default and declared hash keys, a key through a
/// reference, and the shard pins.
#[test]
fn the_object_mapper_model_maps_as_java_maps_it() {
    let movies = Model::<mapped::Movie>::new().unwrap();
    let schemas = text(movies.schemas());
    let find = |name: &str| {
        schemas
            .iter()
            .find(|s| s.starts_with(&format!("{name} ")))
            .unwrap_or_else(|| panic!("no {name} in {schemas:#?}"))
            .clone()
    };
    for (name, want) in [
        ("Integer", "Integer { int value; }"),
        ("Short", "Short { int value; }"),
        ("Byte", "Byte { int value; }"),
        ("Character", "Character { int value; }"),
        ("Long", "Long { long value; }"),
        ("Boolean", "Boolean { boolean value; }"),
        ("Float", "Float { float value; }"),
        ("Double", "Double { double value; }"),
        ("Date", "Date { long value; }"),
        ("Genre", "Genre { string _name; }"),
        ("MovieTitle", "MovieTitle { string value; }"),
        ("Studio", "Studio { String name; string country; }"),
        ("Person", "Person @PrimaryKey(id) { long id; string name; }"),
        ("ListOfPerson", "ListOfPerson List<Person>;"),
        ("SetOfString", "SetOfString Set<String> @HashKey(value);"),
        ("SetOfPerson", "SetOfPerson Set<Person> @HashKey(id);"),
        ("CrewByName", "CrewByName Set<Person> @HashKey(name);"),
        (
            "MapOfStringToInteger",
            "MapOfStringToInteger Map<String,Integer> @HashKey(value);",
        ),
        ("AwardName", "AwardName { string value; }"),
        ("AwardYear", "AwardYear { int value; }"),
        ("Awards", "Awards Map<AwardName,AwardYear> @HashKey(value);"),
        ("Keyword", "Keyword { string value; }"),
        ("ListOfString", "ListOfString List<Keyword>;"),
        (
            "Release",
            "Release @PrimaryKey(country.code, year) { Country country; int year; }",
        ),
        (
            "SetOfRelease",
            "SetOfRelease Set<Release> @HashKey(country.code, year);",
        ),
    ] {
        assert_eq!(find(name), want);
    }
    assert!(find("Movie").starts_with(
        "Movie @PrimaryKey(id) { long id; int year; int runtime; int ageRating; int grade; boolean released; float rating; double score; String title; string code; MovieTitle originalTitle; String tagline; Integer budget; long boxOffice; Short sequelNumber;"
    ));
    // Each type once, each after the types it references.
    let names: Vec<&str> = movies.schemas().iter().map(Schema::name).collect();
    let unique: HashSet<&str> = names.iter().copied().collect();
    assert_eq!(unique.len(), names.len());
    assert_eq!(names.last(), Some(&"Movie"));
    let position = |n: &str| names.iter().position(|&m| m == n).unwrap();
    assert!(position("Country") < position("Release"));
    assert!(position("Release") < position("SetOfRelease"));
    assert_eq!(
        movies.shard_counts().collect::<Vec<_>>(),
        [("Release", 4), ("SetOfRelease", 2)]
    );
}

/// Go's `TestStructIntegerKinds`: Java's field types for each width.
#[test]
fn integers_map_to_int_and_long_by_width() {
    let model = Model::<small::Integers>::new().unwrap();
    assert_eq!(
        text(model.schemas()),
        ["Integers { int i8; int i16; int i32; long i64; int u8; int u16; long u32; long u64; }"]
    );
}

/// Go's `TestStructSchemaConflictsAndCycles`.
#[test]
fn name_conflicts_and_cycles_are_refused() {
    match Model::<small::Conflict>::new() {
        Err(model::Error::NameConflict {
            type_name,
            first,
            second,
        }) => {
            assert_eq!(type_name, "X");
            assert_eq!(text(&[(*first).clone()])[0], "X { int x; }");
            assert_eq!(text(&[(*second).clone()])[0], "X { long y; }");
        }
        other => panic!("{other:?}"),
    }
    // The same schema under one name, from two fields, is not a conflict.
    let same = Model::<small::Same>::new().unwrap();
    assert_eq!(text(same.schemas()), ["X { int x; }", "Same { X a; X b; }"]);
    match Model::<Loop>::new() {
        Err(model::Error::CircularReference { path }) => assert_eq!(path, "Loop.next -> Loop"),
        Err(other) => panic!("{other:?}"),
        Ok(_) => panic!("a cycle was accepted"),
    }
}

/// Options that do not apply to the field's type, key paths that do not
/// resolve, shard pins that conflict or are not powers of two, a name used
/// twice: each refused when the model is described, naming the place.
#[test]
fn invalid_options_are_refused_naming_the_field() {
    fn invalid<T: model::HollowType>() -> (String, String, &'static str) {
        match Model::<T>::new() {
            Err(model::Error::InvalidOption {
                type_name,
                field,
                reason,
            }) => (type_name, field, reason),
            Err(other) => panic!("{}: {other:?}", std::any::type_name::<T>()),
            Ok(_) => panic!("{}: accepted", std::any::type_name::<T>()),
        }
    }
    let (t, f, r) = invalid::<small::TypeNameInline>();
    assert_eq!((t.as_str(), f.as_str()), ("TypeNameInline", "v"));
    assert!(r.contains("type_name"), "{r}");
    assert!(invalid::<small::HashKeyList>().2.contains("hash_key"));
    assert!(
        invalid::<small::ElementOnMap>()
            .2
            .contains("element_type_name")
    );
    assert!(invalid::<small::KeyNameOnSet>().2.contains("key_type_name"));
    assert!(invalid::<small::ShardsOnObject>().2.contains("shards"));

    // `shards = 3` is refused by the derive; a root's options are not.
    match Model::<Vec<i32>>::with_options(model::FieldOptions::new().with_shards(3)) {
        Err(model::Error::ShardConflict {
            first: 3,
            second: 3,
            ..
        }) => {}
        other => panic!("{other:?}"),
    }
    match Model::<small::ShardConflict>::new() {
        Err(model::Error::ShardConflict {
            type_name,
            first: 2,
            second: 4,
        }) => assert_eq!(type_name, "ListOfX"),
        other => panic!("{other:?}"),
    }
    match Model::<small::BadPrimaryKey>::new() {
        Err(model::Error::InvalidKeyPath {
            type_name,
            path,
            reason,
        }) => {
            assert_eq!(
                (type_name.as_str(), path.as_str()),
                ("BadPrimaryKey", "v.nope")
            );
            assert_eq!(reason, "no field nope in X");
        }
        other => panic!("{other:?}"),
    }
    match Model::<small::BadHashKey>::new() {
        Err(model::Error::InvalidKeyPath {
            type_name, path, ..
        }) => {
            assert_eq!((type_name.as_str(), path.as_str()), ("String", "text"));
        }
        other => panic!("{other:?}"),
    }
    match Model::<Twice>::new() {
        Err(model::Error::InvalidSchema(schema::SchemaError::DuplicateField { field, .. })) => {
            assert_eq!(field, "same");
        }
        other => panic!("{other:?}"),
    }
    // A path ending at a reference expands into its single field.
    Model::<small::GoodPathKey>::new().unwrap();
    // `hash_key = ""` declares no hash key.
    assert_eq!(
        text(Model::<small::NoHashKey>::new().unwrap().schemas())[1],
        "SetOfString Set<String>;"
    );
}

/// A root type under another name, and a collection as the root.
#[test]
fn a_model_root_takes_field_options() {
    let cast = Model::<Vec<movie::Actor>>::with_options(
        model::FieldOptions::new().with_type_name("CastList"),
    )
    .unwrap();
    assert_eq!(cast.type_name(), "CastList");
    assert_eq!(text(cast.schemas())[1], "CastList List<Actor>;");
    let tags = Model::<BTreeSet<String>>::with_options(
        model::FieldOptions::new().with_hash_key(&[]).with_shards(8),
    )
    .unwrap();
    assert_eq!(text(tags.schemas())[1], "SetOfString Set<String>;");
    assert_eq!(
        tags.shard_counts().collect::<Vec<_>>(),
        [("SetOfString", 8)]
    );
    // Two Rust types mapping to one schema share it.
    let numbers = Model::<HashMap<i32, Vec<u32>>>::new().unwrap();
    assert_eq!(
        text(numbers.schemas()),
        [
            "Integer { int value; }",
            "Long { long value; }",
            "ListOfLong List<Long>;",
            "MapOfIntegerToListOfLong Map<Integer,ListOfLong> @HashKey(value);",
        ]
    );
}

// -------------------------------------------------------------------- //
// Adding and reading back

/// A random movie of the object-mapper model: every field, nulls, empty
/// and shared collections, non-ASCII strings, extreme values.
fn random_movie(rng: &mut Rng, id: i64, studios: &[Arc<mapped::Studio>]) -> mapped::Movie {
    let words = [
        "",
        "a",
        "é",
        "日本語",
        "🎬 film",
        "tab\tnew\nline",
        "\"quoted\\\"",
    ];
    let word =
        |rng: &mut Rng| -> String { (*rng.pick(&words)).to_owned() + &rng.below(5).to_string() };
    let person = |rng: &mut Rng| mapped::Person {
        id: rng.below(20) as i64,
        name: format!("P{}", rng.below(3)),
    };
    let release = |rng: &mut Rng| mapped::ReleaseInfo {
        country: mapped::Country {
            code: ["US", "UK", "FR", "日本"][rng.index(4)].to_owned(),
        },
        year: 1900 + rng.below(150) as i32,
    };
    let some = |rng: &mut Rng| !rng.one_in(4);
    mapped::Movie {
        id,
        year: [i32::MIN + 1, -1, 0, 1999, i32::MAX][rng.index(5)],
        runtime: [i16::MIN, -1, 0, 90, i16::MAX][rng.index(5)],
        age_rating: [i8::MIN, 0, 18, i8::MAX][rng.index(4)],
        grade: [0u16, 65, u16::MAX][rng.index(3)],
        released: rng.one_in(2),
        rating: [0.0f32, -1.5, f32::INFINITY, f32::MIN_POSITIVE][rng.index(4)],
        score: [0.0f64, -0.0, 1e300, f64::NEG_INFINITY][rng.index(4)],
        title: word(rng),
        code: word(rng),
        original_title: word(rng),
        tagline: some(rng).then(|| word(rng)),
        budget: some(rng).then(|| [i32::MIN + 1, 0, i32::MAX][rng.index(3)]),
        box_office: some(rng).then(|| [i64::MIN + 1, 0, i64::MAX][rng.index(3)]),
        sequel_number: some(rng).then(|| [i16::MIN, 3][rng.index(2)]),
        region: some(rng).then(|| [i8::MIN, -2][rng.index(2)]),
        initial: some(rng).then(|| [0u16, 0xd800, 97][rng.index(3)]),
        color: some(rng).then(|| rng.one_in(2)),
        aspect: some(rng).then_some(1.5),
        gross: some(rng).then_some(-2.5e-300),
        views: some(rng).then(|| rng.next_u64() as i64 >> 1),
        poster: some(rng).then(|| (0..rng.below(4)).map(|b| b as u8).collect()),
        genre: [
            mapped::Genre::Drama,
            mapped::Genre::Comedy,
            mapped::Genre::Action,
            mapped::Genre::Documentary,
        ][rng.index(4)],
        premiere: some(rng).then(|| {
            let millis = rng.below(4_000_000_000_000);
            if rng.one_in(3) {
                SystemTime::UNIX_EPOCH - Duration::from_millis(millis)
            } else {
                SystemTime::UNIX_EPOCH + Duration::from_millis(millis)
            }
        }),
        studio: some(rng).then(|| Arc::clone(rng.pick(studios))),
        cast: some(rng).then(|| (0..rng.below(4)).map(|_| person(rng)).collect()),
        tags: (0..rng.below(4)).map(|_| word(rng)).collect(),
        crew: (0..rng.below(4)).map(|_| person(rng)).collect(),
        crew_by_name: (0..rng.below(3)).map(|_| person(rng)).collect(),
        ratings: (0..rng.below(3))
            .map(|_| (word(rng), rng.below(100) as i32))
            .collect(),
        awards: (0..rng.below(3))
            .map(|_| (word(rng), 1900 + rng.below(100) as i32))
            .collect(),
        keywords: (0..rng.below(4)).map(|_| word(rng)).collect(),
        releases: (0..rng.below(3)).map(|_| release(rng)).collect(),
        cache: String::new(),
        note: String::new(),
    }
}

/// Reads every movie of `state` back, by id.
fn read_back(view: &View<mapped::Movie>) -> BTreeMap<i64, mapped::Movie> {
    view.all()
        .map(|m| {
            let movie = m.read_owned().expect("read_owned");
            (movie.id, movie)
        })
        .collect()
}

/// Checks the typed getters of `handle` against `movie`.
fn check_handle(handle: mapped::MovieRef<'_>, movie: &mapped::Movie) {
    assert_eq!(handle.id(), Some(movie.id));
    assert_eq!(handle.runtime(), Some(i32::from(movie.runtime)));
    assert_eq!(handle.grade(), Some(i32::from(movie.grade)));
    assert_eq!(
        handle.title().map(String::from).as_deref(),
        Some(&*movie.title)
    );
    assert_eq!(
        handle.code().map(String::from).as_deref(),
        Some(&*movie.code)
    );
    assert_eq!(handle.tagline().map(String::from), movie.tagline);
    assert_eq!(handle.budget(), movie.budget);
    assert_eq!(handle.box_office(), movie.box_office);
    assert_eq!(handle.sequel_number(), movie.sequel_number.map(i32::from));
    assert_eq!(handle.initial(), movie.initial.map(i32::from));
    assert_eq!(handle.poster(), movie.poster.as_deref());
    assert_eq!(handle.genre().and_then(|g| g.get()), Some(movie.genre));
    assert_eq!(handle.premiere(), movie.premiere);
    assert_eq!(
        handle.studio().and_then(|s| s.name()).map(String::from),
        movie.studio.as_ref().map(|s| s.name.clone())
    );
    assert_eq!(
        handle.cast().map(|c| c.len()),
        movie.cast.as_ref().map(Vec::len)
    );
    let tags: HashSet<String> = handle.tags().unwrap().iter().map(String::from).collect();
    assert_eq!(tags, movie.tags);
    // Hash-key lookups inside sets and maps.
    let crew = handle.crew().unwrap();
    for p in &movie.crew {
        assert_eq!(crew.find(p.id).and_then(|h| h.id()), Some(p.id));
    }
    assert!(crew.find(-1i64).is_none());
    let by_name = handle.crew_by_name().unwrap();
    for p in &movie.crew_by_name {
        assert_eq!(
            by_name
                .find(p.name.as_str())
                .and_then(|h| h.name())
                .map(String::from),
            Some(p.name.clone())
        );
    }
    let ratings = handle.ratings().unwrap();
    for (k, v) in &movie.ratings {
        assert_eq!(ratings.find(k.as_str()).map(|(_, v)| v), Some(*v));
    }
    let releases = handle.releases().unwrap();
    for r in &movie.releases {
        let found = releases.find((r.country.code.as_str(), r.year));
        assert_eq!(found.and_then(|h| h.year()), Some(r.year));
    }
}

/// Values added with the mapper read back equal, through typed handles and
/// through `read_owned`, from a snapshot and through a delta (Go's
/// `TestAddStruct`, `TestReadSnapshotsAndDeltas`).
#[test]
fn values_round_trip_through_snapshots_and_deltas() {
    let mut rng = Rng::new(0x6d61_7070_6564);
    let studios: Vec<Arc<mapped::Studio>> = (0..3)
        .map(|k| {
            Arc::new(mapped::Studio {
                name: format!("Studio {k} ✓"),
                country: ["US", "UK", "FR"][k].to_owned(),
            })
        })
        .collect();
    let first: Vec<mapped::Movie> = (0..60)
        .map(|id| random_movie(&mut rng, id, &studios))
        .collect();
    let mut state = WriteState::new();
    {
        let mut writer = state.writer();
        for m in &first {
            writer.add(m).unwrap();
        }
    }
    let read1 = snapshot(&mut state);
    let model = Model::<mapped::Movie>::new().unwrap();
    let view1 = model.bind(&read1);
    let want: BTreeMap<i64, mapped::Movie> = first.iter().map(|m| (m.id, m.clone())).collect();
    assert_eq!(read_back(&view1), want);
    let index = PrimaryKeyIndex::new(&model, &read1).unwrap();
    for m in &first {
        check_handle(index.find(m.id).expect("found by id"), m);
    }
    // Shared sub-records are stored once.
    assert_eq!(
        read1
            .object_type("Studio")
            .unwrap()
            .populated_ordinals()
            .len(),
        3
    );

    // The next cycle: some movies removed, some changed, some added.
    state.prepare_for_next_cycle();
    let second: Vec<mapped::Movie> = (20..90)
        .map(|id| {
            if id < 60 && id % 3 != 0 {
                first[id as usize].clone()
            } else {
                random_movie(&mut rng, id, &studios)
            }
        })
        .collect();
    {
        let mut writer = state.writer();
        for m in &second {
            writer.add(m).unwrap();
        }
    }
    let read2 = delta(&mut state, &read1);
    let view2 = view1.updated(&read2);
    let want: BTreeMap<i64, mapped::Movie> = second.iter().map(|m| (m.id, m.clone())).collect();
    assert_eq!(read_back(&view2), want);
    assert_eq!(read_back(&model.bind(&snapshot(&mut state))), want);
    let index = index.updated_for_test(&read2);
    for m in &second {
        check_handle(index.find(m.id).expect("found by id after the delta"), m);
    }
    assert!(index.find(5).is_none(), "removed movie found");
    // The first view still reads the first version.
    assert_eq!(read_back(&view1).len(), 60);
}

/// `Updatable::updated`, named for the test.
trait UpdatedForTest: Sized {
    fn updated_for_test(&self, next: &ReadState) -> Self;
}

impl<T: hollow_native::index::Updatable> UpdatedForTest for T {
    fn updated_for_test(&self, next: &ReadState) -> T {
        self.updated(next).expect("update")
    }
}

/// The values the mapper refuses, as errors naming the type and field
/// (Go's `TestStructIntegerKinds`, the refused half).
#[test]
fn values_hollow_would_read_back_differently_are_refused() {
    let base = small::Integers {
        i8_: i8::MIN,
        i16_: i16::MIN,
        i32_: i32::MIN + 1,
        i64_: i64::MIN + 1,
        u8_: u8::MAX,
        u16_: u16::MAX,
        u32_: u32::MAX,
        u64_: i64::MAX as u64,
    };
    let state = WriteState::new();
    let mut writer = state.writer();
    writer.add(&base).unwrap();
    let refused = |v: &small::Integers| match state.writer().add(v) {
        Err(write::Error::Value {
            type_name, field, ..
        }) => format!("{type_name}.{field}"),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        refused(&small::Integers {
            i32_: i32::MIN,
            ..base.clone()
        }),
        "Integers.i32"
    );
    assert_eq!(
        refused(&small::Integers {
            i64_: i64::MIN,
            ..base.clone()
        }),
        "Integers.i64"
    );
    assert_eq!(
        refused(&small::Integers {
            u64_: i64::MAX as u64 + 1,
            ..base.clone()
        }),
        "Integers.u64"
    );
    let values = |numbers: Vec<i32>, when: SystemTime, maybe: Option<i64>| small::Values {
        f: 0.0,
        d: 0.0,
        numbers,
        when,
        maybe,
    };
    let refused = |v: &small::Values| match state.writer().add(v) {
        Err(write::Error::Value {
            type_name,
            field,
            reason,
        }) => (format!("{type_name}.{field}"), reason),
        other => panic!("{other:?}"),
    };
    let epoch = SystemTime::UNIX_EPOCH;
    assert_eq!(
        refused(&values(vec![1, i32::MIN], epoch, None)).0,
        "ListOfInteger.element"
    );
    assert_eq!(
        refused(&values(vec![], epoch, Some(i64::MIN))).0,
        "Values.maybe"
    );
    let (at, reason) = refused(&values(vec![], epoch + Duration::from_micros(1500), None));
    assert_eq!(at, "Values.when");
    assert!(reason.contains("millisecond"), "{reason}");
    // Millisecond times either side of the epoch are values.
    for when in [
        epoch + Duration::from_millis(1500),
        epoch - Duration::from_millis(1500),
    ] {
        state
            .writer()
            .add(&values(vec![], when, Some(i64::MAX)))
            .unwrap();
    }
    drop(writer);
    let mut state = state;
    let read = snapshot(&mut state);
    let view = Model::<small::Integers>::new().unwrap().bind(&read);
    // The extremes that are values read back as themselves (Java's mapper
    // stores null for i16::MIN, i8::MIN and 0u16; Rust's stores them).
    let back: Vec<small::Integers> = view.all().map(|i| i.read_owned().unwrap()).collect();
    assert_eq!(back, [base]);
}

/// NaN is a value, stored as Java's canonical NaN; null is another bit
/// pattern.
#[test]
fn nan_is_stored_as_a_value() {
    let mut state = WriteState::new();
    state
        .writer()
        .add(&small::Values {
            f: f32::NAN,
            d: -f64::NAN,
            numbers: vec![],
            when: SystemTime::UNIX_EPOCH,
            maybe: None,
        })
        .unwrap();
    let read = snapshot(&mut state);
    let view = Model::<small::Values>::new().unwrap().bind(&read);
    let v = view.all().next().unwrap();
    assert_eq!(v.f().map(f32::to_bits), Some(0x7fc0_0000));
    assert_eq!(v.d().map(f64::to_bits), Some(0x7ff8_0000_0000_0000));
    assert_eq!(v.maybe(), None);
    assert!(v.numbers().unwrap().is_empty());
}

/// The same values give the same blobs, whatever the order of a `HashSet`
/// or `HashMap` (they are added sorted).
#[test]
fn unordered_collections_are_added_deterministically() {
    let blob = |order: &[usize]| {
        let mut state = WriteState::new();
        let mut tags = HashSet::new();
        let mut ratings = HashMap::new();
        for &i in order {
            tags.insert(format!("tag{i}"));
            ratings.insert(format!("r{i}"), i as i32);
        }
        let studio = mapped_data::studios();
        let mut movie = mapped_data::movie(3, 2, &studio);
        movie.tags = tags;
        movie.ratings = ratings;
        state.writer().add(&movie).unwrap();
        let mut out = Vec::new();
        state.write_snapshot(&mut out).unwrap();
        out
    };
    let forward: Vec<usize> = (0..50).collect();
    let backward: Vec<usize> = (0..50).rev().collect();
    let first = blob(&forward);
    // Randomized state tags differ; the records must not.
    let a = ReadState::read_snapshot(&first[..]).unwrap();
    let b = ReadState::read_snapshot(&blob(&backward)[..]).unwrap();
    assert_eq!(a.checksum(), b.checksum());
    for t in a.types() {
        let other = b.type_state(t.name()).unwrap();
        assert_eq!(
            t.populated_ordinals(),
            other.populated_ordinals(),
            "{}",
            t.name()
        );
    }
    let read = |s: &ReadState| {
        let view = Model::<mapped::Movie>::new().unwrap().bind(s);
        let m = view.all().next().unwrap();
        let tags: Vec<u32> = m.tags().unwrap().record().unwrap().iter().collect();
        tags
    };
    assert_eq!(read(&a), read(&b), "set elements in other ordinals");
}

/// Several threads add through writers of their own, the first add of each
/// racing to register the model: every record is stored once, and the
/// types are registered once (Go's concurrent `AddStruct`).
#[test]
fn writers_on_several_threads_race_to_register_and_add() {
    for round in 0..20 {
        let mut state = WriteState::new();
        let studios = mapped_data::studios();
        std::thread::scope(|scope| {
            for t in 0..4 {
                let (state, studios) = (&state, &studios);
                scope.spawn(move || {
                    let mut writer = state.writer();
                    for c in 1..=mapped_data::CYCLES {
                        for i in (1..=17).filter(|i| (i + t + round) % 2 == 0 || c == 4) {
                            writer.add(&mapped_data::movie(i, c, studios)).unwrap();
                        }
                    }
                });
            }
        });
        let model = Model::<mapped::Movie>::new().unwrap();
        assert_eq!(state.schemas().len(), model.schemas().len());
        let read = snapshot(&mut state);
        let view = model.bind(&read);
        // Every movie of every cycle was added by one thread or another:
        // each is there once (identical records share an ordinal).
        let mut expected = HashSet::new();
        for c in 1..=mapped_data::CYCLES {
            for i in 1..=17 {
                let m = mapped_data::movie(i, c, &studios);
                expected.insert((m.id, m.year, m.title));
            }
        }
        let stored: HashSet<(i64, i32, String)> = view
            .all()
            .map(|m| {
                (
                    m.id().unwrap(),
                    m.year().unwrap(),
                    m.title().unwrap().into(),
                )
            })
            .collect();
        assert_eq!(stored.len(), view.len(), "a record stored twice");
        assert_eq!(stored, expected);
        assert_eq!(
            read.object_type("Release").unwrap().shard_count(),
            4,
            "pinned shards"
        );
    }
}

// -------------------------------------------------------------------- //
// Binding

/// A state from another producer: a type the model has is missing, a field
/// is missing, another has another type. Binding never fails; what is not
/// there reads as null or empty (Go's `TestMissingTypesAndFields`).
#[test]
fn missing_types_and_fields_read_as_absent() {
    let mut state = WriteState::new();
    for s in schema::parse_all(
        "Movie @PrimaryKey(id) { long id; String title; int releaseYear; SetOfActor actors; }
         String { string value; }
         SetOfActor Set<Actor>;
         Actor { long actorId; }",
    )
    .unwrap()
    {
        state.add_type(s).unwrap();
    }
    {
        let movie = state.object_type("Movie").unwrap();
        let mut writer = state.writer();
        writer
            .object(&movie)
            .set_long(0, 7)
            .set_int(2, 1999)
            .add()
            .unwrap();
    }
    let read = snapshot(&mut state);
    let view = Model::<movie::Movie>::new().unwrap().bind(&read);
    let m = view.all().next().unwrap();
    assert_eq!(m.id(), Some(7));
    assert_eq!(m.release_year(), Some(1999));
    assert_eq!(m.title(), None, "a reference read as an inline string");
    assert!(m.actors().is_none(), "null reference");
    assert!(m.read_owned().is_err(), "title is not an Option");
    // A type the state lacks binds to an empty view.
    let empty = Model::<mapped::Movie>::new()
        .unwrap()
        .bind(&ReadState::empty());
    assert_eq!((empty.len(), empty.all().count()), (0, 0));
    // A handle of it, as a reference to a filtered-out type gives one, has
    // its ordinal and reads as absent: Java's missing-type behaviour.
    let absent = empty.get(3).unwrap();
    assert_eq!(
        (absent.ordinal(), absent.id(), absent.title()),
        (3, None, None)
    );
    assert!(absent.cast().is_none());
}

/// Updating a view keeps the bound view of every type the delta did not
/// change, and rebinds the others.
#[test]
fn updated_views_keep_what_did_not_change() {
    let mut state = WriteState::new();
    let actors = [
        movie::Actor {
            actor_id: 1,
            actor_name: "A".into(),
        },
        movie::Actor {
            actor_id: 2,
            actor_name: "B".into(),
        },
    ];
    let movie = |id: i64, year: i32| movie::Movie {
        id,
        title: format!("M{id}"),
        release_year: year,
        actors: actors.iter().cloned().collect(),
    };
    {
        let mut writer = state.writer();
        writer.add(&movie(1, 2000)).unwrap();
        writer.add(&movie(2, 2001)).unwrap();
    }
    let read1 = snapshot(&mut state);
    state.prepare_for_next_cycle();
    {
        let mut writer = state.writer();
        writer.add(&movie(1, 2000)).unwrap();
        writer.add(&movie(2, 2002)).unwrap();
    }
    let read2 = delta(&mut state, &read1);
    let actors1 = Model::<movie::Actor>::new().unwrap().bind(&read1);
    let actors2 = actors1.updated(&read2);
    assert!(
        std::ptr::eq(actors1.type_view(), actors2.type_view()),
        "Actor did not change: its view is kept"
    );
    let movies1 = Model::<movie::Movie>::new().unwrap().bind(&read1);
    let movies2 = movies1.updated(&read2);
    assert!(!std::ptr::eq(movies1.type_view(), movies2.type_view()));
    let years: Vec<_> = movies2.all().map(|m| m.release_year()).collect();
    assert_eq!(years, [Some(2000), Some(2002)]);
    let years: Vec<_> = movies1.all().map(|m| m.release_year()).collect();
    assert_eq!(years, [Some(2000), Some(2001)]);
}

// -------------------------------------------------------------------- //
// Typed indexes

/// Typed unique and hash indexes, one selecting another type (Go's
/// `TestHashIndexSelectsAnotherType`, `TestStaticBindingIndexes`).
#[test]
fn typed_indexes_find_handles() {
    let mut state = WriteState::new();
    let studios = mapped_data::studios();
    {
        let mut writer = state.writer();
        for m in mapped_data::cycle(4, &studios) {
            writer.add(&m).unwrap();
        }
    }
    let read = snapshot(&mut state);
    let movies = Model::<mapped::Movie>::new().unwrap();
    let releases = Model::<mapped::ReleaseInfo>::new().unwrap();
    let by_key = UniqueIndex::primary_key(&releases, &read).unwrap();
    let release = by_key.find(("US", 2001)).expect("release US 2001");
    assert_eq!(release.year(), Some(2001));
    assert_eq!(
        release
            .country()
            .and_then(|c| c.code())
            .map(String::from)
            .as_deref(),
        Some("US")
    );

    let people = Model::<mapped::Person>::new().unwrap();
    let crew = HashIndex::with_select(&movies, &people, &read, "crew.element", ["id"]).unwrap();
    for p in crew.find_matches(2i64) {
        assert_eq!(p.id(), Some(2));
    }
    let with_person = HashIndex::new(&movies, &read, ["crew.element.id"]).unwrap();
    let ids: Vec<i64> = with_person
        .find_matches(0i64)
        .filter_map(|m| m.id())
        .collect();
    assert!(!ids.is_empty() && ids.iter().all(|i| i % 4 == 0 || i % 4 == 2));
    // A select path to another type than the one selected is refused.
    assert!(matches!(
        HashIndex::with_select(&movies, &movies, &read, "crew.element", ["id"]),
        Err(hollow_native::index::Error::InvalidFieldPath { .. })
    ));
    // A primary key index on a type without a declared key is refused.
    let studios_model = Model::<mapped::Studio>::new().unwrap();
    assert!(UniqueIndex::primary_key(&studios_model, &read).is_err());
}

// -------------------------------------------------------------------- //
// What a derive input may hold

/// Fields named after the methods of the traits a handle implements, or
/// that are in the prelude: the generated code calls getters by path, so
/// none of them calls the trait's method (`Debug` on a handle with a field
/// `clone` recursed until the stack overflowed; one with `fmt` did not
/// compile).
mod method_names {
    use hollow_native::Hollow;

    #[derive(Hollow, Debug, Default, PartialEq)]
    pub(crate) struct Awkward {
        #[hollow(key)]
        pub(crate) clone: i32,
        pub(crate) clone_from: i32,
        pub(crate) clone_into: i32,
        pub(crate) fmt: i32,
        pub(crate) to_owned: i32,
        pub(crate) to_string: i32,
        pub(crate) into: i32,
        pub(crate) try_into: i32,
        pub(crate) from: i32,
        pub(crate) try_from: i32,
        pub(crate) eq: i32,
        pub(crate) ne: i32,
        pub(crate) lt: i32,
        pub(crate) le: i32,
        pub(crate) gt: i32,
        pub(crate) ge: i32,
        pub(crate) cmp: i32,
        pub(crate) partial_cmp: i32,
        pub(crate) max: i32,
        pub(crate) min: i32,
        pub(crate) clamp: i32,
        pub(crate) hash: i32,
        pub(crate) default: i32,
        pub(crate) drop: i32,
        pub(crate) borrow: i32,
        pub(crate) borrow_mut: i32,
        pub(crate) as_ref: i32,
        pub(crate) as_mut: i32,
        pub(crate) into_iter: i32,
        pub(crate) next: i32,
        pub(crate) extend: i32,
        pub(crate) type_id: i32,
        pub(crate) view: Option<String>,
        pub(crate) at: Option<String>,
    }
}

#[test]
fn fields_may_be_named_after_trait_methods() {
    let test = concat!(module_path!(), "::fields_may_be_named_after_trait_methods");
    test_util::on_small_stack(test, || {
        let value = method_names::Awkward {
            clone: 1,
            fmt: 2,
            drop: 3,
            type_id: 4,
            view: Some("v".to_owned()),
            ..Default::default()
        };
        let mut state = WriteState::new();
        state.writer().add(&value).unwrap();
        let read = snapshot(&mut state);
        let view = Model::<method_names::Awkward>::new().unwrap().bind(&read);
        let handle = view.all().next().unwrap();
        // Method syntax reaches the getters (inherent methods first).
        assert_eq!(
            (
                handle.clone(),
                handle.fmt(),
                handle.drop(),
                handle.type_id()
            ),
            (Some(1), Some(2), Some(3), Some(4))
        );
        assert_eq!(handle.view().map(String::from).as_deref(), Some("v"));
        let debug = format!("{handle:?}");
        assert!(
            debug.starts_with("AwkwardRef { ordinal: 0, clone: Some(1), clone_from: Some(0)"),
            "{debug}"
        );
        assert!(debug.contains("type_id: Some(4)"), "{debug}");
        assert_eq!(handle.read_owned().unwrap(), value);
    });
}

/// The expansion calls no method of a prelude trait as a method, so it
/// compiles in a module without the prelude.
mod no_prelude {
    #![no_implicit_prelude]

    #[derive(::hollow_native::Hollow, ::std::fmt::Debug, ::std::cmp::PartialEq)]
    pub(crate) struct Bare {
        #[hollow(key)]
        pub(crate) id: i64,
        pub(crate) names: ::std::vec::Vec<::std::string::String>,
        pub(crate) tone: Tone,
        pub(crate) maybe: ::std::option::Option<::std::boxed::Box<Bare2>>,
    }

    #[derive(::hollow_native::Hollow, ::std::fmt::Debug, ::std::cmp::PartialEq)]
    pub(crate) struct Bare2 {
        #[hollow(inline)]
        pub(crate) text: ::std::string::String,
    }

    #[derive(::hollow_native::Hollow, ::std::fmt::Debug, ::std::cmp::PartialEq)]
    pub(crate) enum Tone {
        Dark,
        Light,
    }
}

#[test]
fn the_derive_needs_no_prelude() {
    let value = no_prelude::Bare {
        id: 3,
        names: vec!["a".to_owned(), "b".to_owned()],
        tone: no_prelude::Tone::Light,
        maybe: Some(Box::new(no_prelude::Bare2 {
            text: "t".to_owned(),
        })),
    };
    let mut state = WriteState::new();
    state.writer().add(&value).unwrap();
    let read = snapshot(&mut state);
    let model = Model::<no_prelude::Bare>::new().unwrap();
    let view = model.bind(&read);
    assert_eq!(view.all().next().unwrap().read_owned().unwrap(), value);
    let by_id = PrimaryKeyIndex::new(&model, &read).unwrap();
    assert_eq!(
        by_id.find(3).and_then(|b| b.tone()?.get()),
        Some(no_prelude::Tone::Light)
    );
}

/// Deprecated fields, variants and types do not warn from the expansion
/// (the module denies the lint: a warning would not compile).
mod deprecations {
    #![deny(deprecated)]
    #![allow(dead_code)]

    use hollow_native::Hollow;

    #[derive(Hollow)]
    pub(crate) struct Old {
        #[deprecated = "use `b`"]
        pub(crate) a: i32,
        pub(crate) b: i32,
        pub(crate) mood: Mood,
    }

    #[derive(Hollow)]
    pub(crate) enum Mood {
        #[deprecated = "use `New`"]
        Old,
        New,
    }

    #[derive(Hollow)]
    #[deprecated = "use `Old`"]
    pub(crate) struct Gone {
        pub(crate) x: i32,
    }
}

#[test]
#[allow(deprecated, reason = "the test reads the deprecated items")]
fn deprecated_items_map_without_warnings() {
    let value = deprecations::Old {
        a: 1,
        b: 2,
        mood: deprecations::Mood::Old,
    };
    let mut state = WriteState::new();
    state.writer().add(&value).unwrap();
    state.writer().add(&deprecations::Gone { x: 5 }).unwrap();
    let read = snapshot(&mut state);
    let old = Model::<deprecations::Old>::new().unwrap().bind(&read);
    let handle = old.all().next().unwrap();
    assert_eq!((handle.a(), handle.b()), (Some(1), Some(2)));
    assert!(matches!(
        handle.mood().and_then(|m| m.get()),
        Some(deprecations::Mood::Old)
    ));
    let gone = Model::<deprecations::Gone>::new().unwrap().bind(&read);
    assert_eq!(gone.all().next().and_then(|g| g.x()), Some(5));
}

/// An enum need not be `Copy` (nor `Clone`) to derive: `HollowEnum::name`
/// takes `&self`.
mod plain_enum {
    use hollow_native::Hollow;

    #[derive(Hollow, Debug, PartialEq)]
    pub(crate) enum Plain {
        #[hollow(name = "FIRST")]
        First,
        Second,
    }

    #[derive(Hollow, Debug, PartialEq)]
    pub(crate) struct Holder {
        #[hollow(key)]
        pub(crate) plain: Plain,
        pub(crate) others: Vec<Plain>,
    }
}

#[test]
fn an_enum_need_not_be_copy() {
    use plain_enum::{Holder, Plain};
    let value = Holder {
        plain: Plain::Second,
        others: vec![Plain::First, Plain::Second, Plain::First],
    };
    let mut state = WriteState::new();
    state.writer().add(&value).unwrap();
    let read = snapshot(&mut state);
    let model = Model::<Holder>::new().unwrap();
    let view = model.bind(&read);
    let handle = view.all().next().unwrap();
    assert_eq!(handle.plain().and_then(|p| p.get()), Some(Plain::Second));
    let others: Vec<Plain> = handle
        .others()
        .unwrap()
        .iter()
        .filter_map(|e| e.get())
        .collect();
    assert_eq!(others, [Plain::First, Plain::Second, Plain::First]);
    assert_eq!(handle.read_owned().unwrap(), value);
    // The key of an enum field is its `_name`.
    let index = PrimaryKeyIndex::new(&model, &read).unwrap();
    assert!(index.find("Second").is_some());
    assert!(index.find("FIRST").is_none());
}

/// A typed key of seven, and of twelve, `key` fields: the key is a tuple,
/// implemented up to twelve (it stopped at six, and seven `key` fields did
/// not compile).
mod wide_keys {
    use hollow_native::Hollow;

    #[derive(Hollow, Debug, Default)]
    pub(crate) struct Seven {
        #[hollow(key)]
        pub(crate) a: i32,
        #[hollow(key)]
        pub(crate) b: i64,
        #[hollow(key, inline)]
        pub(crate) c: String,
        #[hollow(key)]
        pub(crate) d: bool,
        #[hollow(key)]
        pub(crate) e: i32,
        #[hollow(key)]
        pub(crate) f: i32,
        #[hollow(key)]
        pub(crate) g: i32,
        pub(crate) value: i32,
    }

    #[derive(Hollow, Debug, Default)]
    pub(crate) struct Twelve {
        #[hollow(key)]
        pub(crate) k0: i32,
        #[hollow(key)]
        pub(crate) k1: i32,
        #[hollow(key)]
        pub(crate) k2: i32,
        #[hollow(key)]
        pub(crate) k3: i32,
        #[hollow(key)]
        pub(crate) k4: i32,
        #[hollow(key)]
        pub(crate) k5: i32,
        #[hollow(key)]
        pub(crate) k6: i32,
        #[hollow(key)]
        pub(crate) k7: i32,
        #[hollow(key)]
        pub(crate) k8: i32,
        #[hollow(key)]
        pub(crate) k9: i32,
        #[hollow(key)]
        pub(crate) k10: i32,
        #[hollow(key)]
        pub(crate) k11: i64,
        pub(crate) value: i32,
    }
}

#[test]
fn typed_keys_have_up_to_twelve_fields() {
    use wide_keys::{Seven, Twelve};
    let mut state = WriteState::new();
    for i in 0..5 {
        let seven = Seven {
            a: i,
            c: format!("c{i}"),
            g: 7,
            value: 100 + i,
            ..Default::default()
        };
        let twelve = Twelve {
            k3: i,
            k11: i64::from(i) * 2,
            value: 200 + i,
            ..Default::default()
        };
        let mut writer = state.writer();
        writer.add(&seven).unwrap();
        writer.add(&twelve).unwrap();
    }
    let read = snapshot(&mut state);
    let sevens = PrimaryKeyIndex::new(&Model::<Seven>::new().unwrap(), &read).unwrap();
    let found = sevens.find((3, 0i64, "c3", false, 0, 0, 7)).unwrap();
    assert_eq!(found.value(), Some(103));
    assert!(sevens.find((3, 0i64, "c3", false, 0, 0, 8)).is_none());
    let twelves = PrimaryKeyIndex::new(&Model::<Twelve>::new().unwrap(), &read).unwrap();
    let found = twelves
        .find((0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 8i64))
        .unwrap();
    assert_eq!(found.value(), Some(204));
}

/// The typed primary key index indexes the key the MODEL declares, which
/// the data's schema may declare otherwise: a producer whose `Pair` is
/// keyed `b, a` and a consumer whose `Pair` is keyed `a, b` (`find((1, 2))`
/// returned the record with `a = 2, b = 1`). A state whose key fields
/// differ from the model's (missing, or of another type) cannot be indexed
/// by the model's key.
mod key_order {
    use hollow_native::Hollow;

    /// The producer's model.
    #[derive(Hollow)]
    #[hollow(name = "Pair", primary_key = "b, a")]
    pub(crate) struct Written {
        pub(crate) a: i64,
        pub(crate) b: i64,
        #[hollow(inline)]
        pub(crate) label: String,
    }

    /// The consumer's.
    #[derive(Hollow)]
    pub(crate) struct Pair {
        #[hollow(key)]
        pub(crate) a: i64,
        #[hollow(key)]
        pub(crate) b: i64,
        #[hollow(inline)]
        pub(crate) label: String,
    }

    /// A consumer that reads `a` as an `int`.
    #[derive(Hollow)]
    #[hollow(name = "Pair")]
    pub(crate) struct NarrowPair {
        #[hollow(key)]
        pub(crate) a: i32,
        #[hollow(key)]
        pub(crate) b: i64,
    }

    /// A consumer keyed by a field the data lacks.
    #[derive(Hollow)]
    #[hollow(name = "Pair")]
    pub(crate) struct OtherPair {
        #[hollow(key)]
        pub(crate) a: i64,
        #[hollow(key)]
        pub(crate) c: i64,
    }
}

#[test]
fn the_typed_primary_key_is_the_models() {
    use key_order::{NarrowPair, OtherPair, Pair, Written};
    let mut state = WriteState::new();
    {
        let mut writer = state.writer();
        for (a, b) in [(1, 2), (2, 1), (5, 7)] {
            let label = format!("a{a} b{b}");
            writer.add(&Written { a, b, label }).unwrap();
        }
    }
    let read = snapshot(&mut state);
    let model = Model::<Pair>::new().unwrap();
    let index = PrimaryKeyIndex::new(&model, &read).unwrap();
    let label =
        |found: Option<key_order::PairRef<'_>>| found.and_then(|p| p.label()).map(String::from);
    assert_eq!(label(index.find((1, 2))).as_deref(), Some("a1 b2"));
    assert_eq!(label(index.find((2, 1))).as_deref(), Some("a2 b1"));
    assert_eq!(label(index.find((7, 5))), None);
    assert_eq!(index.index().field_paths(), ["a", "b"]);
    // The dynamically typed index of the state's key is the producer's.
    let by_state_key = UniqueIndex::primary_key(&model, &read).unwrap();
    assert_eq!(by_state_key.find((7i64, 5i64)).and_then(|p| p.a()), Some(5));
    // Updated for the next version, it keeps the model's key.
    state.prepare_for_next_cycle();
    {
        let mut writer = state.writer();
        writer
            .add(&Written {
                a: 1,
                b: 2,
                label: "again".to_owned(),
            })
            .unwrap();
    }
    let next = delta(&mut state, &read);
    let updated = index::Updatable::updated(&index, &next).unwrap();
    assert_eq!(label(updated.find((1, 2))).as_deref(), Some("again"));
    assert!(updated.find((2, 1)).is_none());

    for err in [
        PrimaryKeyIndex::new(&Model::<NarrowPair>::new().unwrap(), &read).map(drop),
        PrimaryKeyIndex::new(&Model::<OtherPair>::new().unwrap(), &read).map(drop),
    ] {
        assert!(
            matches!(&err, Err(index::Error::InvalidFieldPath { type_name, .. }) if type_name == "Pair"),
            "{err:?}"
        );
    }
}

/// A nested primary key ending in `!` (`A`'s key `b` expands into `B`'s
/// key `c!`, which stops at the reference to `C`) is resolved as Java's
/// `FieldPaths` resolves it, by the model and by the indexes alike: the
/// shared resolver walked `c!` as a field name, and the index over the
/// state's key failed ("no field c! in B") where the model succeeded.
mod nested_key {
    use hollow_native::Hollow;

    #[derive(Hollow)]
    pub(crate) struct C {
        pub(crate) v: i32,
        pub(crate) w: i32,
    }

    #[derive(Hollow)]
    #[hollow(primary_key = "c!")]
    pub(crate) struct B {
        pub(crate) c: C,
        pub(crate) y: i32,
    }

    #[derive(Hollow)]
    #[hollow(primary_key = "b")]
    pub(crate) struct A {
        pub(crate) b: B,
        pub(crate) x: i32,
    }
}

#[test]
fn a_nested_primary_key_ending_in_bang_resolves_everywhere() {
    use hollow_native::read::KeyValue;
    use nested_key::{A, B, C};
    let model = Model::<A>::new().unwrap();
    let mut state = WriteState::new();
    {
        let mut writer = state.writer();
        for i in 0..3 {
            let c = C { v: i, w: 10 * i };
            writer
                .add(&A {
                    b: B { c, y: i },
                    x: i,
                })
                .unwrap();
        }
    }
    let read = snapshot(&mut state);
    let index = index::UniqueKeyIndex::primary_key(&read, "A").unwrap();
    assert_eq!(
        index.field_types(),
        [schema::FieldType::Reference("C".to_owned())]
    );
    let c_of = |i: u32| KeyValue::Ref(i);
    let a = UniqueIndex::primary_key(&model, &read).unwrap();
    for i in 0..3 {
        let found = a.find(c_of(i)).expect("the record keyed by its C");
        assert_eq!(found.b().and_then(|b| b.c()).map(|c| c.ordinal()), Some(i));
    }
}

/// A collection type held with other element, key or value types reads as
/// absent, as a field of another type does: data whose `ListOfActor` is a
/// `List<Person>` was read as `Actor` records, at the ordinals of `Person`
/// records.
mod element_types {
    use hollow_native::Hollow;
    use hollow_native::model::{MapOf, SetOf};

    #[derive(Hollow)]
    pub(crate) struct Actor {
        pub(crate) actor_id: i64,
    }

    #[derive(Hollow)]
    pub(crate) struct Movie {
        pub(crate) id: i64,
        pub(crate) cast: Vec<Actor>,
        pub(crate) crew: SetOf<Actor>,
        pub(crate) roles: MapOf<Actor, Actor>,
    }
}

#[test]
fn collections_of_other_element_types_read_as_absent() {
    let model = Model::<element_types::Movie>::new().unwrap();
    let described: Vec<String> = model.schemas().iter().map(Schema::to_string).collect();
    assert!(
        described.contains(&"ListOfActor List<Actor>;".to_owned()),
        "{described:?}"
    );
    let write = |list: &str, set: &str, map: &str| {
        let mut state = WriteState::new();
        let text = format!(
            "Movie {{ long id; ListOfActor cast; SetOfActor crew; MapOfActorToActor roles; }}
             ListOfActor List<{list}>; SetOfActor Set<{set}>; MapOfActorToActor Map<Actor, {map}>;
             Actor {{ long actorId; }} Person {{ long actorId; }}"
        );
        for s in schema::parse_all(&text).unwrap() {
            state.add_type(s).unwrap();
        }
        {
            let (actor, person) = (
                state.object_type("Actor").unwrap(),
                state.object_type("Person").unwrap(),
            );
            let (list, set, map) = (
                state.list_type("ListOfActor").unwrap(),
                state.set_type("SetOfActor").unwrap(),
                state.map_type("MapOfActorToActor").unwrap(),
            );
            let movie = state.object_type("Movie").unwrap();
            let mut w = state.writer();
            let a: Vec<_> = (0..2)
                .map(|i| w.object(&actor).set_long(0, 1 + i).add().unwrap())
                .collect();
            let p: Vec<_> = (0..2)
                .map(|i| w.object(&person).set_long(0, 100 + i).add().unwrap())
                .collect();
            let of = |name: &str| if name == "Actor" { &a } else { &p };
            let cast = w.add_list(&list, of(list_name(&list))).unwrap();
            let crew = w.add_set(&set, of(set_name(&set))).unwrap();
            let roles = w.add_map(&map, &[(a[0], of(map_name(&map))[1])]).unwrap();
            w.object(&movie)
                .set_long(0, 7)
                .set_ref(1, cast)
                .set_ref(2, crew)
                .set_ref(3, roles)
                .add()
                .unwrap();
        }
        snapshot(&mut state)
    };
    fn list_name(t: &write::ListType) -> &str {
        t.schema().element_type()
    }
    fn set_name(t: &write::SetType) -> &str {
        t.schema().element_type()
    }
    fn map_name(t: &write::MapType) -> &str {
        t.schema().value_type()
    }
    let ids = |read: &ReadState| {
        let view = model.bind(read);
        let movie = view.all().next().unwrap();
        let cast: Vec<Option<i64>> = movie.cast().unwrap().iter().map(|a| a.actor_id()).collect();
        let crew: Vec<Option<i64>> = movie.crew().unwrap().iter().map(|a| a.actor_id()).collect();
        let roles: Vec<Option<i64>> = movie
            .roles()
            .unwrap()
            .iter()
            .map(|(_, v)| v.actor_id())
            .collect();
        (cast, crew, roles)
    };
    // The model's types: read.
    let (cast, crew, roles) = ids(&write("Actor", "Actor", "Actor"));
    assert_eq!((cast.len(), crew.len(), roles), (2, 2, vec![Some(2)]));
    // Other element types: absent, not `Person` records read as actors.
    let (cast, crew, roles) = ids(&write("Person", "Person", "Person"));
    assert_eq!((cast, crew, roles), (vec![], vec![], vec![]));
}

/// A hand-written type whose single field is a reference is refused by
/// `Describe::one_field`, which cannot describe the referenced type.
#[test]
fn one_field_refuses_a_reference() {
    use hollow_native::model::{AddContext, BindContext, BoxedView, Describe, HollowType};
    use hollow_native::read::{Ordinal, OrdinalSet};
    use hollow_native::schema::FieldType;

    struct Pointer;
    impl HollowType for Pointer {
        type TypeView = BoxedView<Ordinal>;
        type Value<'a> = Ordinal;
        fn type_name() -> std::borrow::Cow<'static, str> {
            "Pointer".into()
        }
        fn describe(cx: &mut Describe<'_>) -> Result<(), model::Error> {
            cx.one_field("to", FieldType::Reference("Elsewhere".to_owned()))
        }
        fn add(&self, _: &mut AddContext<'_, '_>) -> Result<Ordinal, write::Error> {
            unreachable!("never described")
        }
        fn bind(cx: &mut BindContext<'_>) -> BoxedView<Ordinal> {
            cx.one_field()
        }
        fn populated_ordinals(view: &BoxedView<Ordinal>) -> Option<&OrdinalSet> {
            view.populated_ordinals()
        }
        fn get(view: &BoxedView<Ordinal>, ordinal: Ordinal) -> Option<Ordinal> {
            view.get(ordinal)
        }
        fn read_owned(_: Ordinal) -> Result<Pointer, model::Error> {
            Ok(Pointer)
        }
    }
    let err = Model::<Pointer>::new().unwrap_err();
    assert!(
        matches!(&err, model::Error::InvalidOption { type_name, field, .. } if type_name == "Pointer" && field == "to"),
        "{err}"
    );
}

/// An element that cannot be read is named by its type's name in the
/// data: a list's elements named `Cast` by a field option, not `String`,
/// the element's Rust type's default name.
#[test]
fn a_missing_element_is_named_by_its_type_in_the_data() {
    use hollow_native::read::{ReadOptions, TypeFilter};
    let mut state = WriteState::new();
    let text = "Movie { ListOfCast cast; } ListOfCast List<Cast>; Cast { string value; }";
    for s in schema::parse_all(text).unwrap() {
        state.add_type(s).unwrap();
    }
    {
        let movie = state.object_type("Movie").unwrap();
        let (list, cast) = (
            state.list_type("ListOfCast").unwrap(),
            state.object_type("Cast").unwrap(),
        );
        let mut w = state.writer();
        let name = w.object(&cast).set_str(0, "Keanu").add().unwrap();
        let list = w.add_list(&list, &[name]).unwrap();
        w.object(&movie).set_ref(0, list).add().unwrap();
    }
    let mut blob = Vec::new();
    state.write_snapshot(&mut blob).unwrap();
    // A consumer that filters the element type out: the list's element
    // has no record to read.
    let filtered = ReadOptions::new()
        .filter(TypeFilter::new().exclude("Cast"))
        .read_snapshot(&blob[..])
        .unwrap();
    const OPTIONS: model::FieldOptions = model::FieldOptions::new()
        .with_type_name("ListOfCast")
        .with_element_type_name("Cast");
    let lists = Model::<Vec<String>>::with_options(OPTIONS).unwrap();
    let view = lists.bind(&filtered);
    let list = view.all().next().unwrap();
    assert_eq!(
        (list.len(), list.iter().count()),
        (1, 0),
        "skipped, not read"
    );
    assert_eq!(
        list.read_owned(),
        Err(model::Error::MissingRecord {
            type_name: "Cast".to_owned(),
            ordinal: 0
        })
    );
}

/// Binding finds each field where the state holds it, whatever the order
/// of the state's schema: by the model's own position when the schemas
/// agree, by a scan in a small schema, through a map in a wide one.
mod permuted {
    use hollow_native::Hollow;

    #[derive(Hollow)]
    pub(crate) struct Wide {
        pub(crate) f0: i32,
        pub(crate) f1: i32,
        pub(crate) f2: i32,
        pub(crate) f3: i32,
        pub(crate) f4: i32,
        pub(crate) f5: i32,
        pub(crate) f6: i32,
        pub(crate) f7: i32,
        pub(crate) f8: i32,
        pub(crate) f9: i32,
        pub(crate) f10: i32,
        pub(crate) f11: i32,
        pub(crate) f12: i32,
        pub(crate) f13: i32,
        pub(crate) f14: i32,
        pub(crate) f15: i32,
        pub(crate) f16: i32,
        pub(crate) f17: i32,
        pub(crate) f18: i32,
        pub(crate) f19: i32,
    }

    #[derive(Hollow)]
    pub(crate) struct Narrow {
        pub(crate) n0: i32,
        pub(crate) n1: i32,
        pub(crate) n2: i32,
        pub(crate) n3: i32,
        pub(crate) n4: i32,
    }
}

#[test]
fn fields_bind_in_any_order() {
    let mut state = WriteState::new();
    let decl = |prefix: &str, n: usize| -> String {
        (0..n)
            .rev()
            .map(|i| format!("int {prefix}{i};"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let text = format!(
        "Wide {{ {} int extra; }} Narrow {{ {} }}",
        decl("f", 20),
        decl("n", 5)
    );
    for s in schema::parse_all(&text).unwrap() {
        state.add_type(s).unwrap();
    }
    {
        let (wide, narrow) = (
            state.object_type("Wide").unwrap(),
            state.object_type("Narrow").unwrap(),
        );
        let mut w = state.writer();
        let mut record = w.object(&wide);
        // The state's field at position p is `f(19 - p)`; store 100 + i.
        for p in 0..20 {
            record.set_int(p, 100 + (19 - p) as i32);
        }
        record.set_int(20, -1).add().unwrap();
        let mut record = w.object(&narrow);
        for p in 0..5 {
            record.set_int(p, 200 + (4 - p) as i32);
        }
        record.add().unwrap();
    }
    let read = snapshot(&mut state);
    let wide = Model::<permuted::Wide>::new().unwrap().bind(&read);
    let w = wide.all().next().unwrap();
    assert_eq!((w.f0(), w.f7(), w.f19()), (Some(100), Some(107), Some(119)));
    let narrow = Model::<permuted::Narrow>::new().unwrap().bind(&read);
    let n = narrow.all().next().unwrap();
    assert_eq!((n.n0(), n.n4()), (Some(200), Some(204)));
}
