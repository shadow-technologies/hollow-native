// SPDX-License-Identifier: Apache-2.0

//! Type filters: a state, and a consumer, that keep part of a data model.
//!
//! ```text
//! cargo run --example filter -- /data/movies
//! ```
//!
//! With the documentation's data model, excluding the field `Movie.actors`
//! recursively leaves the types `SetOfActor` and `Actor` out; `Movie` keeps
//! its `actors` field, which leads to a type the state does not hold.

use std::error::Error;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use hollow_native::consumer::{Consumer, FilesystemRetriever};
use hollow_native::read::{ReadOptions, TypeFilter, TypeState};

fn main() -> Result<(), Box<dyn Error>> {
    let dir = std::env::args().nth(1).ok_or("usage: filter DIR")?;

    // Rules apply in order; for each type the last rule that matches
    // decides.
    let movies_only = TypeFilter::new().exclude_field_recursive("Movie", "actors");
    let actors_only = TypeFilter::new().exclude_all().include_recursive("Actor");

    // Reading by hand: the options are given with the snapshot, and the
    // states derived from it by deltas stay filtered the same way.
    let snapshot = BufReader::new(File::open(Path::new(&dir).join("snapshot-1"))?);
    let state = ReadOptions::new()
        .filter(movies_only.clone())
        .read_snapshot(snapshot)?;
    for t in state.types() {
        println!("kept {}", t.name());
    }
    assert!(state.type_state("Actor").is_none());
    let movies = state.object_type("Movie").ok_or("no Movie")?;
    assert!(
        movies.field_index("actors").is_some(),
        "excluded fields stay in the schema"
    );

    // A consumer: every snapshot and delta it loads is filtered.
    let consumer = Consumer::builder(FilesystemRetriever::new(&dir))
        .read_options(ReadOptions::new().filter(actors_only).max_threads(2))
        .build();
    let bundle = consumer.refresh()?;
    let kept: Vec<&str> = bundle.state().types().iter().map(TypeState::name).collect();
    println!("the consumer keeps {kept:?}");
    Ok(())
}
