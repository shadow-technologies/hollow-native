// SPDX-License-Identifier: Apache-2.0

//! The write and read state engines alone, without a producer or consumer:
//! a snapshot, a delta and a reverse delta written to byte buffers, and read
//! back (the documentation's "Use the state engines").
//!
//! ```text
//! cargo run --example state_engines
//! ```

use std::error::Error;

use hollow_native::blob::BlobHeader;
use hollow_native::read::ReadState;
use hollow_native::schema;
use hollow_native::write::{ObjectType, WriteState};

/// Adds the movies of one cycle, by field position.
fn add_movies(
    state: &WriteState,
    movie: &ObjectType,
    titles: &[(i64, &str)],
) -> Result<(), Box<dyn Error>> {
    let (id, title) = (
        movie.field_index("id").ok_or("no id")?,
        movie.field_index("title").ok_or("no title")?,
    );
    let mut writer = state.writer();
    let mut record = writer.object(movie);
    for &(movie_id, movie_title) in titles {
        record
            .set_long(id, movie_id)
            .set_str(title, movie_title)
            .add()?;
    }
    Ok(())
}

/// Whether to apply the deltas. Applying deltas lands with the read side's
/// delta support; until then the example reads the snapshot and checks the
/// deltas' headers only.
const APPLY_DELTAS: bool = false;

/// Prints every movie of a state with its ordinal.
fn print_movies(state: &ReadState) {
    let Some(movies) = state.object_type("Movie") else {
        return;
    };
    let title = movies.field_index("title");
    for ordinal in movies.populated_ordinals() {
        let text = title.and_then(|t| movies.read_str(ordinal, t));
        println!("{ordinal} {text:?}");
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut state = WriteState::new();
    for s in schema::parse_all("Movie @PrimaryKey(id) { long id; string title; }")? {
        state.add_type(s)?;
    }
    let movie = state.object_type("Movie")?;

    // The first state: a snapshot.
    add_movies(
        &state,
        &movie,
        &[
            (1, "The Matrix"),
            (2, "Beasts of No Nation"),
            (3, "Pulp Fiction"),
        ],
    )?;
    let mut snapshot = Vec::new();
    state.write_snapshot(&mut snapshot)?;

    // The next state: the complete data set again. The state works out the
    // delta, and the reverse delta back.
    state.prepare_for_next_cycle();
    add_movies(
        &state,
        &movie,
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

    // Read them back: a snapshot, then the delta, then the reverse delta.
    // Each state is a new immutable value; the earlier ones stay readable.
    let first = ReadState::read_snapshot(&snapshot[..])?;
    print_movies(&first);
    // The delta starts from the snapshot's state, the reverse delta from
    // the state the delta leads to.
    let (forward, backward) = (
        BlobHeader::read_from(&delta[..])?,
        BlobHeader::read_from(&reverse_delta[..])?,
    );
    assert_eq!(forward.origin_randomized_tag, first.randomized_tag());
    assert_eq!(
        backward.origin_randomized_tag,
        forward.destination_randomized_tag
    );
    if APPLY_DELTAS {
        follow_deltas(&first, &delta, &reverse_delta)?;
    }
    Ok(())
}

/// Applies the delta to the first state and the reverse delta back.
fn follow_deltas(
    first: &ReadState,
    delta: &[u8],
    reverse_delta: &[u8],
) -> Result<(), Box<dyn Error>> {
    let second = first.apply_delta(delta)?;
    print_movies(&second);
    // The delta does not apply to the state it leads to: an error, and
    // nothing changes.
    assert!(second.apply_delta(delta).is_err());
    let back = second.apply_delta(reverse_delta)?;
    print_movies(&back);
    assert_eq!(back.checksum(), first.checksum());
    Ok(())
}
