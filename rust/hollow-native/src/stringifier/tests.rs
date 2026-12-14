// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::read::{ReadOptions, TypeFilter};
use crate::{schema, write::WriteState};

fn snapshot(text: &str, populate: impl FnOnce(&WriteState)) -> Vec<u8> {
    let mut state = WriteState::new();
    for ty in schema::parse_all(text).unwrap() {
        state.add_type(ty).unwrap();
    }
    populate(&state);
    let mut blob = Vec::new();
    state.write_snapshot(&mut blob).unwrap();
    blob
}

#[test]
fn scalar_encodings_and_reserved_names() {
    let blob = snapshot(
        "A { int _ordinal; string _type; bytes payload; boolean ok; long n; double d; float f; string absent; }",
        |s| {
            s.writer()
                .object(&s.object_type("A").unwrap())
                .set_int(0, 7)
                .set_str(1, "a\n\"\\🌍\t\r\0")
                .set_bytes(2, &[0, 127, 128, 255])
                .set_bool(3, true)
                .set_long(4, i64::MAX)
                .set_double(5, -0.5)
                .set_float(6, 1.25)
                .add()
                .unwrap();
        },
    );
    let state = ReadState::read_snapshot(&blob[..]).unwrap();
    assert_eq!(
        object_json(&state, "A", 0).unwrap(),
        r#"{"_ordinal":7,"_type":"a\n\"\\🌍\t\r\u0000","payload":[0,127,-128,-1],"ok":true,"n":9223372036854775807,"d":-0.5,"f":1.25,"absent":null}"#
    );
    assert_eq!(
        object(&state, "A", 0).unwrap(),
        r#"A(0){_ordinal:7, _type:"a\n\"\\🌍\t\r\u0000", payload:[0, 127, -128, -1], ok:true, n:9223372036854775807, d:-0.5, f:1.25, absent:null}"#
    );
    let mut out = String::new();
    quote(&mut out, [0xd800, 65, 0xdc00].into_iter());
    assert_eq!(out, r#""\ud800A\udc00""#);
}

#[test]
fn all_collection_forms_expand_shared_records_in_order() {
    let blob = snapshot(
        "Root { L items; S tags; M pairs; } T { int v; } L List<T>; S Set<T>; M Map<T,T>;",
        |s| {
            let t = s.object_type("T").unwrap();
            let mut w = s.writer();
            let a = w.object(&t).set_int(0, 7).add().unwrap();
            let b = w.object(&t).set_int(0, 8).add().unwrap();
            let list = w.add_list(&s.list_type("L").unwrap(), &[b, a, b]).unwrap();
            let set = w.add_set(&s.set_type("S").unwrap(), &[b, a]).unwrap();
            let map = w
                .add_map(&s.map_type("M").unwrap(), &[(b, a), (a, b)])
                .unwrap();
            w.object(&s.object_type("Root").unwrap())
                .set_ref(0, list)
                .set_ref(1, set)
                .set_ref(2, map)
                .add()
                .unwrap();
        },
    );
    let state = ReadState::read_snapshot(&blob[..]).unwrap();
    assert_eq!(
        object(&state, "Root", 0).unwrap(),
        "Root(0){items:[T(1){v:8}, T(0){v:7}, T(1){v:8}], tags:{T(0){v:7}, T(1){v:8}}, pairs:{T(0){v:7}:T(1){v:8}, T(1){v:8}:T(0){v:7}}}"
    );
    let a = r#"{"_type":"T","_ordinal":0,"v":7}"#;
    let b = r#"{"_type":"T","_ordinal":1,"v":8}"#;
    assert_eq!(
        object_json(&state, "Root", 0).unwrap(),
        format!(
            r#"{{"_type":"Root","_ordinal":0,"items":[{b},{a},{b}],"tags":[{a},{b}],"pairs":[{{"key":{a},"value":{b}}},{{"key":{b},"value":{a}}}]}}"#
        )
    );
    assert_eq!(object(&state, "L", 0), Err(Error::NotObject("L".into())));
    assert_eq!(
        object(&state, "T", 10),
        Err(Error::MissingRecord("T".into(), 10))
    );
}

#[test]
fn filtered_references_keep_their_identity() {
    let blob = snapshot("Root { T child; } T { int v; }", |s| {
        s.writer()
            .object(&s.object_type("T").unwrap())
            .set_int(0, 3)
            .add()
            .unwrap();
        s.writer()
            .object(&s.object_type("Root").unwrap())
            .set_ref(0, 0)
            .add()
            .unwrap();
    });
    let state = ReadOptions::new()
        .filter(TypeFilter::new().exclude("T"))
        .read_snapshot(&blob[..])
        .unwrap();
    assert_eq!(object(&state, "Root", 0).unwrap(), "Root(0){child:T(0)}");
    assert_eq!(
        object_json(&state, "Root", 0).unwrap(),
        r#"{"_type":"Root","_ordinal":0,"child":{"_type":"T","_ordinal":0}}"#
    );
    assert_eq!(
        crate::diff::objects(&state, &state),
        Err(crate::history::Error::MissingRecord("T".into(), 0))
    );
}

#[test]
fn json_rejects_nonfinite_numbers() {
    let blob = snapshot("A { double value; }", |s| {
        s.writer()
            .object(&s.object_type("A").unwrap())
            .set_double(0, f64::INFINITY)
            .add()
            .unwrap();
    });
    let state = ReadState::read_snapshot(&blob[..]).unwrap();
    assert_eq!(
        object_json(&state, "A", 0),
        Err(Error::NonFinite("value".into()))
    );
    assert!(object(&state, "A", 0).is_ok());
}

#[test]
fn wide_lists_and_empty_collections_have_correct_delimiters() {
    let blob = snapshot(
        "A { L items; S s; M m; } E { int n; } L List<E>; S Set<E>; M Map<E,E>;",
        |s| {
            let mut writer = s.writer();
            let elem = writer
                .object(&s.object_type("E").unwrap())
                .set_int(0, 7)
                .add()
                .unwrap();
            let items = writer
                .add_list(&s.list_type("L").unwrap(), &vec![elem; 20_000])
                .unwrap();
            let set = writer.add_set(&s.set_type("S").unwrap(), &[]).unwrap();
            let map = writer.add_map(&s.map_type("M").unwrap(), &[]).unwrap();
            writer
                .object(&s.object_type("A").unwrap())
                .set_ref(0, items)
                .set_ref(1, set)
                .set_ref(2, map)
                .add()
                .unwrap();
        },
    );
    let text = object(&ReadState::read_snapshot(&blob[..]).unwrap(), "A", 0).unwrap();
    let items = text
        .strip_prefix("A(0){items:[")
        .unwrap()
        .strip_suffix("], s:{}, m:{}}")
        .unwrap();
    assert_eq!(items.split(", ").count(), 20_000);
    assert!(items.split(", ").all(|item| item == "E(0){n:7}"));
}
