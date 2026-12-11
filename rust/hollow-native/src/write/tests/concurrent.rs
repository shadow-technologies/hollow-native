// SPDX-License-Identifier: Apache-2.0

//! Adds from many threads at once, ported from Go's `concurrent_test.go`:
//! identical records added concurrently get one ordinal, ordinals stay
//! dense, and a concurrently populated state holds what a sequentially
//! populated one holds.

use std::collections::{BTreeSet, HashMap};
use std::thread;

use super::super::{Error, ListType, MapType, ObjectType, SetType, WriteState, Writer};
use super::random::Model;
use super::{cycle, logical, snapshot, state_with};
use crate::read::{Ordinal, ReadState};
use crate::test_util::Rng;

const MODEL: &str = "String { string value; }
    Actor { long id; String name; }
    ListOfActor List<Actor>;
    SetOfString Set<String>;
    MapOfStringToActor Map<String, Actor>;
    Movie { long id; String title; ListOfActor actors; SetOfString tags; MapOfStringToActor roles; }";

struct Movies {
    string: ObjectType,
    actor: ObjectType,
    movie: ObjectType,
    list: ListType,
    set: SetType,
    map: MapType,
}

impl Movies {
    fn new(state: &WriteState) -> Movies {
        Movies {
            string: state.object_type("String").unwrap(),
            actor: state.object_type("Actor").unwrap(),
            movie: state.object_type("Movie").unwrap(),
            list: state.list_type("ListOfActor").unwrap(),
            set: state.set_type("SetOfString").unwrap(),
            map: state.map_type("MapOfStringToActor").unwrap(),
        }
    }

    fn string(&self, w: &mut Writer<'_>, s: &str) -> Ordinal {
        w.object(&self.string).set_str(0, s).add().unwrap()
    }

    /// Adds movie `id` and everything it references; actors, tags and
    /// titles repeat across movies.
    fn add(&self, w: &mut Writer<'_>, id: i64) -> Ordinal {
        let (mut actors, mut roles, mut tags) = (Vec::new(), Vec::new(), Vec::new());
        for k in 0..3 {
            let a = (id * 7 + k * 13) % 300;
            let name = self.string(w, &format!("actor {a}"));
            let actor = w
                .object(&self.actor)
                .set_long(0, a)
                .set_ref(1, name)
                .add()
                .unwrap();
            actors.push(actor);
            roles.push((self.string(w, &format!("role {k}")), actor));
            tags.push(self.string(w, &format!("tag {}", (id + k) % 11)));
        }
        let list = w.add_list(&self.list, &actors).unwrap();
        let set = w.add_set(&self.set, &tags).unwrap();
        let map = w.add_map(&self.map, &roles).unwrap();
        let title = self.string(w, &format!("title {id}"));
        w.object(&self.movie)
            .set_long(0, id)
            .set_ref(1, title)
            .set_ref(2, list)
            .set_ref(3, set)
            .set_ref(4, map)
            .add()
            .unwrap()
    }
}

/// The ordinals a type populates are exactly 0 to count - 1.
fn assert_dense(state: &ReadState) {
    for t in state.types() {
        let n = t.populated_ordinals().len() as u32;
        assert_eq!(
            t.populated_ordinals().iter().collect::<Vec<_>>(),
            (0..n).collect::<Vec<_>>(),
            "{}",
            t.name()
        );
    }
}

/// Many threads add every movie, each in its own order, so that identical
/// records race: every distinct record gets exactly one ordinal, every
/// thread sees the same ordinal for the same record, ordinals are dense and
/// the references of the written state are valid.
#[test]
fn concurrent_adds_of_overlapping_records() {
    let (threads, movies) = (16, 3000usize);
    let mut state = state_with(MODEL);
    let m = Movies::new(&state);
    let got: Vec<Vec<Ordinal>> = thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|t| {
                let (state, m) = (&state, &m);
                s.spawn(move || {
                    let mut w = state.writer();
                    let mut got = vec![0; movies];
                    for k in 0..movies {
                        let id = (k * 7919 + t * 104_729) % movies;
                        got[id] = m.add(&mut w, id as i64);
                    }
                    got
                })
            })
            .collect();
        workers.into_iter().map(|w| w.join().unwrap()).collect()
    });
    for g in &got[1..] {
        assert_eq!(g, &got[0]);
    }
    assert_eq!(got[0].iter().collect::<BTreeSet<_>>().len(), movies);
    assert_eq!(state.populated_count("Movie"), Some(movies));
    assert_eq!(state.populated_count("Actor"), Some(300));
    let read = snapshot(&mut state);
    assert_dense(&read);
    let strings = read.object_type("String").unwrap();
    let distinct: BTreeSet<String> = strings
        .populated_ordinals()
        .iter()
        .map(|o| strings.read_str(o, 0).unwrap().to_string())
        .collect();
    assert_eq!(distinct.len(), movies + 300 + 3 + 11);
    assert_eq!(strings.populated_ordinals().len(), distinct.len());
    let movie = read.object_type("Movie").unwrap();
    for (id, &o) in got[0].iter().enumerate() {
        assert_eq!(movie.read_long(o, 0), Some(id as i64));
        let title = movie.read_ref(o, 1).unwrap();
        assert_eq!(
            strings.read_str(title, 0).unwrap().to_string(),
            format!("title {id}")
        );
    }
}

fn add_ids(state: &WriteState, m: &Movies, ids: &[i64], threads: usize) {
    thread::scope(|s| {
        for t in 0..threads {
            s.spawn(move || {
                let mut w = state.writer();
                for id in ids.iter().skip(t).step_by(threads) {
                    m.add(&mut w, *id);
                }
            });
        }
    });
}

/// Several cycles populated concurrently, with records removed and changed
/// between cycles, hold the same data as the same cycles populated
/// sequentially.
#[test]
fn concurrent_cycles_match_sequential_ones() {
    let mut seq = state_with(MODEL);
    let mut conc = state_with(MODEL);
    let (ms, mc) = (Movies::new(&seq), Movies::new(&conc));
    for (c, ids) in [(0..2000), (500..2500), (0..300), (100..3100)]
        .into_iter()
        .enumerate()
    {
        let ids: Vec<i64> = ids.collect();
        add_ids(&seq, &ms, &ids, 1);
        add_ids(&conc, &mc, &ids, 8);
        let (a, _, _) = cycle(&mut seq);
        let (b, _, _) = cycle(&mut conc);
        assert_eq!(logical(&b), logical(&a), "cycle {c}");
        if c == 0 {
            assert_dense(&b);
        }
    }
}

/// Records of the previous cycle are kept, some of this cycle's are
/// removed again and the state is read, from several threads, while others
/// add enough records to grow the type's tables: the state written holds
/// exactly the records kept and added, less those removed.
#[test]
fn carrying_over_and_removing_alongside_adds() {
    let mut state = state_with("T { long id; }");
    let t = state.object_type("T").unwrap();
    let (previous, added, adders) = (5000i64, 20000i64, 4i64);
    let prev: Vec<Ordinal> = {
        let mut w = state.writer();
        (0..previous)
            .map(|id| w.object(&t).set_long(0, id).add().unwrap())
            .collect()
    };
    let _ = snapshot(&mut state);
    state.prepare_for_next_cycle();
    thread::scope(|s| {
        for g in 0..adders {
            let (state, t) = (&state, &t);
            s.spawn(move || {
                let mut w = state.writer();
                let mut id = previous + g;
                while id < previous + added {
                    let o = w.object(t).set_long(0, id).add().unwrap();
                    if id % 10 == 0 {
                        state.remove_ordinal_from_this_cycle("T", o).unwrap();
                    }
                    id += adders;
                }
            });
        }
        for g in 0..2usize {
            let (state, prev) = (&state, &prev);
            s.spawn(move || {
                for id in (g * 2..previous as usize).step_by(4) {
                    state
                        .add_ordinal_from_previous_cycle("T", prev[id])
                        .unwrap();
                }
            });
        }
        s.spawn(|| {
            for _ in 0..100 {
                let _ = state.populated_count("T");
            }
        });
    });
    let read = snapshot(&mut state);
    let o = read.object_type("T").unwrap();
    let mut got: Vec<i64> = o
        .populated_ordinals()
        .iter()
        .map(|x| o.read_long(x, 0).unwrap())
        .collect();
    got.sort_unstable();
    let want: Vec<i64> = (0..previous + added)
        .filter(|&id| (id < previous && id % 2 == 0) || (id >= previous && id % 10 != 0))
        .collect();
    assert_eq!(got, want);
    assert_eq!(state.populated_count("T"), Some(want.len()));
}

/// Random data models populated from several threads, over cycles with
/// compaction between them: in the first cycle ordinals are dense, and
/// every cycle holds the data a sequential population holds.
#[test]
fn random_models_from_many_threads() {
    for seed in 0..8 {
        let mut rng = Rng::new(100 + seed);
        let model = Model::generate(&mut rng, 8);
        let mut conc = model.state();
        for c in 0..3 {
            let records = model.records(&mut rng, 800);
            model.add_all(&conc, &records, 6);
            let mut seq = model.state();
            model.add_all(&seq, &records, 1);
            let (read, _, _) = cycle(&mut conc);
            if c == 0 {
                assert_dense(&read);
            }
            assert_eq!(
                logical(&read),
                logical(&snapshot(&mut seq)),
                "seed {seed} cycle {c}"
            );
        }
    }
}

/// Types registered while other threads add records.
#[test]
fn registering_types_while_adding() {
    let state = WriteState::new();
    state
        .add_type(crate::schema::Schema::parse("A { int v; }").unwrap())
        .unwrap();
    let a = state.object_type("A").unwrap();
    let names: HashMap<usize, String> = (0..64).map(|i| (i, format!("B{i}"))).collect();
    thread::scope(|s| {
        s.spawn(|| {
            let mut w = state.writer();
            for v in 0..20_000 {
                w.object(&a).set_int(0, v).add().unwrap();
            }
        });
        s.spawn(|| {
            for name in names.values() {
                let schema = crate::schema::Schema::parse(&format!("{name} {{ int v; }}")).unwrap();
                state.add_type(schema).unwrap();
                let b = state.object_type(name).unwrap();
                state.writer().object(&b).set_int(0, 1).add().unwrap();
            }
        });
    });
    assert_eq!(state.populated_count("A"), Some(20_000));
    assert_eq!(state.schemas().len(), 65);
    let _: Option<Error> = None;
}
