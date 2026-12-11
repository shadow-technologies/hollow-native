// SPDX-License-Identifier: Apache-2.0

//! Indexes that follow a delta chain answer as indexes built from scratch
//! over the same states.
//!
//! The chains are random: a small catalog of movies, written by the write
//! engine cycle after cycle and read back by applying its deltas, so that
//! ordinals are freed and reused as a producer frees and reuses them. Keys
//! have duplicates, nulls where a key allows them (an `int`, a `boolean`, a
//! `string` field), and paths through references whose targets are
//! replaced. Indexes follow the chain one delta at a time, in hops of
//! several deltas, and back along reverse deltas; after every update each
//! is compared with a fresh build: `find` for the key of every record of
//! the state and of the state before (absent keys included), the duplicate
//! keys, and the memory.

use std::collections::BTreeMap;

use super::super::unique::java_index_table_size;
use super::super::{Rebuild, Update};
use super::*;
use crate::index::table::{PADDING_BITS, bits_for};
use crate::read::tests::data;
use crate::test_util::Rng;
use crate::write::WriteState;

const MODEL: &str = "
    String { string value; }
    Person { String name; int age; }
    Movie { long id; String title; Person director; int year; boolean flag; string code; }
    SetOfPerson Set<Person> @HashKey(name);
    Cast { long movieId; SetOfPerson actors; }
";

/// The unique keys of `Movie` the tests follow: a field of the type, paths
/// through one and two references, a reference's ordinal, and nullable
/// fields in a compound key.
const UNIQUE_KEYS: &[&[&str]] = &[
    &["id"],
    &["title"],
    &["director.name", "year"],
    &["title!"],
    &["flag", "code", "id"],
];

/// The hash indexes: `(type, select, match paths)`. The first reads `Cast`,
/// `SetOfPerson` and `Person`, but not `String`, which the set's hash key
/// reads: a delta that changes only strings rebinds the set type.
const HASH_INDEXES: &[(&str, &str, &[&str])] = &[
    ("Cast", "", &["actors.element"]),
    ("Movie", "", &["director.name.value"]),
    ("Cast", "actors.element", &["movieId"]),
];

/// A person: a name (`p<n>`) and an age.
type PersonSpec = (u32, i32);

/// A movie of the catalog, as the generator keeps it.
#[derive(Clone, Debug, PartialEq)]
struct MovieSpec {
    id: i64,
    /// `t<n>`.
    title: u32,
    director: PersonSpec,
    year: Option<i32>,
    flag: Option<bool>,
    /// `c<n>`.
    code: Option<u32>,
    cast: Vec<PersonSpec>,
}

/// How a cycle changes the catalog.
#[derive(Clone, Copy, Debug)]
enum Change {
    /// A few movies removed, modified and added: about 6% of the records
    /// removed or added.
    Usual,
    /// More than a tenth of the movies removed.
    ManyRemoved,
    /// Half as many movies again.
    Growth,
    /// Only titles change, to titles never seen: the strings change, the
    /// people and casts do not.
    TitlesOnly,
    /// Only casts change.
    CastsOnly,
    /// Directors age: every movie of a director refers to a new person.
    Directors,
}

struct Catalog {
    rng: Rng,
    movies: Vec<MovieSpec>,
    next_title: u32,
}

impl Catalog {
    fn new(seed: u64, n: usize) -> Catalog {
        let mut catalog = Catalog {
            rng: Rng::new(seed),
            movies: Vec::new(),
            next_title: 1000,
        };
        for _ in 0..n {
            let movie = catalog.movie();
            catalog.movies.push(movie);
        }
        catalog
    }

    fn person(&mut self) -> PersonSpec {
        (self.rng.below(15) as u32, 30 + self.rng.below(3) as i32)
    }

    fn movie(&mut self) -> MovieSpec {
        let rng = &mut self.rng;
        // Ids repeat (duplicate keys), as do titles.
        let id = rng.below(400) as i64;
        let title = rng.below(80) as u32;
        let year = (!rng.one_in(8)).then(|| 1990 + rng.below(4) as i32);
        let flag = (!rng.one_in(5)).then(|| rng.one_in(2));
        let code = (!rng.one_in(4)).then(|| rng.below(6) as u32);
        let director = self.person();
        let cast = (0..1 + self.rng.index(3)).map(|_| self.person()).collect();
        MovieSpec {
            id,
            title,
            director,
            year,
            flag,
            code,
            cast,
        }
    }

    fn change(&mut self, change: Change) {
        let n = self.movies.len();
        let (remove, modify, add) = match change {
            // Few enough changes that an update costs less than a rebuild.
            Change::Usual => (n / 100 + 1, n * 2 / 100 + 1, n / 100 + 1),
            Change::ManyRemoved => (n / 5, 0, n / 20),
            Change::Growth => (0, 0, n / 2),
            Change::TitlesOnly | Change::CastsOnly => (0, n / 10 + 1, 0),
            Change::Directors => (0, 0, 0),
        };
        for _ in 0..remove.min(self.movies.len().saturating_sub(1)) {
            let i = self.rng.index(self.movies.len());
            self.movies.swap_remove(i);
        }
        for _ in 0..modify {
            let i = self.rng.index(self.movies.len());
            match change {
                Change::TitlesOnly => {
                    self.movies[i].title = self.next_title;
                    self.next_title += 1;
                }
                Change::CastsOnly => {
                    let person = self.person();
                    self.movies[i].cast.push(person);
                }
                _ => {
                    let movie = self.movie();
                    let m = &mut self.movies[i];
                    match self.rng.below(5) {
                        0 => m.id = movie.id,
                        1 => m.title = movie.title,
                        2 => m.director = movie.director,
                        3 => m.year = movie.year,
                        _ => (m.flag, m.code) = (movie.flag, movie.code),
                    }
                }
            }
        }
        if let Change::Directors = change {
            let name = self.rng.below(15) as u32;
            for m in &mut self.movies {
                if m.director.0 == name {
                    m.director.1 += 1;
                }
            }
        }
        for _ in 0..add {
            let movie = self.movie();
            self.movies.push(movie);
        }
    }

    /// Adds the catalog to `state`'s cycle.
    fn write(&self, state: &WriteState) {
        let strings = state.object_type("String").unwrap();
        let persons = state.object_type("Person").unwrap();
        let movies = state.object_type("Movie").unwrap();
        let sets = state.set_type("SetOfPerson").unwrap();
        let casts = state.object_type("Cast").unwrap();
        let mut w = state.writer();
        let string = |w: &mut crate::write::Writer<'_>, text: String| {
            w.object(&strings).set_str(0, &text).add().unwrap()
        };
        let person = |w: &mut crate::write::Writer<'_>, (name, age): PersonSpec| {
            let name = string(w, format!("p{name}"));
            w.object(&persons)
                .set_ref(0, name)
                .set_int(1, age)
                .add()
                .unwrap()
        };
        for m in &self.movies {
            let title = string(&mut w, format!("t{}", m.title));
            let director = person(&mut w, m.director);
            let actors: Vec<Ordinal> = m.cast.iter().map(|&p| person(&mut w, p)).collect();
            let code = m.code.map(|c| format!("c{c}"));
            let mut record = w.object(&movies);
            record
                .set_long(0, m.id)
                .set_ref(1, title)
                .set_ref(2, director);
            match m.year {
                Some(year) => record.set_int(3, year),
                None => record.set_null(3),
            };
            match m.flag {
                Some(flag) => record.set_bool(4, flag),
                None => record.set_null(4),
            };
            match &code {
                Some(code) => record.set_str(5, code),
                None => record.set_null(5),
            };
            record.add().unwrap();
            let set = w.add_set(&sets, &actors).unwrap();
            w.object(&casts)
                .set_long(0, m.id)
                .set_ref(1, set)
                .add()
                .unwrap();
        }
    }
}

/// A chain of states, each read by applying a delta to the one before, and
/// the reverse deltas back.
struct Chain {
    states: Vec<ReadState>,
    /// `reverse[i]` leads from `states[i + 1]` back to `states[i]`.
    reverse: Vec<Vec<u8>>,
}

fn chain(seed: u64, changes: &[Change]) -> Chain {
    let mut catalog = Catalog::new(seed, 150 + (seed % 4) as usize * 100);
    let mut state = WriteState::new();
    for s in crate::schema::parse_all(MODEL).unwrap() {
        state.add_type(s).unwrap();
    }
    catalog.write(&state);
    let mut snapshot = Vec::new();
    state.write_snapshot(&mut snapshot).unwrap();
    state.prepare_for_next_cycle();
    let mut states = vec![ReadState::read_snapshot(&snapshot[..]).unwrap()];
    let mut reverse = Vec::new();
    for &change in changes {
        catalog.change(change);
        catalog.write(&state);
        let (mut delta, mut back) = (Vec::new(), Vec::new());
        state.write_delta(&mut delta).unwrap();
        state.write_reverse_delta(&mut back).unwrap();
        state.prepare_for_next_cycle();
        let next = states.last().unwrap().apply_delta(&delta[..]).unwrap();
        states.push(next);
        reverse.push(back);
    }
    Chain { states, reverse }
}

/// A key value, owned.
pub(super) fn probe(value: Option<FieldValue<'_>>, field_type: &FieldType) -> Probe {
    match (value, field_type) {
        // The values Hollow reads nulls as, which `record_key` gives as
        // `None`, are looked up as themselves.
        (None, FieldType::Int) => Probe::Int(i32::MIN),
        (None, FieldType::Long) => Probe::Long(i64::MIN),
        (None, FieldType::Reference(_)) => Probe::Int(-1),
        (None, _) => Probe::Null,
        (Some(FieldValue::Int(v)), _) => Probe::Int(v),
        (Some(FieldValue::Ref(v)), _) => Probe::Int(v as i32),
        (Some(FieldValue::Long(v)), _) => Probe::Long(v),
        (Some(FieldValue::Float(v)), _) => Probe::Float(v),
        (Some(FieldValue::Double(v)), _) => Probe::Double(v),
        (Some(FieldValue::Bool(v)), _) => Probe::Bool(v),
        (Some(FieldValue::String(v)), _) => Probe::String(v.to_string()),
        (Some(FieldValue::Bytes(v)), _) => Probe::Bytes(v.to_vec()),
    }
}

/// The keys of every record `index` holds, owned.
fn keys_of(index: &UniqueKeyIndex) -> Vec<Vec<Probe>> {
    let movies = index.state().object_type(index.type_name()).unwrap();
    movies
        .populated_ordinals()
        .iter()
        .map(|o| {
            let key = index.record_key(o).unwrap();
            key.into_iter()
                .zip(index.field_types())
                .map(|(v, t)| probe(v, t))
                .collect()
        })
        .collect()
}

fn find(index: &UniqueKeyIndex, key: &[Probe]) -> Option<Ordinal> {
    let values: Vec<KeyValue<'_>> = key.iter().map(Probe::key_value).collect();
    index.find(&values[..])
}

/// The duplicate keys, comparable.
fn duplicates(index: &UniqueKeyIndex) -> Vec<(String, usize, Ordinal)> {
    index
        .duplicate_keys()
        .map(|d| (format!("{:?}", d.key), d.count, d.first_ordinal))
        .collect()
}

/// Checks that `updated` answers as `fresh`, built over the same state;
/// `previous` is the index it was updated from, whose keys are looked up
/// too (some are absent now).
fn assert_same(
    updated: &UniqueKeyIndex,
    fresh: &UniqueKeyIndex,
    previous: &UniqueKeyIndex,
    at: &str,
) {
    assert!(std::ptr::eq(
        updated.state().types().as_ptr(),
        fresh.state().types().as_ptr()
    ));
    let mut keys = keys_of(fresh);
    keys.extend(keys_of(previous));
    for key in &keys {
        assert_eq!(find(updated, key), find(fresh, key), "{at}: key {key:?}");
    }
    assert_eq!(duplicates(updated), duplicates(fresh), "{at}");
    assert_eq!(
        updated.contains_duplicates(),
        fresh.contains_duplicates(),
        "{at}"
    );
    // No more memory than a fresh table may take: its own, or Java's.
    let root = fresh.state().object_type(fresh.type_name()).unwrap();
    let n = root.populated_ordinals().len() as u64;
    let w = bits_for(root.max_ordinal().map_or(0, |m| u64::from(m) + 1));
    let java = (java_index_table_size(n) * u64::from(w) + PADDING_BITS).div_ceil(64) * 8;
    let allowed = fresh.approx_heap_size().max(java as usize);
    assert!(
        updated.approx_heap_size() <= allowed,
        "{at}: {} > {allowed}",
        updated.approx_heap_size()
    );
}

fn matches(index: &HashIndex, key: KeyValue<'_>) -> Vec<Ordinal> {
    index.find_matches(key).iter().collect()
}

/// Checks that `updated` answers as `fresh` for every key value the match
/// field can take in the state and the one before (one match path).
fn assert_same_hash(updated: &HashIndex, fresh: &HashIndex, at: &str) {
    let state = fresh.state();
    match &updated.match_field_types()[0] {
        FieldType::Reference(target) => {
            let n = state
                .type_state(target)
                .unwrap()
                .max_ordinal()
                .map_or(0, |m| m + 2);
            for o in 0..n {
                let key = KeyValue::Int(o as i32);
                assert_eq!(matches(updated, key), matches(fresh, key), "{at}: {o}");
            }
        }
        FieldType::Long => {
            for id in 0..401 {
                let key = KeyValue::Long(id);
                assert_eq!(matches(updated, key), matches(fresh, key), "{at}: {id}");
            }
        }
        _ => {
            for name in 0..16 {
                let name = format!("p{name}");
                let key = KeyValue::String(&name);
                assert_eq!(matches(updated, key), matches(fresh, key), "{at}: {name}");
            }
        }
    }
}

/// How often each outcome occurred, by its debug form.
type Outcomes = BTreeMap<String, usize>;

fn follow_unique(
    chain: &Chain,
    paths: &[&str],
    rng: &mut Rng,
    outcomes: &mut Outcomes,
    seed: u64,
) -> usize {
    let mut checked = 0;
    let mut update = |from: &UniqueKeyIndex, to: &ReadState, at: &str| {
        // The previous index's duplicate answer is cached; an update must
        // not carry it to the new one when the records changed.
        from.contains_duplicates();
        let (updated, how) = from.update(to).unwrap();
        *outcomes.entry(format!("{how:?}")).or_default() += 1;
        let fresh = UniqueKeyIndex::new(to, "Movie", paths).unwrap();
        assert_same(
            &updated,
            &fresh,
            from,
            &format!("seed {seed} {paths:?} {at}: {how:?}"),
        );
        checked += 1;
        updated
    };
    let states = &chain.states;
    let mut index = UniqueKeyIndex::new(&states[0], "Movie", paths).unwrap();
    let mut history = vec![UniqueKeyIndex::new(&states[0], "Movie", paths).unwrap()];
    for i in 1..states.len() {
        index = update(&index, &states[i], &format!("step {i}"));
        // A hop of several deltas, from an index kept a few states back.
        let back = 2 + rng.index(3);
        if i >= back {
            let _ = update(
                &history[i - back],
                &states[i],
                &format!("hop {}..{i}", i - back),
            );
        }
        // A reverse delta applied to a state that already leads on by a
        // delta is not linked to it: unknown changes, a rebuild.
        if i + 1 < states.len() && rng.one_in(6) {
            let previous = states[i].apply_delta(&chain.reverse[i - 1][..]).unwrap();
            let _ = update(&index, &previous, &format!("reverse {i}"));
        }
        history.push(UniqueKeyIndex::new(&states[i], "Movie", paths).unwrap());
    }
    // Back along the reverse deltas from the last state, one at a time and
    // in hops.
    let mut back = vec![(states.len() - 1, states.last().unwrap().clone(), index)];
    for i in (0..states.len() - 1).rev() {
        let (_, from, index) = back.last().unwrap();
        let previous = from.apply_delta(&chain.reverse[i][..]).unwrap();
        let updated = update(index, &previous, &format!("back to {i}"));
        if back.len() >= 3 && rng.one_in(2) {
            let (j, _, far) = &back[back.len() - 3];
            let _ = update(far, &previous, &format!("back from {j} to {i}"));
        }
        back.push((i, previous, updated));
    }
    checked
}

fn changes(rng: &mut Rng, n: usize) -> Vec<Change> {
    use Change::*;
    let kinds = [
        Usual,
        Usual,
        Usual,
        ManyRemoved,
        Growth,
        TitlesOnly,
        CastsOnly,
        Directors,
    ];
    (0..n).map(|_| *rng.pick(&kinds)).collect()
}

/// After any sequence of updates, a unique key index answers every lookup
/// as an index built from scratch over the same state, whether it was
/// updated in place, rebuilt or shared.
#[test]
fn unique_key_indexes_follow_delta_chains_exactly() {
    let mut outcomes = Outcomes::new();
    let mut checked = 0;
    for seed in 0..12 {
        let mut rng = Rng::new(1000 + seed);
        let changes = changes(&mut rng, 10);
        let chain = chain(seed, &changes);
        for paths in UNIQUE_KEYS {
            checked += follow_unique(&chain, paths, &mut rng, &mut outcomes, seed);
        }
    }
    eprintln!("{checked} updates checked: {outcomes:?}");
    // Every path of the update was taken.
    for expected in [
        format!("{:?}", Update::Incremental),
        format!("{:?}", Update::Shared),
        format!("{:?}", Update::Rebuilt(Rebuild::ManyRemoved)),
        format!("{:?}", Update::Rebuilt(Rebuild::ReplacedReference)),
        format!("{:?}", Update::Rebuilt(Rebuild::Costly)),
    ] {
        assert!(
            outcomes.contains_key(&expected),
            "{expected} never happened: {outcomes:?}"
        );
    }
    assert!(
        outcomes
            .keys()
            .any(|k| k.contains("Load") || k.contains("Memory") || k.contains("OrdinalWidth")),
        "growth never rebuilt: {outcomes:?}"
    );
}

/// After any sequence of updates, a hash index answers as one built from
/// scratch, and it reuses its tables when the records it reads did not
/// change, even in other type states.
#[test]
fn hash_indexes_follow_delta_chains_exactly() {
    let mut outcomes = Outcomes::new();
    for seed in 0..6 {
        let mut rng = Rng::new(2000 + seed);
        let changes = changes(&mut rng, 10);
        let chain = chain(seed, &changes);
        for &(type_name, select, paths) in HASH_INDEXES {
            let states = &chain.states;
            let mut index = HashIndex::new(&states[0], type_name, select, paths).unwrap();
            for (i, state) in states.iter().enumerate().skip(1) {
                let (updated, how) = index.update(state).unwrap();
                *outcomes.entry(format!("{how:?}")).or_default() += 1;
                let fresh = HashIndex::new(state, type_name, select, paths).unwrap();
                assert_same_hash(
                    &updated,
                    &fresh,
                    &format!("seed {seed} {paths:?} step {i}: {how:?}"),
                );
                index = updated;
            }
        }
    }
    eprintln!("{outcomes:?}");
    assert!(outcomes.contains_key("Rebound"), "{outcomes:?}");
}

/// A delta that changes only strings rebinds the set type whose hash key
/// reads them (a new type state with the same records): a hash index that
/// reads the set but not the strings keeps its tables, bound to the new
/// state's types, and answers as a fresh one.
#[test]
fn a_hash_index_keeps_its_tables_when_only_a_hash_key_type_changed() {
    let chain = chain(3, &[Change::TitlesOnly]);
    let (before, after) = (&chain.states[0], &chain.states[1]);
    let set_before = before.type_state("SetOfPerson").unwrap();
    let set_after = after.type_state("SetOfPerson").unwrap();
    assert!(
        !set_before.ptr_eq(set_after),
        "the set type was not rebound"
    );
    let changes = after.changes_since(before).unwrap();
    assert!(changes.get("String").is_some());
    for name in ["Cast", "SetOfPerson", "Person"] {
        assert!(changes.get(name).is_none(), "{name} changed");
    }
    let index = HashIndex::new(before, "Cast", "", ["actors.element"]).unwrap();
    let (updated, how) = index.update(after).unwrap();
    assert_eq!(how, Update::Rebound);
    assert_eq!(updated.approx_heap_size(), index.approx_heap_size());
    let fresh = HashIndex::new(after, "Cast", "", ["actors.element"]).unwrap();
    assert_same_hash(&updated, &fresh, "rebound");
    // The rebound index holds the new state's types, not the old ones.
    assert!(
        updated
            .state()
            .type_state("SetOfPerson")
            .unwrap()
            .ptr_eq(set_after)
    );
    // An index that reads the strings is rebuilt.
    let by_name = HashIndex::new(before, "Movie", "", ["director.name.value"]).unwrap();
    assert_eq!(
        by_name.update(after).unwrap().1,
        Update::Rebuilt(Rebuild::Changed)
    );
    // A unique key index whose types did not change shares its table.
    let by_id = UniqueKeyIndex::new(before, "Cast", ["movieId"]);
    if let Ok(by_id) = by_id {
        assert_eq!(by_id.update(after).unwrap().1, Update::Shared);
    }
}

/// Removing one of several records with the same key leaves the others
/// findable, the lowest ordinal first, and duplicates exactly counted.
#[test]
fn removing_a_duplicate_keeps_the_others() {
    // Every movie has one of a hundred ids: runs of duplicates, short enough
    // for an update to cost less than a rebuild.
    let mut catalog = Catalog::new(7, 200);
    for m in &mut catalog.movies {
        m.id %= 100;
    }
    let mut state = WriteState::new();
    for s in crate::schema::parse_all(MODEL).unwrap() {
        state.add_type(s).unwrap();
    }
    catalog.write(&state);
    let mut snapshot = Vec::new();
    state.write_snapshot(&mut snapshot).unwrap();
    state.prepare_for_next_cycle();
    let mut read = ReadState::read_snapshot(&snapshot[..]).unwrap();
    let mut index = UniqueKeyIndex::new(&read, "Movie", ["id"]).unwrap();
    let mut incremental = 0;
    for step in 0..6 {
        // Remove a few movies, the lowest ordinals of their key included.
        for _ in 0..4 {
            let i = catalog.rng.index(catalog.movies.len());
            catalog.movies.remove(i);
        }
        catalog.write(&state);
        let mut delta = Vec::new();
        state.write_delta(&mut delta).unwrap();
        state.prepare_for_next_cycle();
        read = read.apply_delta(&delta[..]).unwrap();
        let (updated, how) = index.update(&read).unwrap();
        incremental += usize::from(how == Update::Incremental);
        let fresh = UniqueKeyIndex::new(&read, "Movie", ["id"]).unwrap();
        assert_same(&updated, &fresh, &index, &format!("step {step}"));
        for id in 0..100i64 {
            assert_eq!(updated.find(id), fresh.find(id), "step {step}, id {id}");
        }
        index = updated;
    }
    assert!(incremental >= 2, "{incremental} incremental updates");
}

/// Whether a key has duplicates is cached the first time it is asked: an
/// update must answer for its own records, not carry the cache forward.
#[test]
fn duplicates_are_answered_for_the_new_records() {
    let mut catalog = Catalog::new(11, 100);
    for (i, m) in catalog.movies.iter_mut().enumerate() {
        m.id = i as i64;
    }
    let mut state = WriteState::new();
    for s in crate::schema::parse_all(MODEL).unwrap() {
        state.add_type(s).unwrap();
    }
    let mut next = |catalog: &Catalog, read: Option<&ReadState>| {
        catalog.write(&state);
        let mut blob = Vec::new();
        let read = match read {
            None => {
                state.write_snapshot(&mut blob).unwrap();
                ReadState::read_snapshot(&blob[..]).unwrap()
            }
            Some(read) => {
                state.write_delta(&mut blob).unwrap();
                read.apply_delta(&blob[..]).unwrap()
            }
        };
        state.prepare_for_next_cycle();
        read
    };
    let mut read = next(&catalog, None);
    let mut index = UniqueKeyIndex::new(&read, "Movie", ["id"]).unwrap();
    for (step, expected) in [true, false, true, false].into_iter().enumerate() {
        assert_eq!(index.contains_duplicates(), !expected, "step {step}");
        if expected {
            let mut copy = catalog.movies[step].clone();
            copy.title += 1;
            catalog.movies.push(copy);
        } else {
            catalog.movies.pop();
        }
        read = next(&catalog, Some(&read));
        let (updated, how) = index.update(&read).unwrap();
        assert_eq!(how, Update::Incremental, "step {step}");
        assert_eq!(updated.contains_duplicates(), expected, "step {step}");
        assert_eq!(updated.duplicate_keys().count(), usize::from(expected));
        index = updated;
    }
}

/// The delta chains Java's producer wrote (`tests/data`): indexes follow
/// them forward one delta at a time, in one hop from the first state to the
/// last, and back along the reverse deltas, and answer as fresh builds do;
/// a key that a state cannot be indexed by fails the update as it fails the
/// build.
#[test]
fn indexes_follow_javas_delta_chains_exactly() {
    let chains: &[(&str, u32, &str, &[&[&str]])] = &[
        (
            "delta-model",
            4,
            "Movie",
            &[
                &["id"],
                &["title"],
                &["studio.name", "year"],
                &["studio.country.code"],
                &["director.name"],
                &["director!"],
            ],
        ),
        (
            "delta-reshard",
            6,
            "Movie",
            &[
                &["id"],
                &["title"],
                &["released", "studio.country.code"],
                &["director.name"],
                &["year"],
            ],
        ),
        (
            "delta-collections",
            4,
            "Catalog",
            &[&["id"], &["tags!"], &["cast!"]],
        ),
    ];
    let hash: &[(&str, &str, &[&str])] = &[
        ("delta-model", "Movie", &["director.name.value"]),
        ("delta-reshard", "Movie", &["studio.country.code"]),
        ("delta-collections", "Catalog", &["cast.element.actorId"]),
        ("delta-collections", "Catalog", &["genres.element"]),
    ];
    let mut outcomes = Outcomes::new();
    for &(name, last, type_name, keys) in chains {
        let mut states =
            vec![ReadState::read_snapshot(&data(&format!("{name}-snapshot-1.blob"))[..]).unwrap()];
        for v in 1..last {
            let delta = data(&format!("{name}-delta-{v}-{}.blob", v + 1));
            let next = states.last().unwrap().apply_delta(&delta[..]).unwrap();
            states.push(next);
        }
        let mut back = vec![states.last().unwrap().clone()];
        for v in (1..last).rev() {
            let reverse = data(&format!("{name}-reversedelta-{}-{v}.blob", v + 1));
            let previous = back.last().unwrap().apply_delta(&reverse[..]).unwrap();
            back.push(previous);
        }
        let first_to_last = [states[0].clone(), states[states.len() - 1].clone()];
        for paths in keys {
            for (walk, path) in [
                ("forward", &states[..]),
                ("back", &back[..]),
                ("hop", &first_to_last[..]),
            ] {
                let mut index: Option<UniqueKeyIndex> = None;
                for (i, state) in path.iter().enumerate() {
                    let at = format!("{name} {paths:?} {walk} {i}");
                    let fresh = UniqueKeyIndex::new(state, type_name, *paths);
                    let Some(previous) = &index else {
                        index = fresh.ok();
                        continue;
                    };
                    previous.contains_duplicates();
                    match (previous.update(state), fresh) {
                        (Ok((updated, how)), Ok(fresh)) => {
                            *outcomes.entry(format!("{how:?}")).or_default() += 1;
                            assert_same(&updated, &fresh, previous, &format!("{at}: {how:?}"));
                            index = Some(updated);
                        }
                        (Err(e), Err(fresh)) => {
                            assert_eq!(e, fresh, "{at}");
                            index = None;
                        }
                        (updated, fresh) => panic!(
                            "{at}: updated {:?}, fresh {:?}",
                            updated.map(|u| u.1),
                            fresh.map(|_| ())
                        ),
                    }
                }
            }
        }
    }
    for &(name, type_name, paths) in hash {
        let first =
            ReadState::read_snapshot(&data(&format!("{name}-snapshot-1.blob"))[..]).unwrap();
        let mut index = HashIndex::new(&first, type_name, "", paths).unwrap();
        let mut state = first;
        for v in 1.. {
            let Ok(delta) = std::fs::read(format!(
                "{}/tests/data/{name}-delta-{v}-{}.blob",
                env!("CARGO_MANIFEST_DIR"),
                v + 1
            )) else {
                break;
            };
            state = state.apply_delta(&delta[..]).unwrap();
            let (updated, how) = index.update(&state).unwrap();
            *outcomes.entry(format!("hash {how:?}")).or_default() += 1;
            let fresh = HashIndex::new(&state, type_name, "", paths).unwrap();
            assert_same_hash(&updated, &fresh, &format!("{name} {paths:?} {v}"));
            index = updated;
        }
    }
    // The chains are small and change much of each type: the updates
    // rebuild (too many records removed, or a wider ordinal).
    eprintln!("{outcomes:?}");
    assert!(outcomes.values().sum::<usize>() > 50, "{outcomes:?}");
}

/// Long runs of duplicate keys make an update read more keys than a
/// rebuild would: it gives up and rebuilds, with the same answers.
#[test]
fn an_update_reading_more_keys_than_a_rebuild_rebuilds() {
    let mut catalog = Catalog::new(5, 300);
    for m in &mut catalog.movies {
        m.id %= 2;
    }
    let mut state = WriteState::new();
    for s in crate::schema::parse_all(MODEL).unwrap() {
        state.add_type(s).unwrap();
    }
    catalog.write(&state);
    let mut blob = Vec::new();
    state.write_snapshot(&mut blob).unwrap();
    state.prepare_for_next_cycle();
    let before = ReadState::read_snapshot(&blob[..]).unwrap();
    for _ in 0..6 {
        let i = catalog.rng.index(catalog.movies.len());
        catalog.movies.remove(i);
    }
    catalog.write(&state);
    let mut delta = Vec::new();
    state.write_delta(&mut delta).unwrap();
    let after = before.apply_delta(&delta[..]).unwrap();
    let index = UniqueKeyIndex::new(&before, "Movie", ["id"]).unwrap();
    let (updated, how) = index.update(&after).unwrap();
    assert_eq!(how, Update::Rebuilt(Rebuild::Costly));
    let fresh = UniqueKeyIndex::new(&after, "Movie", ["id"]).unwrap();
    assert_same(&updated, &fresh, &index, "costly");
}
