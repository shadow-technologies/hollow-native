// SPDX-License-Identifier: Apache-2.0

//! The samples of `docs/rust/state-engines.md`: the write and read states
//! without a producer or consumer.

use std::collections::HashSet;
use std::error::Error;
use std::io::Write;

use hollow_native::blob::BlobHeader;
use hollow_native::producer::ProducedState;
use hollow_native::read::{self, ReadState};
use hollow_native::write::WriteState;

use crate::movie::Movie;

fn print_populated_ordinals(out: &mut impl Write, state: &ReadState) -> std::io::Result<()> {
    let Some(movies) = state.object_type("Movie") else {
        return Ok(());
    };
    let Some(title) = movies.field_index("title") else {
        return Ok(());
    };
    for ordinal in movies.populated_ordinals() {
        if let Some(text) = movies.read_str(ordinal, title) {
            writeln!(out, "{ordinal} {text}")?;
        }
    }
    Ok(())
}

fn add_movies(state: &WriteState, movies: &[(i64, &str)]) -> Result<(), Box<dyn Error>> {
    let mut writer = state.writer();
    for &(id, title) in movies {
        writer.add(&Movie {
            id,
            title: title.into(),
            release_year: 2000,
            actors: HashSet::new(),
        })?;
    }
    Ok(())
}

fn state_engines(out: &mut impl Write) -> Result<(), Box<dyn Error>> {
    let mut state = WriteState::new();
    add_movies(
        &state,
        &[
            (1, "The Matrix"),
            (2, "Beasts of No Nation"),
            (3, "Pulp Fiction"),
        ],
    )?;
    let mut snapshot = Vec::new();
    state.write_snapshot(&mut snapshot)?;

    let first = ReadState::read_snapshot(&snapshot[..])?;
    print_populated_ordinals(out, &first)?;

    // The next cycle: the complete data set again. The write state works
    // out the delta, and the reverse delta back.
    state.prepare_for_next_cycle();
    add_movies(
        &state,
        &[
            (1, "The Matrix"),
            (2, "Beasts of No Nation"),
            (4, "Goodfellas"),
            (5, "Inception"),
        ],
    )?;
    let (mut delta, mut reverse_delta) = (Vec::new(), Vec::new());
    state.write_delta(&mut delta)?;
    state.write_reverse_delta(&mut reverse_delta)?;
    state.prepare_for_next_cycle();

    let second = first.apply_delta(&delta[..])?;
    print_populated_ordinals(out, &second)?;

    // A delta applies only to the state it was computed from.
    match second.apply_delta(&delta[..]) {
        Err(read::Error::DeltaMismatch { .. }) => {
            writeln!(out, "delta refused: the state is not at the delta's origin")?;
        }
        other => return Err(format!("unexpected: {other:?}").into()),
    }
    // The reverse delta takes it back.
    let back = second.apply_delta(&reverse_delta[..])?;
    print_populated_ordinals(out, &back)?;

    // Every blob starts with a header that names the states it leads from
    // and to.
    let header = BlobHeader::read_from(&delta[..])?;
    assert_eq!(header.origin_randomized_tag, first.randomized_tag());
    assert_eq!(header.destination_randomized_tag, second.randomized_tag());
    Ok(())
}

/// Counts the records of a type that the cycle which produced `produced`
/// removed. Call it from a validator or a listener of that cycle.
fn removed_records(produced: &ProducedState<'_>, type_name: &str) -> usize {
    let Some((_, previous)) = produced.previous else {
        return 0; // the first state of a delta chain
    };
    produced
        .state
        .changes_since(previous)
        .and_then(|changes| changes.get(type_name).map(|t| t.removed().len()))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use hollow_native::producer::validation;
    use hollow_native::producer::{InMemoryPublisher, Producer};

    use super::*;
    use crate::testing::check_output;

    #[test]
    fn engines() {
        let mut out = Vec::new();
        state_engines(&mut out).unwrap();
        writeln!(out, "---").unwrap();

        let removed = Arc::new(Mutex::new(0));
        let counter = validation::from_fn("CountRemoved", {
            let removed = Arc::clone(&removed);
            move |produced| {
                *removed.lock().unwrap() = removed_records(produced, "Movie");
                Ok::<(), &str>(())
            }
        });
        let mut producer = Producer::builder(InMemoryPublisher::new())
            .validator(counter)
            .build()
            .unwrap();
        for movies in [
            &[
                (1, "The Matrix"),
                (2, "Beasts of No Nation"),
                (3, "Pulp Fiction"),
            ][..],
            &[
                (1, "The Matrix"),
                (2, "Beasts of No Nation"),
                (4, "Goodfellas"),
                (5, "Inception"),
            ],
        ] {
            producer
                .run_cycle(|cycle| {
                    add_movies(cycle.state(), movies).map_err(|e| e.to_string())?;
                    Ok::<(), String>(())
                })
                .unwrap();
        }
        let n = *removed.lock().unwrap();
        writeln!(out, "movies removed by the last cycle: {n}").unwrap();
        check_output("state-engines", &String::from_utf8(out).unwrap());
    }
}
