// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::{diff, schema, write::WriteState};

fn snapshot(text: &str, populate: impl FnOnce(&WriteState)) -> ReadState {
    let mut state = WriteState::new();
    for ty in schema::parse_all(text).unwrap() {
        state.add_type(ty).unwrap();
    }
    populate(&state);
    let mut blob = Vec::new();
    state.write_snapshot(&mut blob).unwrap();
    ReadState::read_snapshot(&blob[..]).unwrap()
}

#[test]
fn java_delta_and_reverse_across_versions() {
    let one = ReadState::read_snapshot(
        &include_bytes!("../../tests/data/delta-model-snapshot-1.blob")[..],
    )
    .unwrap();
    let two = one
        .apply_delta(&include_bytes!("../../tests/data/delta-model-delta-1-2.blob")[..])
        .unwrap();
    let back = two
        .apply_delta(&include_bytes!("../../tests/data/delta-model-reversedelta-2-1.blob")[..])
        .unwrap();
    let mut history = History::new(NonZeroUsize::new(2).unwrap());
    history.record(1, one.clone());
    history.record(2, two);
    let change = history.diff_objects(1, 2, "Movie").unwrap();
    assert_eq!(change.matched_by, ["id"]);
    assert_eq!((change.added.len(), change.removed.len()), (4, 3));
    let movies = one.object_type("Movie").unwrap();
    let mut ids = Vec::new();
    for m in change.modified {
        assert_eq!(m.fields, ["title", "year", "studio", "director"]);
        ids.push(movies.read_long(m.before, 0).unwrap());
    }
    ids.sort_unstable();
    assert_eq!(ids, [4, 6, 8]);
    assert!(diff::objects(&one, &back).unwrap().is_empty());
    history.record(1, back);
    assert_eq!(history.versions().collect::<Vec<_>>(), [2, 1]);
    history.record(3, ReadState::empty());
    assert_eq!(history.versions().collect::<Vec<_>>(), [1, 3]);
    assert_eq!(
        history.diff_objects(2, 3, "Movie"),
        Err(Error::MissingVersion(2))
    );
    assert_eq!(
        history.diff_objects(1, 3, "Movie").unwrap().removed.len(),
        10
    );
    assert_eq!(history.diff_objects(3, 1, "Movie").unwrap().added.len(), 10);
    assert_eq!(
        history.diff_objects(1, 3, "No"),
        Err(Error::MissingType("No".into()))
    );
}

#[test]
fn keys_expand_and_schema_changes_follow_field_names() {
    let a = snapshot(
        "A @PrimaryKey(key) { K key; string old; int keep; long missing; } K { string value; }",
        |s| {
            let k = s.object_type("K").unwrap();
            let a = s.object_type("A").unwrap();
            let mut w = s.writer();
            let key = w.object(&k).set_str(0, "x").add().unwrap();
            w.object(&a)
                .set_ref(0, key)
                .set_str(1, "gone")
                .set_int(2, 8)
                .add()
                .unwrap();
        },
    );
    let b = snapshot(
        "A { int keep; K key; string new; long added; } K { string value; }",
        |s| {
            let k = s.object_type("K").unwrap();
            let a = s.object_type("A").unwrap();
            let mut w = s.writer();
            w.object(&k).set_str(0, "y").add().unwrap();
            let key = w.object(&k).set_str(0, "x").add().unwrap();
            w.object(&a)
                .set_int(0, 8)
                .set_ref(1, key)
                .set_str(2, "fresh")
                .add()
                .unwrap();
        },
    );
    let changes = diff::objects(&a, &b).unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].matched_by, ["key"]);
    assert_eq!(changes[0].modified[0].fields, ["new", "old"]);
    assert_eq!(changes[1].added, [0]);
    assert!(changes[1].matched_by.is_empty());
}

fn collections(reverse: bool, reorder_list: bool, swap_values: bool) -> ReadState {
    snapshot(
        "Root @PrimaryKey(id) { int id; L list; S set; M map; }
        L List<E>; S Set<E>; M Map<E,E>; E { string value; }",
        |s| {
            let mut w = s.writer();
            let e = s.object_type("E").unwrap();
            let mut values = if reverse { ["b", "a"] } else { ["a", "b"] }
                .map(|v| w.object(&e).set_str(0, v).add().unwrap());
            if reverse {
                values.reverse();
            }
            let [a, b] = values;
            let set = w.add_set(&s.set_type("S").unwrap(), &values).unwrap();
            if reorder_list {
                values.reverse();
            }
            let list = w.add_list(&s.list_type("L").unwrap(), &values).unwrap();
            let entries = if swap_values {
                [(a, b), (b, a)]
            } else {
                [(a, a), (b, b)]
            };
            let map = w.add_map(&s.map_type("M").unwrap(), &entries).unwrap();
            w.object(&s.object_type("Root").unwrap())
                .set_int(0, 7)
                .set_ref(1, list)
                .set_ref(2, set)
                .set_ref(3, map)
                .add()
                .unwrap();
        },
    )
}

#[test]
fn unrelated_chains_ignore_ordinals_and_hash_order_but_preserve_pairings() {
    let a = collections(false, false, false);
    let b = collections(true, false, false);
    assert!(diff::objects(&a, &b).unwrap().is_empty());
    let c = collections(true, true, true);
    let changes = diff::objects(&a, &c).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].type_name, "Root");
    assert_eq!(changes[0].modified[0].fields, ["list", "map"]);
}

#[test]
fn repeated_keys_consume_distinct_ordinals() {
    let make = |n| {
        snapshot("A @PrimaryKey(id) { int id; int n; }", |s| {
            let a = s.object_type("A").unwrap();
            for i in 0..n {
                s.writer()
                    .object(&a)
                    .set_int(0, 0)
                    .set_int(1, i)
                    .add()
                    .unwrap();
            }
        })
    };
    let change = diff_objects(&make(3), &make(2), "A").unwrap();
    assert_eq!(change.removed, [2]);
    assert!(change.modified.is_empty());
}

#[test]
fn unbindable_key_falls_back_to_content_and_null_matches_missing() {
    let old = snapshot("A @PrimaryKey(id) { int id; string s; }", |s| {
        s.writer()
            .object(&s.object_type("A").unwrap())
            .set_str(1, "text")
            .add()
            .unwrap();
    });
    let new = snapshot("A { string s; }", |s| {
        s.writer()
            .object(&s.object_type("A").unwrap())
            .set_str(0, "text")
            .add()
            .unwrap();
    });
    let change = diff_objects(&old, &new, "A").unwrap();
    assert!(!change.changed());
    assert!(change.matched_by.is_empty());
}

#[test]
fn cycles_are_errors_for_both_deep_walks() {
    let state = snapshot("A { A next; }", |s| {
        s.writer()
            .object(&s.object_type("A").unwrap())
            .set_ref(0, 0)
            .add()
            .unwrap();
    });
    assert_eq!(
        diff_objects(&state, &state, "A"),
        Err(Error::Cycle("A".into(), 0))
    );
    assert_eq!(
        crate::stringifier::object(&state, "A", 0),
        Err(crate::stringifier::Error::Cycle("A".into(), 0))
    );
}

#[test]
fn deeply_nested_snapshots_do_not_recurse() {
    // The root at ordinal zero references the rest in ascending order.
    let state = snapshot("A { A next; }", |s| {
        let ty = s.object_type("A").unwrap();
        let mut writer = s.writer();
        for next in 1..10_000 {
            writer.object(&ty).set_ref(0, next).add().unwrap();
        }
        writer.object(&ty).add().unwrap();
    });
    let text = crate::stringifier::object(&state, "A", 0).unwrap();
    assert!(text.contains("A(9999){next:null}"));
    assert!(diff::objects(&state, &state).unwrap().is_empty());
}

#[test]
fn null_key_leaf_is_valid_but_unreachable_key_falls_back_for_the_whole_type() {
    for paths in ["k.id", "group, k.id"] {
        let make = |n, unreachable| {
            snapshot(
                &format!("A @PrimaryKey({paths}) {{ int group; K k; int n; }} K {{ int id; }}"),
                |s| {
                    let mut writer = s.writer();
                    let a = s.object_type("A").unwrap();
                    let null_leaf = writer.object(&s.object_type("K").unwrap()).add().unwrap();
                    writer
                        .object(&a)
                        .set_int(0, 1)
                        .set_ref(1, null_leaf)
                        .set_int(2, n)
                        .add()
                        .unwrap();
                    if unreachable {
                        writer.object(&a).set_int(0, 2).set_int(2, n).add().unwrap();
                    }
                },
            )
        };
        let old = make(1, false);
        let new = make(2, false);
        let keyed = diff_objects(&old, &new, "A").unwrap();
        assert_eq!(keyed.matched_by, paths.split(", ").collect::<Vec<_>>());
        assert_eq!(keyed.modified[0].fields, ["n"]);
        for (left, right) in [(true, true), (true, false), (false, true)] {
            let change = diff_objects(&make(1, left), &make(2, right), "A").unwrap();
            assert!(change.matched_by.is_empty());
            assert!(change.modified.is_empty());
            assert_eq!(change.removed, if left { vec![0, 1] } else { vec![0] });
            assert_eq!(change.added, if right { vec![0, 1] } else { vec![0] });
        }
    }
}
