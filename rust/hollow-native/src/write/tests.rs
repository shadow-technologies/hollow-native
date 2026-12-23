// SPDX-License-Identifier: Apache-2.0

//! The write state's tests: round trips through the read side, and the
//! format facts and bugs Go's write engine tests encode
//! (`go/write/*_test.go`).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::thread;

use super::*;
use crate::blob::BlobHeader;
use crate::read::{FieldValue, KeyValue, ReadState, TypeState as ReadType};
use crate::schema;
use crate::test_util::Rng;

mod concurrent;
mod random;

pub(super) fn state_with(model: &str) -> WriteState {
    let state = WriteState::new();
    for s in schema::parse_all(model).unwrap() {
        state.add_type(s).unwrap();
    }
    state
}

pub(super) fn snapshot_bytes(state: &mut WriteState) -> Vec<u8> {
    let mut blob = Vec::new();
    state.write_snapshot(&mut blob).unwrap();
    blob
}

pub(super) fn snapshot(state: &mut WriteState) -> ReadState {
    ReadState::read_snapshot(&snapshot_bytes(state)[..]).unwrap()
}

/// Writes the cycle's snapshot, delta and reverse delta, ends the cycle and
/// returns the state the snapshot holds and the deltas.
pub(super) fn cycle(state: &mut WriteState) -> (ReadState, Vec<u8>, Vec<u8>) {
    let read = snapshot(state);
    let (mut delta, mut reverse) = (Vec::new(), Vec::new());
    state.write_delta(&mut delta).unwrap();
    state.write_reverse_delta(&mut reverse).unwrap();
    state.prepare_for_next_cycle();
    (read, delta, reverse)
}

/// A record of a read state with its references inlined: what a
/// consumer sees independently of ordinals (the parity suite's logical
/// dump).
pub(super) fn render(state: &ReadState, type_name: &str, ordinal: u32, out: &mut String) {
    match state.type_state(type_name) {
        Some(ReadType::Object(o)) => {
            out.push('(');
            for (i, field) in o.schema().fields().iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                match o.read_value(ordinal, i) {
                    None => out.push('~'),
                    Some(FieldValue::Int(v)) => write!(out, "{v}").unwrap(),
                    Some(FieldValue::Long(v)) => write!(out, "{v}").unwrap(),
                    Some(FieldValue::Bool(v)) => write!(out, "{v}").unwrap(),
                    Some(FieldValue::Float(v)) => write!(out, "f{:08x}", v.to_bits()).unwrap(),
                    Some(FieldValue::Double(v)) => write!(out, "d{:016x}", v.to_bits()).unwrap(),
                    Some(FieldValue::String(s)) => write!(out, "{:?}", s.to_string()).unwrap(),
                    Some(FieldValue::Bytes(b)) => {
                        out.push('x');
                        for byte in b {
                            write!(out, "{byte:02x}").unwrap();
                        }
                    }
                    Some(FieldValue::Ref(r)) => {
                        let target = field.field_type().referenced_type().unwrap();
                        render(state, target, r, out);
                    }
                }
            }
            out.push(')');
        }
        Some(ReadType::List(l)) => {
            let element = l.schema().element_type();
            out.push('[');
            for (i, e) in l.record(ordinal).unwrap().iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                render(state, element, e, out);
            }
            out.push(']');
        }
        Some(ReadType::Set(s)) => {
            let element = s.schema().element_type();
            let mut parts: Vec<String> = s
                .record(ordinal)
                .unwrap()
                .iter()
                .map(|e| {
                    let mut r = String::new();
                    render(state, element, e, &mut r);
                    r
                })
                .collect();
            parts.sort();
            write!(out, "{{{}}}", parts.join(",")).unwrap();
        }
        Some(ReadType::Map(m)) => {
            let (kt, vt) = (m.schema().key_type(), m.schema().value_type());
            let mut parts: Vec<String> = m
                .record(ordinal)
                .unwrap()
                .iter()
                .map(|(k, v)| {
                    let mut r = String::new();
                    render(state, kt, k, &mut r);
                    r.push('=');
                    render(state, vt, v, &mut r);
                    r
                })
                .collect();
            parts.sort();
            write!(out, "{{{}}}", parts.join(",")).unwrap();
        }
        None => out.push('?'),
    }
}

/// Every populated record of every type, rendered, sorted: equal for two
/// states that hold the same data, whatever their ordinals.
pub(super) fn logical(state: &ReadState) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    for t in state.types() {
        let mut records: Vec<String> = t
            .populated_ordinals()
            .iter()
            .map(|o| {
                let mut r = String::new();
                render(state, t.name(), o, &mut r);
                r
            })
            .collect();
        records.sort();
        out.insert(t.name().to_owned(), records);
    }
    out
}

/// The blob with its randomized tags (bytes 4 to 20) zeroed, to compare the
/// blobs of two states.
pub(super) fn without_tags(mut blob: Vec<u8>) -> Vec<u8> {
    blob[4..20].fill(0);
    blob
}

const ALL_TYPES: &str =
    "All { int i; long l; float f; double d; boolean b; string s; bytes y; String r; }
                         String { string value; }";

#[test]
fn every_field_type_round_trips() {
    let mut state = state_with(ALL_TYPES);
    let all = state.object_type("All").unwrap();
    let string = state.object_type("String").unwrap();
    let (full, empty) = {
        let mut w = state.writer();
        let mut rec = w.object(&all);
        let s = rec
            .writer()
            .object(&string)
            .set_str(0, "ref")
            .add()
            .unwrap();
        rec.set_int(0, -7)
            .set_long(1, 1 << 40)
            .set_float(2, 1.5)
            .set_double(3, -2.25)
            .set_bool(4, true)
            .set_str(5, "héllo 😀")
            .set_bytes(6, &[0, 255, 7])
            .set_ref(7, s);
        let full = rec.add().unwrap();
        let empty = rec.add().unwrap(); // cleared by the add
        (full, empty)
    };
    assert_ne!(full, empty);
    let read = snapshot(&mut state);
    let o = read.object_type("All").unwrap();
    assert_eq!(o.read_int(full, 0), Some(-7));
    assert_eq!(o.read_long(full, 1), Some(1 << 40));
    assert_eq!(o.read_float(full, 2), Some(1.5));
    assert_eq!(o.read_double(full, 3), Some(-2.25));
    assert_eq!(o.read_bool(full, 4), Some(true));
    assert_eq!(o.read_str(full, 5).unwrap().to_string(), "héllo 😀");
    assert_eq!(o.read_bytes(full, 6), Some(&[0, 255, 7][..]));
    let r = o.read_ref(full, 7).unwrap();
    assert_eq!(
        read.object_type("String")
            .unwrap()
            .read_str(r, 0)
            .unwrap()
            .to_string(),
        "ref"
    );
    for field in 0..8 {
        assert!(o.is_null(empty, field), "field {field} of the empty record");
    }
}

/// Java's null sentinels: `i32::MIN` and `i64::MIN` store null; any NaN is
/// stored as Java's canonical NaN, which is not the null bit pattern; empty
/// bytes and strings are values.
#[test]
fn null_sentinels() {
    let mut state = state_with(ALL_TYPES);
    let all = state.object_type("All").unwrap();
    let (nan, inf, empty) = {
        let mut w = state.writer();
        let nan = w
            .object(&all)
            .set_int(0, i32::MIN)
            .set_long(1, i64::MIN)
            .set_float(2, f32::from_bits(0x7fc0_0055))
            .set_double(3, f64::from_bits(0x7ff8_0000_0000_0077))
            .set_bytes(6, &[])
            .add()
            .unwrap();
        let inf = w
            .object(&all)
            .set_float(2, f32::NEG_INFINITY)
            .set_double(3, f64::INFINITY)
            .set_str(5, "")
            .add()
            .unwrap();
        let empty = w.object(&all).add().unwrap();
        (nan, inf, empty)
    };
    assert_ne!(
        nan, empty,
        "a record of sentinels was stored as the all-null record"
    );
    let read = snapshot(&mut state);
    let o = read.object_type("All").unwrap();
    assert!(o.is_null(nan, 0) && o.is_null(nan, 1));
    assert_eq!(o.read_float(nan, 2).map(f32::to_bits), Some(0x7fc0_0000));
    assert_eq!(
        o.read_double(nan, 3).map(f64::to_bits),
        Some(0x7ff8_0000_0000_0000)
    );
    assert_eq!(o.read_bytes(nan, 6), Some(&[][..]));
    assert_eq!(o.read_float(inf, 2), Some(f32::NEG_INFINITY));
    assert_eq!(o.read_double(inf, 3), Some(f64::INFINITY));
    assert_eq!(
        o.read_str(inf, 5).map(|s| s.to_string()),
        Some(String::new())
    );
    assert!(o.is_null(empty, 2) && o.is_null(empty, 3));
}

fn int_model() -> (WriteState, ObjectType) {
    let state = state_with("T { int v; }");
    let t = state.object_type("T").unwrap();
    (state, t)
}

fn add_ints(state: &WriteState, t: &ObjectType, values: &[i32]) -> Vec<u32> {
    let mut w = state.writer();
    values
        .iter()
        .map(|&v| w.object(t).set_int(0, v).add().unwrap())
        .collect()
}

/// A record keeps its ordinal for as long as it is added in each cycle; a
/// removed record's ordinal is not reused in the cycle that removes it (the
/// reverse delta needs the record), and from the next one smallest first.
#[test]
fn ordinals_are_stable_and_freed_ordinals_reused_later() {
    let (mut state, t) = int_model();
    assert_eq!(add_ints(&state, &t, &[0, 1, 2, 3]), [0, 1, 2, 3]);
    let _ = cycle(&mut state);
    // Cycle 2 drops 1 and 2 and adds 10.
    assert_eq!(add_ints(&state, &t, &[3, 0, 10]), [3, 0, 4]);
    let _ = cycle(&mut state);
    // Cycle 3 reuses the freed ordinals, smallest first.
    add_ints(&state, &t, &[0, 3, 10]);
    assert_eq!(add_ints(&state, &t, &[20, 21, 22]), [1, 2, 5]);
    let _ = cycle(&mut state);
}

#[test]
fn no_change_and_reset() {
    let (mut state, t) = int_model();
    assert!(
        !state.has_changed_since_last_cycle(),
        "an empty state has changed"
    );
    add_ints(&state, &t, &[1]);
    let _ = cycle(&mut state);
    add_ints(&state, &t, &[1]);
    assert!(
        !state.has_changed_since_last_cycle(),
        "the same state reports a change"
    );
    add_ints(&state, &t, &[2]);
    assert!(state.has_changed_since_last_cycle());
    state.reset_to_last_prepare_for_next_cycle();
    assert_eq!(state.populated_count("T"), Some(0));
    // The ordinal the discarded record took is free again.
    assert_eq!(add_ints(&state, &t, &[1, 3]), [0, 1]);
    let _ = cycle(&mut state);
    // A written cycle refuses records until the next one starts.
    let _ = snapshot(&mut state);
    let mut w = state.writer();
    assert!(matches!(
        w.object(&t).set_int(0, 4).add(),
        Err(Error::CycleWritten)
    ));
    assert!(matches!(
        state.add_all_objects_from_previous_cycle(),
        Err(Error::CycleWritten)
    ));
    drop(w);
    // prepare_for_next_cycle is a no-op until something is written.
    state.prepare_for_next_cycle();
    add_ints(&state, &t, &[1, 3]);
    state.prepare_for_next_cycle();
    assert_eq!(state.populated_count("T"), Some(2));
}

#[test]
fn deltas_can_leave_an_unused_ordinal_at_the_end() {
    for shards in [1, 4] {
        let mut state = WriteState::new();
        let schema = schema::parse_all("T { int id; }").unwrap().remove(0);
        state.add_type_with_shards(schema, shards).unwrap();
        let t = state.object_type("T").unwrap();
        add_ints(&state, &t, &[0]);
        let (first, _, _) = cycle(&mut state);
        add_ints(&state, &t, &[0, 1, 2]);
        state.remove_ordinal_from_this_cycle("T", 2).unwrap();
        let (second, delta, reverse) = cycle(&mut state);
        let next = first.apply_delta(&delta[..]).unwrap();
        assert_eq!(logical(&next), logical(&second));
        assert_eq!(
            next.object_type("T").unwrap().max_ordinal(),
            second.object_type("T").unwrap().max_ordinal()
        );
        assert_eq!(
            logical(&next.apply_delta(&reverse[..]).unwrap()),
            logical(&first)
        );
    }
}

#[test]
fn carrying_records_over_from_the_previous_cycle() {
    let (mut state, t) = int_model();
    add_ints(&state, &t, &[5, 6, 7]);
    let (first, _, _) = cycle(&mut state);
    state.add_all_objects_from_previous_cycle().unwrap();
    state.remove_ordinal_from_this_cycle("T", 1).unwrap();
    state.remove_ordinal_from_this_cycle("T", 99).unwrap(); // holds nothing
    add_ints(&state, &t, &[8]);
    let read = snapshot(&mut state);
    assert_eq!(logical(&read)["T"], ["(5)", "(7)", "(8)"]);
    state.prepare_for_next_cycle();
    state.add_ordinal_from_previous_cycle("T", 2).unwrap();
    state.add_ordinal_from_previous_cycle("T", 1).unwrap(); // held nothing
    assert_eq!(state.populated_count("T"), Some(1));
    assert!(matches!(
        state.add_ordinal_from_previous_cycle("Nope", 0),
        Err(Error::UnknownType { .. })
    ));
    let _ = first;
}

#[test]
fn collections() {
    let mut state = state_with(
        "String { string value; }
         Keyed @PrimaryKey(id) { int id; String name; }
         ListOfString List<String>;
         SetOfString Set<String>;
         SetOfKeyed Set<Keyed> @HashKey(id);
         SetOfKeyedByName Set<Keyed> @HashKey(name);
         MapOfStringToKeyed Map<String, Keyed>;
         MapOfKeyedToString Map<Keyed, String> @HashKey(id, name.value);",
    );
    let string = state.object_type("String").unwrap();
    let keyed = state.object_type("Keyed").unwrap();
    let lists = state.list_type("ListOfString").unwrap();
    let sets = state.set_type("SetOfString").unwrap();
    let keyed_sets = state.set_type("SetOfKeyed").unwrap();
    let by_name = state.set_type("SetOfKeyedByName").unwrap();
    let maps = state.map_type("MapOfStringToKeyed").unwrap();
    let keyed_maps = state.map_type("MapOfKeyedToString").unwrap();
    let mut w = state.writer();
    let (mut strs, mut keys) = (Vec::new(), Vec::new());
    for (i, v) in ["a", "b", "c", "d", "e"].iter().enumerate() {
        let s = w.object(&string).set_str(0, v).add().unwrap();
        strs.push(s);
        keys.push(
            w.object(&keyed)
                .set_int(0, i as i32 * 7)
                .set_ref(1, s)
                .add()
                .unwrap(),
        );
    }
    let list = w.add_list(&lists, &[strs[2], strs[0], strs[2]]).unwrap();
    let empty_list = w.add_list(&lists, &[]).unwrap();
    let set = w.add_set(&sets, &[strs[3], strs[1]]).unwrap();
    assert_eq!(
        w.add_set(&sets, &[strs[1], strs[3]]).unwrap(),
        set,
        "order matters not"
    );
    let keyed_set = w.add_set(&keyed_sets, &keys).unwrap();
    let name_set = w.add_set(&by_name, &keys[1..]).unwrap();
    let m1 = w
        .add_map(&maps, &[(strs[0], keys[4]), (strs[1], keys[3])])
        .unwrap();
    let m2 = w
        .add_map(&keyed_maps, &[(keys[0], strs[4]), (keys[2], strs[0])])
        .unwrap();
    assert!(matches!(
        w.add_list(&lists, &[1 << 29]),
        Err(Error::OrdinalOutOfRange { ordinal, .. }) if ordinal == 1 << 29
    ));
    drop(w);
    let read = snapshot(&mut state);
    let l = read.list_type("ListOfString").unwrap();
    assert_eq!(
        l.record(list).unwrap().iter().collect::<Vec<_>>(),
        [strs[2], strs[0], strs[2]]
    );
    assert!(l.record(empty_list).unwrap().is_empty());
    let mut got: Vec<u32> = read
        .set_type("SetOfString")
        .unwrap()
        .record(set)
        .unwrap()
        .iter()
        .collect();
    got.sort_unstable();
    assert_eq!(got, [strs[1], strs[3]]);
    // Hashed sets and maps are found by their keys: the buckets are where
    // the read side (built to Java's rules) looks.
    let ks = read
        .set_type("SetOfKeyed")
        .unwrap()
        .record(keyed_set)
        .unwrap();
    for (i, &k) in keys.iter().enumerate() {
        assert_eq!(ks.find(i as i32 * 7), Some(k));
    }
    let ns = read
        .set_type("SetOfKeyedByName")
        .unwrap()
        .record(name_set)
        .unwrap();
    assert_eq!(ns.find("c"), Some(keys[2]));
    assert_eq!(ns.find("a"), None);
    let mr = read
        .map_type("MapOfStringToKeyed")
        .unwrap()
        .record(m1)
        .unwrap();
    assert_eq!(mr.get(strs[1]), Some(keys[3]));
    let km = read
        .map_type("MapOfKeyedToString")
        .unwrap()
        .record(m2)
        .unwrap();
    assert_eq!(km.find((14, "c")), Some((keys[2], strs[0])));
    assert_eq!(km.find((0, "a")), Some((keys[0], strs[4])));
}

/// A set given an ordinal twice stores it twice, as Java's set record does.
#[test]
fn a_set_keeps_repeated_elements_as_java_does() {
    let mut state = state_with("S Set<T>; T { int v; }");
    let (sets, t) = (
        state.set_type("S").unwrap(),
        state.object_type("T").unwrap(),
    );
    let mut w = state.writer();
    let a = w.object(&t).set_int(0, 1).add().unwrap();
    let twice = w.add_set(&sets, &[a, a]).unwrap();
    let once = w.add_set(&sets, &[a]).unwrap();
    assert_ne!(twice, once);
    drop(w);
    let read = snapshot(&mut state);
    assert_eq!(read.set_type("S").unwrap().record(twice).unwrap().len(), 2);
}

#[test]
fn sharding() {
    let mut state = WriteState::new();
    state.set_target_max_type_shard_size(1024);
    assert_eq!(state.target_max_type_shard_size(), Some(1024));
    let pinned = schema::Schema::parse("P { int v; }").unwrap();
    state.add_type_with_shards(pinned.clone(), 4).unwrap();
    assert!(matches!(
        state.add_type_with_shards(pinned.clone(), 3),
        Err(Error::ShardCount {
            shards: 3,
            registered: None,
            ..
        })
    ));
    assert!(matches!(
        state.add_type_with_shards(pinned.clone(), 8),
        Err(Error::ShardCount {
            shards: 8,
            registered: Some(4),
            ..
        })
    ));
    state.add_type(pinned).unwrap(); // the same schema again: nothing
    state
        .add_type(schema::Schema::parse("T { long v; string s; }").unwrap())
        .unwrap();
    assert_eq!(state.shard_count("T"), None, "chosen when first written");
    let (t, p) = (
        state.object_type("T").unwrap(),
        state.object_type("P").unwrap(),
    );
    {
        let mut w = state.writer();
        for i in 0..2000 {
            let o = w
                .object(&t)
                .set_long(0, i)
                .set_str(1, "some text to make the records bigger")
                .add()
                .unwrap();
            assert_eq!(o, i as u32);
            if i < 10 {
                w.object(&p).set_int(0, i as i32).add().unwrap();
            }
        }
    }
    let (read, _, _) = cycle(&mut state);
    let ts = read.object_type("T").unwrap();
    assert!(ts.shard_count() >= 2);
    assert_eq!(state.shard_count("T"), Some(ts.shard_count()));
    assert_eq!(read.object_type("P").unwrap().shard_count(), 4);
    for o in ts.populated_ordinals().iter() {
        assert_eq!(ts.read_long(o, 0), Some(i64::from(o)));
    }
    // The shard count stays across cycles.
    {
        let mut w = state.writer();
        for i in 0..1500 {
            w.object(&t)
                .set_long(0, i * 2)
                .set_str(1, "some text to make the records bigger")
                .add()
                .unwrap();
        }
    }
    let read2 = snapshot(&mut state);
    assert_eq!(
        read2.object_type("T").unwrap().shard_count(),
        ts.shard_count()
    );
}

/// Resharding moves a type's shard count at most one step per cycle
/// towards what its size calls for, names the change in a header tag, and
/// writes the reverse delta with the old count.
#[test]
fn type_resharding() {
    let mut state = WriteState::new();
    state.set_target_max_type_shard_size(256);
    state.set_type_resharding(true);
    assert!(state.type_resharding());
    for s in schema::parse_all("T { long v; string s; } L List<T>; S Set<T>; M Map<T, T>;").unwrap()
    {
        state.add_type(s).unwrap();
    }
    let handles = (
        state.object_type("T").unwrap(),
        state.list_type("L").unwrap(),
        state.set_type("S").unwrap(),
        state.map_type("M").unwrap(),
    );
    let populate = |state: &WriteState, n: i64| {
        let (t, l, s, m) = &handles;
        let mut w = state.writer();
        for i in 0..n {
            let o = w
                .object(t)
                .set_long(0, i)
                .set_str(1, "a string to give the records some size")
                .add()
                .unwrap();
            w.add_list(l, &[o, o / 2]).unwrap();
            w.add_set(s, &[o, o / 2]).unwrap();
            w.add_map(m, &[(o, o / 2)]).unwrap();
        }
    };
    let counts = |read: &ReadState| -> BTreeMap<String, u32> {
        read.types()
            .iter()
            .map(|t| (t.name().to_owned(), t.shard_count()))
            .collect()
    };
    populate(&state, 10);
    let (first, _, _) = cycle(&mut state);
    assert!(
        !first
            .header_tags()
            .contains_key(state::TAG_TYPE_RESHARDING_INVOKED)
    );
    let mut previous = counts(&first);
    let (mut grew, mut shrank) = (false, false);
    for n in [80, 640, 640, 640, 640, 10, 10, 10, 10, 10] {
        state.remove_header_tag(state::TAG_TYPE_RESHARDING_INVOKED); // as a producer does
        populate(&state, n);
        let (next, _, _) = cycle(&mut state);
        let now = counts(&next);
        let tag = next
            .header_tags()
            .get(state::TAG_TYPE_RESHARDING_INVOKED)
            .cloned()
            .unwrap_or_default();
        let mut changed = 0;
        for (name, &was) in &previous {
            let is = now[name];
            assert!(
                is == was || is == 2 * was || is == was / 2,
                "{name}: {was} -> {is}"
            );
            grew |= is > was;
            shrank |= is < was;
            if is != was {
                changed += 1;
                assert!(
                    tag.contains(&format!("{name}:({was},{is})")),
                    "tag {tag:?} lacks {name}"
                );
            }
        }
        assert_eq!(changed == 0, tag.is_empty(), "tag {tag:?}");
        previous = now;
    }
    assert!(grew && shrank);
}

/// After a cycle that reshards, the next cycle counts as changed even when
/// no record changed (Java's
/// `testChangingNumShardsWithoutChangesInPopulatedOrdinals`).
#[test]
fn a_reshard_alone_is_a_change() {
    let mut state = WriteState::new();
    state.set_target_max_type_shard_size(256);
    state.set_type_resharding(true);
    state
        .add_type(schema::Schema::parse("T { long v; string s; }").unwrap())
        .unwrap();
    let t = state.object_type("T").unwrap();
    let populate = |state: &WriteState, n: i64| {
        let mut w = state.writer();
        for i in 0..n {
            w.object(&t)
                .set_long(0, i)
                .set_str(1, "a string to give the records some size")
                .add()
                .unwrap();
        }
    };
    populate(&state, 20);
    let _ = cycle(&mut state);
    populate(&state, 400);
    let (before, _, _) = cycle(&mut state);
    populate(&state, 400);
    assert!(
        state.has_changed_since_last_cycle(),
        "a cycle after a reshard reports no change"
    );
    let (after, delta, _) = cycle(&mut state);
    assert_eq!(
        after.object_type("T").unwrap().shard_count(),
        2 * before.object_type("T").unwrap().shard_count()
    );
    let header = BlobHeader::read_from(&delta[..]).unwrap();
    assert_eq!(
        header.schemas.len(),
        1,
        "the resharded type is in the delta"
    );
}

/// Restoring keeps every record at its ordinal, holes included; new records
/// fill the holes first: in the first cycle after the restore largest first
/// (a reset included), as Java's `FreeOrdinalTracker` hands them out after a
/// restore (refilled in ascending order, not sorted), smallest first in
/// later cycles.
#[test]
fn restore_from_a_state_with_holes() {
    let (mut state, t) = int_model();
    add_ints(&state, &t, &[0, 1, 2, 3, 4, 5]);
    let _ = cycle(&mut state);
    add_ints(&state, &t, &[1, 4]);
    let (read, _, _) = cycle(&mut state); // ordinals 1 and 4; holes at 0, 2, 3

    let mut restored = WriteState::restored_from(&read).unwrap();
    let t = restored.object_type("T").unwrap();
    assert_eq!(add_ints(&restored, &t, &[4, 1]), [4, 1]);
    assert_eq!(add_ints(&restored, &t, &[100, 101]), [3, 2]);
    restored.reset_to_last_prepare_for_next_cycle();
    assert_eq!(add_ints(&restored, &t, &[4, 1, 100, 101]), [4, 1, 3, 2]);
    let header = {
        let mut delta = Vec::new();
        let _ = snapshot(&mut restored);
        restored.write_delta(&mut delta).unwrap();
        BlobHeader::read_from(&delta[..]).unwrap()
    };
    // The delta continues the restored state's chain.
    assert_eq!(header.origin_randomized_tag, read.randomized_tag());
    assert!(matches!(
        restored.restore_from(&read),
        Err(Error::PriorState { .. })
    ));
    // Later cycles fill holes smallest first.
    restored.prepare_for_next_cycle();
    add_ints(&restored, &t, &[4]);
    let _ = cycle(&mut restored); // ordinal 4; holes at 0 to 3
    assert_eq!(add_ints(&restored, &t, &[4, 7, 8]), [4, 0, 1]);
}

/// A field that keeps its name and changes its type cannot be carried over
/// by a restore. Java refuses it (`HollowObjectSchema.findCommonSchema`
/// throws `IncompatibleSchemaException` from
/// `HollowTypeWriteState.restoreFrom`), and so does Go.
#[test]
fn restore_refuses_a_field_of_another_type() {
    let mut source =
        state_with("String { string value; } Name { string value; } T { int v; String r; }");
    let (s, t) = (
        source.object_type("String").unwrap(),
        source.object_type("T").unwrap(),
    );
    {
        let mut w = source.writer();
        let r = w.object(&s).set_str(0, "a").add().unwrap();
        w.object(&t).set_int(0, 7).set_ref(1, r).add().unwrap();
    }
    let read = snapshot(&mut source);
    for (model, want) in [
        (
            "String { string value; } Name { string value; } T { long v; String r; }",
            "T.v is long in the write state and int in the read state",
        ),
        (
            "String { string value; } Name { string value; } T { int v; Name r; }",
            "T.r is Name in the write state and String in the read state",
        ),
    ] {
        let mut state = state_with(model);
        let err = state
            .restore_from(&read)
            .expect_err("a field of another type is refused");
        assert!(matches!(err, Error::PriorState { .. }), "{err}");
        assert!(err.to_string().contains(want), "{err}");
    }
    // A field the read state lacks, and one only it has, are compatible.
    let mut grown =
        state_with("String { string value; } Name { string value; } T { int v; long added; }");
    grown.restore_from(&read).unwrap();
}

/// A shard count the write state already holds, pinned or chosen when the
/// type was first written, must equal the read state's: a state that chose
/// one shard for a type empty at its first write, restored from a state of
/// four, would write its next delta with one shard and no resharding tag.
/// Java (`HollowWriteStateEngine.restoreFrom`) and Go refuse it, with
/// resharding allowed or not.
#[test]
fn restore_refuses_a_chosen_shard_count_that_differs() {
    let source = WriteState::new();
    source
        .add_type_with_shards(schema::Schema::parse("T { int v; }").unwrap(), 4)
        .unwrap();
    let mut source = source;
    let t = source.object_type("T").unwrap();
    add_ints(&source, &t, &[1, 2, 3, 4, 5]);
    let read = snapshot(&mut source);
    assert_eq!(read.object_type("T").unwrap().shard_count(), 4);
    for resharding in [false, true] {
        let mut state = state_with("T { int v; }");
        state.set_type_resharding(resharding);
        let _ = cycle(&mut state);
        assert_eq!(state.shard_count("T"), Some(1), "chosen at the first write");
        match state.restore_from(&read) {
            Err(err) => assert!(
                matches!(
                    err,
                    Error::ShardCount {
                        shards: 4,
                        registered: Some(1),
                        ..
                    }
                ),
                "{err}"
            ),
            Ok(()) => {
                let t = state.object_type("T").unwrap();
                add_ints(&state, &t, &[1, 2, 3, 4, 5, 6]);
                let _ = snapshot(&mut state);
                let mut delta = Vec::new();
                state.write_delta(&mut delta).unwrap();
                let applied = read.apply_delta(&delta[..]);
                panic!(
                    "restored with {:?} shards; the delta applies as {:?}",
                    state.shard_count("T"),
                    applied.map(|s| s.object_type("T").unwrap().shard_count())
                );
            }
        }
    }
    // A count not chosen yet is taken from the read state.
    let mut state = state_with("T { int v; }");
    state.restore_from(&read).unwrap();
    assert_eq!(state.shard_count("T"), Some(4));
}

/// Restoring under another data model copies fields by name; fields the
/// read state lacks are null, and fields only it has are dropped. Floats
/// and doubles are copied as bits; a duplicate record is restored under its
/// ordinal. (A field of another type is refused:
/// `restore_refuses_a_field_of_another_type`.)
#[test]
fn restore_into_another_data_model() {
    let mut old = state_with("T { int a; float f; double d; string s; long gone; }");
    let t = old.object_type("T").unwrap();
    {
        let mut w = old.writer();
        w.object(&t)
            .set_int(0, 1)
            .set_float(1, f32::NAN)
            .set_double(2, -0.0)
            .set_str(3, "x")
            .set_long(4, 9)
            .add()
            .unwrap();
        w.object(&t).set_int(0, 2).add().unwrap();
    }
    let read = snapshot(&mut old);
    let mut new = state_with("T { int a; float f; double d; int added; }");
    new.restore_from(&read).unwrap();
    let t2 = new.object_type("T").unwrap();
    {
        let mut w = new.writer();
        // The record restored at 0, rebuilt in the new model, is found.
        let o = w
            .object(&t2)
            .set_int(0, 1)
            .set_float(1, f32::NAN)
            .set_double(2, -0.0)
            .add()
            .unwrap();
        assert_eq!(o, 0);
        assert_eq!(w.object(&t2).set_int(0, 3).add().unwrap(), 2);
    }
    let after = snapshot(&mut new);
    let o = after.object_type("T").unwrap();
    assert_eq!(
        o.read_double(0, 2).map(f64::to_bits),
        Some((-0.0f64).to_bits())
    );
    assert!(o.is_null(0, 3), "a field the read state lacks is null");
}

/// A state read with a filter that left out a type or a field cannot be
/// restored from: the type's records, or the field's values, would be
/// missing from the previous state, and the next delta would add records on
/// top of live ones (or rewrite every record) for unfiltered consumers. A
/// filter that leaves out nothing the blob holds is no obstacle.
#[test]
fn restore_refuses_a_filtered_state() {
    use crate::read::{ReadOptions, TypeFilter};
    let model = "M { int a; string s; N n; } N { int b; }";
    let mut old = state_with(model);
    let (m, n) = (old.object_type("M").unwrap(), old.object_type("N").unwrap());
    {
        let mut w = old.writer();
        let r = w.object(&n).set_int(0, 7).add().unwrap();
        w.object(&m)
            .set_int(0, 1)
            .set_str(1, "x")
            .set_ref(2, r)
            .add()
            .unwrap();
    }
    let blob = snapshot_bytes(&mut old);
    let read = |filter: TypeFilter| {
        ReadOptions::new()
            .filter(filter)
            .read_snapshot(&blob[..])
            .unwrap()
    };
    for (what, filter) in [
        ("a type", TypeFilter::new().exclude("N")),
        (
            "a field",
            TypeFilter::new()
                .exclude("M")
                .include_field("M", "a")
                .include_field("M", "n"),
        ),
    ] {
        let filtered = read(filter);
        let err = WriteState::restored_from(&filtered).unwrap_err();
        assert!(matches!(err, Error::FilteredState), "{what}: {err}");
        let mut fresh = state_with(model);
        let err = fresh.restore_from(&filtered).unwrap_err();
        assert!(matches!(err, Error::FilteredState), "{what}: {err}");
        assert!(err.to_string().contains("filter"), "{err}");
        // Nothing was restored.
        assert_eq!(
            snapshot(&mut fresh)
                .object_type("M")
                .unwrap()
                .populated_ordinals()
                .len(),
            0
        );
    }
    // Leaving out what the blob does not hold filters nothing.
    let unfiltered = read(
        TypeFilter::new()
            .exclude("Absent")
            .exclude_field("M", "absent"),
    );
    WriteState::restored_from(&unfiltered).unwrap();
    // A state derived by a delta is as filtered as its snapshot.
    old.prepare_for_next_cycle();
    {
        let mut w = old.writer();
        w.object(&m).set_int(0, 2).add().unwrap();
    }
    let _ = snapshot(&mut old);
    let mut delta = Vec::new();
    old.write_delta(&mut delta).unwrap();
    let next = read(TypeFilter::new().exclude("N"))
        .apply_delta(&delta[..])
        .unwrap();
    assert!(matches!(
        WriteState::restored_from(&next),
        Err(Error::FilteredState)
    ));
    WriteState::restored_from(&unfiltered.apply_delta(&delta[..]).unwrap()).unwrap();
}

#[test]
fn restore_refuses_delta_that_skipped_new_type() {
    let mut old = state_with("Movie { int id; }");
    let state = snapshot(&mut old);
    let mut grown = state_with("Movie { int id; } Actor { int id; }");
    grown.restore_from(&state).unwrap();
    let actor = grown.object_type("Actor").unwrap();
    add_ints(&grown, &actor, &[42]);
    let full = snapshot(&mut grown);
    let mut delta = Vec::new();
    grown.write_delta(&mut delta).unwrap();
    let partial = state.apply_delta(&delta[..]).unwrap();
    assert!(matches!(
        WriteState::restored_from(&partial),
        Err(Error::FilteredState)
    ));
    assert!(!state.is_filtered());
    WriteState::restored_from(&full).unwrap();
}

/// After a restore under a data model whose object type gained a field, a
/// record added again with the new field set keeps the ordinal of the
/// restored record it equals in the fields both schemas have (Java's
/// `HollowTypeWriteState.reuseOrdinalFromRestoredState`): the first delta
/// holds only the records that changed in those fields, and the records
/// referring to the kept ones do not change. Before, every record of the
/// type was removed and added again under a new ordinal, and so was every
/// record referring to one.
#[test]
fn restore_under_a_grown_model_keeps_ordinals() {
    let mut old = state_with("T { int id; string s; } R { T t; }");
    let (t, r) = (old.object_type("T").unwrap(), old.object_type("R").unwrap());
    {
        let mut w = old.writer();
        for (id, s) in [(1, "a"), (2, "b"), (3, "c")] {
            let o = w.object(&t).set_int(0, id).set_str(1, s).add().unwrap();
            w.object(&r).set_ref(0, o).add().unwrap();
        }
    }
    let read = snapshot(&mut old);
    let mut new = state_with("T { int id; string s; boolean flag; } R { T t; }");
    new.restore_from(&read).unwrap();
    let (t, r) = (new.object_type("T").unwrap(), new.object_type("R").unwrap());
    let add = |w: &mut Writer<'_>, id: i32, s: &str, flag: Option<bool>| {
        let mut b = w.object(&t);
        b.set_int(0, id).set_str(1, s);
        if let Some(flag) = flag {
            b.set_bool(2, flag);
        }
        let o = b.add().unwrap();
        (o, w.object(&r).set_ref(0, o).add().unwrap())
    };
    {
        let mut w = new.writer();
        // Unchanged in the common fields, with the new field set: kept.
        assert_eq!(add(&mut w, 1, "a", Some(true)), (0, 0));
        // The same, twice: the second cannot take the ordinal again.
        assert_eq!(add(&mut w, 2, "b", Some(true)), (1, 1));
        assert_eq!(add(&mut w, 2, "b", Some(false)).0, 3);
        // Changed in a common field, and new.
        assert_eq!(add(&mut w, 3, "c2", None).0, 4);
        assert_eq!(add(&mut w, 4, "d", Some(true)).0, 5);
    }
    let after = snapshot(&mut new);
    let mut delta = Vec::new();
    new.write_delta(&mut delta).unwrap();
    let applied = read.apply_delta(&delta[..]).unwrap();
    assert!(matches!(
        WriteState::restored_from(&applied),
        Err(Error::FilteredState)
    ));
    let ordinals = |s: &ReadState, name: &str| -> Vec<u32> {
        s.type_state(name)
            .unwrap()
            .populated_ordinals()
            .iter()
            .collect()
    };
    let changes = |name: &str| {
        let (before, now) = (ordinals(&read, name), ordinals(&applied, name));
        let removed: Vec<u32> = before
            .iter()
            .copied()
            .filter(|o| !now.contains(o))
            .collect();
        let added: Vec<u32> = now
            .iter()
            .copied()
            .filter(|o| !before.contains(o))
            .collect();
        (removed, added)
    };
    assert_eq!(changes("T"), (vec![2], vec![3, 4, 5]));
    assert_eq!(changes("R"), (vec![2], vec![3, 4, 5]));
    assert_eq!(ordinals(&after, "T"), ordinals(&applied, "T"));
    // The state the delta leads to holds the snapshot's records in the
    // fields it has (it keeps its own schema, without the new field).
    assert_eq!(
        applied.checksum_with_common_schemas(&after),
        after.checksum_with_common_schemas(&applied)
    );
    let flags = after.object_type("T").unwrap();
    assert_eq!(
        flags.read_bool(0, 2),
        Some(true),
        "the snapshot has the new field"
    );
}

/// A reset after records took over restored ordinals puts the restored
/// records back: the next attempt sees the state as restored. Adds from
/// many threads at once take every restored ordinal once.
#[test]
fn restore_under_a_grown_model_resets_and_runs_concurrently() {
    let mut old = state_with("T { int id; }");
    let t = old.object_type("T").unwrap();
    add_ints(&old, &t, &(0..200).collect::<Vec<_>>());
    let read = snapshot(&mut old);
    let mut new = state_with("T { int id; int added; }");
    new.restore_from(&read).unwrap();
    let t = new.object_type("T").unwrap();
    let add = |state: &WriteState, id: i32, added: Option<i32>| {
        let mut w = state.writer();
        let mut b = w.object(&t);
        b.set_int(0, id);
        if let Some(v) = added {
            b.set_int(1, v);
        }
        b.add().unwrap()
    };
    assert_eq!(add(&new, 5, Some(1)), 5);
    new.reset_to_last_prepare_for_next_cycle();
    // The restored record is back under its ordinal, and found as such.
    assert_eq!(add(&new, 5, None), 5);
    assert_eq!(add(&new, 5, Some(2)), 200, "ordinal 5 is taken");
    new.reset_to_last_prepare_for_next_cycle();
    // Every thread adds every id with the new field set: each id keeps its
    // ordinal, whichever thread got there first.
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for id in 0..200 {
                    assert_eq!(add(&new, id, Some(7)), id as u32);
                }
            });
        }
    });
    let after = snapshot(&mut new);
    let t = after.object_type("T").unwrap();
    assert_eq!(t.populated_ordinals().len(), 200);
    assert!((0..200).all(|o| t.read_int(o, 0) == Some(o as i32) && t.read_int(o, 1) == Some(7)));
    let mut delta = Vec::new();
    new.write_delta(&mut delta).unwrap();
    let applied = read.apply_delta(&delta[..]).unwrap();
    assert_eq!(
        logical(&applied),
        logical(&read),
        "nothing changed in the common fields"
    );
    // The next cycle holds the records under their ordinals.
    new.prepare_for_next_cycle();
    assert_eq!(add(&new, 3, Some(7)), 3);
    assert_eq!(add(&new, 4, None), 200);
}

#[test]
fn header_tags_in_blobs() {
    let (mut state, t) = int_model();
    state.set_header_tag("a", "1");
    state.set_header_tag("b", "2");
    add_ints(&state, &t, &[1]);
    let (first, _, _) = cycle(&mut state);
    assert_eq!(first.header_tags().get("a").map(String::as_str), Some("1"));
    state.set_header_tag("a", "changed");
    assert_eq!(state.remove_header_tag("b").as_deref(), Some("2"));
    add_ints(&state, &t, &[2]);
    let (_, delta, reverse) = cycle(&mut state);
    let d = BlobHeader::read_from(&delta[..]).unwrap();
    assert_eq!(d.tags.get("a").map(String::as_str), Some("changed"));
    assert!(!d.tags.contains_key("b"));
    let r = BlobHeader::read_from(&reverse[..]).unwrap();
    assert_eq!(
        r.tags.get("b").map(String::as_str),
        Some("2"),
        "the reverse delta carries the previous state's tags"
    );
    assert_eq!(
        (r.origin_randomized_tag, r.destination_randomized_tag),
        (d.destination_randomized_tag, d.origin_randomized_tag)
    );
    // A header blob is the header and the type count.
    add_ints(&state, &t, &[2]);
    let mut header = Vec::new();
    state.write_header(&mut header).unwrap();
    let h = BlobHeader::read_from(&header[..]).unwrap();
    let mut encoded = Vec::new();
    h.write_to(&mut encoded).unwrap();
    assert_eq!(h.schemas.len(), 1);
    assert_eq!(&header[encoded.len()..], [1]);
}

/// Randomized tags: a delta leads from the previous state's tag to the next
/// one's, which differs from it in its high 32 bits, which are never all
/// zeros or all ones (Java's `mintNewRandomizedStateTag`).
#[test]
fn randomized_tags_chain() {
    let (mut state, t) = int_model();
    let mut previous = -1i64;
    for v in 0..20 {
        add_ints(&state, &t, &[v]);
        let (read, delta, _) = cycle(&mut state);
        let h = BlobHeader::read_from(&delta[..]).unwrap();
        assert_eq!(h.origin_randomized_tag, previous);
        assert_eq!(h.destination_randomized_tag, read.randomized_tag());
        let high = h.destination_randomized_tag >> 32;
        assert!(high != 0 && high != -1 && high != previous >> 32);
        previous = h.destination_randomized_tag;
    }
}

#[test]
fn errors_name_what_is_wrong() {
    let state = state_with("T { int v; string s; } L List<T>;");
    let other = schema::Schema::parse("T { int w; }").unwrap();
    assert!(matches!(
        state.add_type(other),
        Err(Error::SchemaConflict { .. })
    ));
    assert!(matches!(
        state.object_type("Nope"),
        Err(Error::UnknownType { .. })
    ));
    assert!(matches!(
        state.object_type("L"),
        Err(Error::WrongKind {
            expected: schema::SchemaKind::Object,
            found: schema::SchemaKind::List,
            ..
        })
    ));
    let t = state.object_type("T").unwrap();
    let mut w = state.writer();
    assert!(matches!(
        w.object(&t).set_int(5, 1).add(),
        Err(Error::NoSuchField { position: 5, .. })
    ));
    let err = w
        .object(&t)
        .set_str(0, "x")
        .set_int(1, 2)
        .add()
        .unwrap_err();
    assert!(
        matches!(&err, Error::WrongFieldType { given: "string", field, .. } if field == "v"),
        "{err}"
    );
    // The first error wins, and the record is cleared after it.
    let mut rec = w.object(&t);
    assert!(rec.set_int(9, 1).set_str(0, "x").add().is_err());
    assert_eq!(rec.set_int(0, 1).add().unwrap(), 0);
    let other_state = state_with("T { int v; string s; }");
    let foreign = other_state.object_type("T").unwrap();
    assert!(matches!(
        w.object(&foreign).add(),
        Err(Error::ForeignHandle)
    ));
    let l = other_state.list_type("L");
    assert!(l.is_err());
    // A full type refuses new records and stores nothing.
    drop(w);
    state
        .type_state("T")
        .unwrap()
        .map
        .set_next_ordinal(ordinal_map::MAX_ORDINAL + 1);
    let mut w = state.writer();
    assert!(matches!(
        w.object(&t).set_int(0, 2).add(),
        Err(Error::TooManyRecords { .. })
    ));
    assert_eq!(
        w.object(&t).set_int(0, 1).add().unwrap(),
        0,
        "an existing record is still added"
    );
    assert_eq!(state.populated_count("T"), Some(1));
}

#[test]
fn a_reference_to_an_unregistered_type_fails_the_write_and_changes_nothing() {
    let mut state = state_with("T { U u; }");
    assert!(
        matches!(state.write_snapshot(Vec::new()), Err(Error::UnknownType { type_name }) if type_name == "U")
    );
    // Still accepting records: the write changed nothing.
    let t = state.object_type("T").unwrap();
    state.writer().object(&t).add().unwrap();
    state
        .add_type(schema::Schema::parse("U { int x; }").unwrap())
        .unwrap();
    let _ = snapshot(&mut state);
}

#[test]
fn an_invalid_hash_key_fails_the_write() {
    let mut state = state_with("S Set<T> @HashKey(nope); T { int v; }");
    assert!(matches!(
        state.write_snapshot(Vec::new()),
        Err(Error::InvalidHashKey { .. })
    ));
}

/// A hash key whose expansion never ends fails the write, where it looped
/// (a type that refers to itself, allocating without bound) or overflowed
/// the stack (two single-field primary keys that name each other).
#[test]
fn a_hash_key_that_expands_forever_fails_the_write() {
    for model in [
        "A { A next; } S Set<A> @HashKey(next);",
        "A @PrimaryKey(b) { B b; int x; } B @PrimaryKey(a) { A a; int y; } S Set<A> @HashKey(b);",
    ] {
        let mut state = state_with(model);
        let (a, s) = (
            state.object_type("A").unwrap(),
            state.set_type("S").unwrap(),
        );
        let mut w = state.writer();
        let element = w.object(&a).add().unwrap();
        w.add_set(&s, &[element]).unwrap();
        assert!(
            matches!(
                state.write_snapshot(Vec::new()),
                Err(Error::InvalidHashKey { reason, .. }) if reason.contains("never ends")
            ),
            "{model}"
        );
        // Mutations bind primary keys by the same rules.
        let changes = state.mutations();
        assert!(matches!(
            changes.delete_key("A", 1i32),
            Err(Error::KeyMismatch { .. } | Error::NoPrimaryKey { .. })
        ));
    }
}

/// A primary key that ends at a reference (a trailing `!`) cannot key a
/// record to add or delete: the record's reference is a position in the
/// mutation, the previous state's an ordinal, so keys matched the wrong
/// records or none (`add_or_modify` added duplicates, `delete` removed
/// nothing or the wrong record). Java throws
/// ("Cannot extract POJO primary key from a REFERENCE mapped field type").
/// A key given as values to `delete_key` names the referenced ordinal, as
/// the previous state stores it, and does match.
#[test]
fn mutations_refuse_a_record_keyed_by_a_reference() {
    use crate::schema::{Field, FieldType, ObjectSchema};
    let state = WriteState::new();
    let m_fields = vec![
        Field::new("n", FieldType::Reference("N".into())),
        Field::new("s", FieldType::String),
    ];
    state
        .add_type(ObjectSchema::new("M", m_fields, &["n!"]).unwrap().into())
        .unwrap();
    state
        .add_type(
            ObjectSchema::new("N", vec![Field::new("v", FieldType::Int)], &[])
                .unwrap()
                .into(),
        )
        .unwrap();
    let mut state = state;
    let (m, n) = (
        state.object_type("M").unwrap(),
        state.object_type("N").unwrap(),
    );
    {
        let mut w = state.writer();
        for (v, s) in [(1, "a"), (2, "b")] {
            let r = w.object(&n).set_int(0, v).add().unwrap();
            w.object(&m).set_ref(0, r).set_str(1, s).add().unwrap();
        }
    }
    let prior = snapshot(&mut state);
    state.prepare_for_next_cycle();
    let changes = state.mutations();
    let replace = changes.add_or_modify_with(|w| {
        let r = w.object(&n).set_int(0, 1).add()?;
        w.object(&m).set_ref(0, r).set_str(1, "a2").add()
    });
    let absent = changes.add_if_absent_with(|w| {
        let r = w.object(&n).set_int(0, 2).add()?;
        w.object(&m).set_ref(0, r).set_str(1, "b2").add()
    });
    match (replace, absent) {
        (Err(e1), Err(e2)) => {
            for e in [e1, e2] {
                assert!(
                    matches!(&e, Error::KeyMismatch { reason, .. } if reason.contains("ends at a reference")),
                    "{e}"
                );
            }
        }
        results => {
            // Before the fix: both changes keyed by the position 0 of N in
            // their mutation, which the previous state reads as the ordinal
            // of N(1): "a" was replaced by "a2", and "b2" was found absent
            // as "a", while "b" was never matched.
            state.apply_mutations(changes, Some(&prior)).unwrap();
            let after = snapshot(&mut state);
            let records = &logical(&after)["M"];
            panic!("{results:?} were accepted, and the state holds {records:?}");
        }
    }
    // By value, the key is the referenced ordinal: N(1) is at 0.
    let changes = state.mutations();
    changes.delete_key("M", &[KeyValue::Ref(0)][..]).unwrap();
    state.apply_mutations(changes, Some(&prior)).unwrap();
    let after = snapshot(&mut state);
    assert_eq!(logical(&after)["M"], ["((2),\"b\")"]);

    // Without `!`, a path that would end at a reference (to an object type
    // of two fields, or to a collection) does not expand: the key is
    // refused, for keys given as values too. `!` is the only way to end at
    // a reference.
    for model in [
        "M @PrimaryKey(n) { N n; } N { int v; int w; }",
        "M @PrimaryKey(n) { L n; } L List<N>; N { int v; }",
    ] {
        let state = state_with(model);
        let changes = state.mutations();
        let e = changes.delete_key("M", 0i32).unwrap_err();
        assert!(
            matches!(&e, Error::KeyMismatch { reason, .. } if reason.contains("cannot be expanded")),
            "{model}: {e}"
        );
    }
}

/// The blobs of one state are the same bytes whatever the number of threads
/// that encode them.
#[test]
fn blobs_do_not_depend_on_the_thread_count() {
    let mut rng = Rng::new(11);
    let model = random::Model::generate(&mut rng, 8);
    let mut state = model.state();
    state.set_target_max_type_shard_size(512);
    for c in 0..3 {
        model.populate(&state, &mut rng, 300, 1);
        let mut per_threads = Vec::new();
        for threads in [1, 2, 4, 7] {
            state.set_write_threads(threads);
            let mut b = (Vec::new(), Vec::new(), Vec::new());
            state.write_snapshot(&mut b.0).unwrap();
            state.write_delta(&mut b.1).unwrap();
            state.write_reverse_delta(&mut b.2).unwrap();
            per_threads.push(b);
        }
        for b in &per_threads[1..] {
            assert!(
                b == &per_threads[0],
                "cycle {c}: blobs differ by thread count"
            );
        }
        state.prepare_for_next_cycle();
    }
}

/// The same adds in the same order give the same bytes; in another order or
/// from several threads, the same data.
#[test]
fn blobs_depend_on_the_records_not_the_order() {
    let mut rng = Rng::new(5);
    let model = random::Model::generate(&mut rng, 10);
    let records = model.records(&mut Rng::new(6), 400);
    let mut a = model.state();
    let mut b = model.state();
    model.add_all(&a, &records, 1);
    model.add_all(&b, &records, 1);
    assert_eq!(
        without_tags(snapshot_bytes(&mut a)),
        without_tags(snapshot_bytes(&mut b))
    );
    let mut reversed: Vec<_> = records.clone();
    reversed.reverse();
    let mut c = model.state();
    model.add_all(&c, &reversed, 1);
    let mut d = model.state();
    model.add_all(&d, &records, 4);
    let want = logical(&snapshot(&mut a));
    assert_eq!(logical(&snapshot(&mut c)), want);
    assert_eq!(logical(&snapshot(&mut d)), want);
}

/// A small data model with many tiny types must not cost much per type
/// between cycles, populated from one thread or from several (whose adds
/// split the ordinal maps); Go's engine went from 9.6 KiB to 1.7 KiB a type.
#[test]
fn idle_cost_per_type() {
    for concurrent in [false, true] {
        let types = 400;
        let mut state = WriteState::new();
        for i in 0..types {
            state
                .add_type(schema::Schema::parse(&format!("T{i} {{ long id; }}")).unwrap())
                .unwrap();
        }
        let handles: Vec<_> = (0..types)
            .map(|i| state.object_type(&format!("T{i}")).unwrap())
            .collect();
        for c in 0..3 {
            for (i, h) in handles.iter().enumerate() {
                if concurrent {
                    state.type_state(&format!("T{i}")).unwrap().map.split();
                }
                state.writer().object(h).set_long(0, c).add().unwrap();
            }
            snapshot_bytes(&mut state);
            state.prepare_for_next_cycle();
        }
        let per_type = state
            .type_states_mut()
            .map(|t| t.heap_size())
            .sum::<usize>()
            / types;
        println!("concurrent={concurrent}: {per_type} bytes per type");
        assert!(
            per_type <= 1024,
            "concurrent={concurrent}: {per_type} bytes per type"
        );
    }
}

/// The heap a state keeps between cycles does not grow when the cycles
/// hold the same data, nor when records churn.
#[test]
fn retained_heap_does_not_grow_cycle_over_cycle() {
    let (mut state, t) = int_model();
    let mut sizes = Vec::new();
    for c in 0..12 {
        let base = (c % 2) * 1000; // half the records churn every cycle
        let values: Vec<i32> = (0..5000)
            .map(|v| if v % 2 == 0 { v } else { v + base })
            .collect();
        add_ints(&state, &t, &values);
        snapshot_bytes(&mut state);
        state.prepare_for_next_cycle();
        sizes.push(
            state
                .type_states_mut()
                .map(|t| t.heap_size())
                .sum::<usize>(),
        );
    }
    let (first, last) = (sizes[2], sizes[11]);
    assert!(last <= first + first / 20, "retained heap grew: {sizes:?}");
}

#[test]
fn debug_output_summarises() {
    let (state, t) = int_model();
    add_ints(&state, &t, &[1, 2]);
    let text = format!("{state:?}");
    assert!(text.contains("object T records=2"), "{text}");
    let mut w = state.writer();
    let rec = w.object(&t);
    assert!(format!("{rec:?}").contains("RecordBuilder"));
}

// ------------------------------------------------------------------------
// Deltas, checked by applying them.

/// Every delta and reverse delta of a random chain leads from snapshot to
/// snapshot.
#[test]
fn deltas_lead_from_snapshot_to_snapshot() {
    let mut rng = Rng::new(21);
    let model = random::Model::generate(&mut rng, 10);
    let mut state = model.state();
    state.set_target_max_type_shard_size(1024);
    state.set_type_resharding(true);
    let mut previous: Option<ReadState> = None;
    for c in 0..6 {
        model.populate(&state, &mut rng, 100 + 150 * (c % 3), 1);
        let (read, delta, reverse) = cycle(&mut state);
        if let Some(prev) = &previous {
            let forward = prev.apply_delta(&delta[..]).unwrap();
            assert_eq!(logical(&forward), logical(&read), "cycle {c}: delta");
            assert_eq!(forward.checksum(), read.checksum());
            let back = read.apply_delta(&reverse[..]).unwrap();
            assert_eq!(logical(&back), logical(prev), "cycle {c}: reverse delta");
            assert_eq!(back.checksum(), prev.checksum());
        }
        previous = Some(read);
    }
}

#[test]
fn concurrent_threads_can_share_the_state() {
    let (state, t) = int_model();
    thread::scope(|s| {
        for k in 0..4 {
            let (state, t) = (&state, &t);
            s.spawn(move || add_ints(state, t, &[k, 100]));
        }
    });
    assert_eq!(state.populated_count("T"), Some(5));
}

/// Nested records take levels of their own, siblings reuse them, and a
/// record is usable again after the writer was used for others.
#[test]
fn nested_records_keep_their_fields() {
    let mut state = state_with(
        "Movie { long id; Actor lead; Actor second; } Actor { long id; Name name; } Name { string v; }",
    );
    let (movie, actor, name) = (
        state.object_type("Movie").unwrap(),
        state.object_type("Actor").unwrap(),
        state.object_type("Name").unwrap(),
    );
    let mut w = state.writer();
    for round in 0..3 {
        let mut m = w.object(&movie);
        m.set_long(0, round);
        let mut lead = m.writer().object(&actor);
        lead.set_long(0, 10 + round);
        let n = lead
            .writer()
            .object(&name)
            .set_str(0, "lead")
            .add()
            .unwrap();
        lead.set_ref(1, n);
        let lead = lead.add().unwrap();
        // A record dropped without being added changes nothing.
        let _ = m.writer().object(&actor).set_long(0, 99);
        let second = m
            .writer()
            .object(&actor)
            .set_long(0, 20 + round)
            .add()
            .unwrap();
        m.set_ref(1, lead).set_ref(2, second);
        m.add().unwrap();
        w.object(&name).set_str(0, "top").add().unwrap();
    }
    assert!(w.levels() <= 3, "{} levels", w.levels());
    drop(w);
    let read = snapshot(&mut state);
    assert_eq!(
        logical(&read)["Movie"],
        [
            "(0,(10,(\"lead\")),(20,~))",
            "(1,(11,(\"lead\")),(21,~))",
            "(2,(12,(\"lead\")),(22,~))"
        ]
    );
}
