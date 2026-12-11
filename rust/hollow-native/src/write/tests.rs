// SPDX-License-Identifier: Apache-2.0

//! Round trips through the read side and the format facts and bugs Go's
//! write engine tests encode (`go/write/*_test.go`).

use super::*;
use crate::read::ReadState;
use crate::schema::{self, Schema};

fn state_with(model: &str) -> WriteState {
    let state = WriteState::new();
    for s in schema::parse_all(model).unwrap() {
        state.add_type(s).unwrap();
    }
    state
}

fn snapshot(state: &mut WriteState) -> ReadState {
    let mut blob = Vec::new();
    state.write_snapshot(&mut blob).unwrap();
    ReadState::read_snapshot(&blob[..]).unwrap()
}

#[test]
fn smoke() {
    let mut state = state_with(
        "Movie @PrimaryKey(id) { long id; string title; SetOfActor actors; }
         SetOfActor Set<Actor> @HashKey(name);
         Actor { string name; }",
    );
    let movie = state.object_type("Movie").unwrap();
    let actor = state.object_type("Actor").unwrap();
    let actors = state.set_type("SetOfActor").unwrap();
    {
        let mut w = state.writer();
        let a = w.object(&actor).set_str(0, "Keanu").add().unwrap();
        let b = w.object(&actor).set_str(0, "Carrie-Anne").add().unwrap();
        let set = w.add_set(&actors, &[a, b]).unwrap();
        w.object(&movie)
            .set_long(0, 1)
            .set_str(1, "The Matrix")
            .set_ref(2, set)
            .add()
            .unwrap();
        w.object(&movie)
            .set_long(0, 2)
            .set_str(1, "日本語")
            .add()
            .unwrap();
    }
    let read = snapshot(&mut state);
    let movies = read.object_type("Movie").unwrap();
    assert_eq!(movies.populated_ordinals().len(), 2);
    assert_eq!(movies.read_long(0, 0), Some(1));
    assert_eq!(movies.read_str(1, 1).unwrap().to_string(), "日本語");
    let sets = read.set_type("SetOfActor").unwrap();
    let set = sets.record(movies.read_ref(0, 2).unwrap()).unwrap();
    assert_eq!(set.len(), 2);
    assert_eq!(set.find("Keanu"), Some(0));
    assert_eq!(set.find("Carrie-Anne"), Some(1));
    let _ = Schema::parse("A { int a; }");
}
