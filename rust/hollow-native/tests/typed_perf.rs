// SPDX-License-Identifier: Apache-2.0

//! Measurements of typed reads off the benchmark's path, ignored by
//! default: reading enum fields (a 50-variant enum) and reading every field
//! of a referenced struct (`read_owned`, `Debug`). Run each with
//! `cargo test --release -p hollow-native --features derive --test typed_perf -- --ignored --nocapture <name>`;
//! each prints the median time per read over several passes.

use std::hint::black_box;
use std::time::Instant;

use hollow_native::Hollow;
use hollow_native::model::Model;
use hollow_native::read::ReadState;
use hollow_native::write::WriteState;

/// Fifty variants: the reads compared each variant's name in turn.
#[derive(Hollow, Clone, Copy, Debug, PartialEq)]
enum Genre {
    V0,
    V1,
    V2,
    V3,
    V4,
    V5,
    V6,
    V7,
    V8,
    V9,
    V10,
    V11,
    V12,
    V13,
    V14,
    V15,
    V16,
    V17,
    V18,
    V19,
    V20,
    V21,
    V22,
    V23,
    V24,
    V25,
    V26,
    V27,
    V28,
    V29,
    V30,
    V31,
    V32,
    V33,
    V34,
    V35,
    V36,
    V37,
    V38,
    V39,
    V40,
    V41,
    V42,
    V43,
    V44,
    V45,
    V46,
    V47,
    V48,
    V49,
}

#[derive(Hollow)]
struct Person {
    id: i64,
    #[hollow(inline)]
    name: String,
    age: i32,
    height: f64,
    active: bool,
    rank: i64,
}

#[derive(Hollow)]
struct Item {
    id: i64,
    genre: Genre,
    lead: Person,
}

const ITEMS: usize = 100_000;
const PASSES: usize = 15;

fn state() -> ReadState {
    let mut state = WriteState::new();
    let mut writer = state.writer();
    for i in 0..ITEMS {
        let item = Item {
            id: i as i64,
            genre: [
                Genre::V0,
                Genre::V1,
                Genre::V2,
                Genre::V3,
                Genre::V4,
                Genre::V5,
                Genre::V6,
                Genre::V7,
                Genre::V8,
                Genre::V9,
                Genre::V10,
                Genre::V11,
                Genre::V12,
                Genre::V13,
                Genre::V14,
                Genre::V15,
                Genre::V16,
                Genre::V17,
                Genre::V18,
                Genre::V19,
                Genre::V20,
                Genre::V21,
                Genre::V22,
                Genre::V23,
                Genre::V24,
                Genre::V25,
                Genre::V26,
                Genre::V27,
                Genre::V28,
                Genre::V29,
                Genre::V30,
                Genre::V31,
                Genre::V32,
                Genre::V33,
                Genre::V34,
                Genre::V35,
                Genre::V36,
                Genre::V37,
                Genre::V38,
                Genre::V39,
                Genre::V40,
                Genre::V41,
                Genre::V42,
                Genre::V43,
                Genre::V44,
                Genre::V45,
                Genre::V46,
                Genre::V47,
                Genre::V48,
                Genre::V49,
            ][(i * 7) % 50],
            lead: Person {
                id: (i % 5_000) as i64,
                name: format!("person {}", i % 5_000),
                age: (i % 90) as i32,
                height: 1.5 + (i % 50) as f64 / 100.0,
                active: i % 3 == 0,
                rank: (i % 5_000) as i64 * 3,
            },
        };
        writer.add(&item).unwrap();
    }
    drop(writer);
    let mut blob = Vec::new();
    state.write_snapshot(&mut blob).unwrap();
    ReadState::read_snapshot(&blob[..]).unwrap()
}

/// The median over the passes of the time per item of `pass`.
fn median_ns(mut pass: impl FnMut() -> usize) -> f64 {
    let mut times: Vec<f64> = (0..PASSES)
        .map(|_| {
            let start = Instant::now();
            black_box(pass());
            start.elapsed().as_nanos() as f64 / ITEMS as f64
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[PASSES / 2]
}

#[test]
#[ignore = "a measurement"]
fn measure_enum_reads() {
    let state = state();
    let view = Model::<Item>::new().unwrap().bind(&state);
    let ns = median_ns(|| {
        view.all()
            .filter_map(|item| item.genre()?.get())
            .map(|genre| genre as usize)
            .sum()
    });
    println!("enum get: {ns:.2} ns per item");
}

#[test]
#[ignore = "a measurement"]
fn measure_referenced_struct_reads() {
    let state = state();
    let view = Model::<Item>::new().unwrap().bind(&state);
    let owned = median_ns(|| {
        view.all()
            .filter_map(|item| item.lead()?.read_owned().ok())
            .map(|person| person.name.len() + person.age as usize)
            .sum()
    });
    println!("referenced read_owned: {owned:.2} ns per item");
    let mut text = String::new();
    let debug = median_ns(|| {
        view.all()
            .filter_map(|item| item.lead())
            .map(|lead| {
                use std::fmt::Write as _;
                text.clear();
                write!(text, "{lead:?}").unwrap();
                text.len()
            })
            .sum()
    });
    println!("referenced Debug: {debug:.2} ns per item");
}
