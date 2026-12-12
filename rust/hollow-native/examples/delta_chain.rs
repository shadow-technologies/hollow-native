// SPDX-License-Identifier: Apache-2.0

//! Applying a delta chain by hand, without a consumer: a snapshot, deltas
//! forward, a foreign delta refused, a reverse delta back, and what changed
//! between two states of the chain.
//!
//! ```text
//! cargo run --example delta_chain -- /data/movies 1 2 3
//! ```
//!
//! reads `snapshot-1`, applies `delta-1-2` and `delta-2-3`, tries
//! `delta-1-2` again (refused: the state is at version 3), and goes back
//! with `reversedelta-3-2`.

use std::error::Error;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use hollow_native::read::{self, ReadState};

/// Opens a blob of the store, buffered.
fn open(dir: &Path, name: &str) -> std::io::Result<BufReader<File>> {
    Ok(BufReader::new(File::open(dir.join(name))?))
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let dir = args.next().ok_or("usage: delta_chain DIR V1 V2 ...")?;
    let dir = Path::new(&dir);
    let versions: Vec<i64> = args.map(|v| v.parse()).collect::<Result<_, _>>()?;
    let [first, ..] = versions[..] else {
        return Err("no versions".into());
    };

    // The snapshot, then each delta: every call returns a new state, and
    // the states before stay valid (they share what a delta did not
    // change).
    let snapshot = ReadState::read_snapshot(open(dir, &format!("snapshot-{first}"))?)?;
    let mut states = vec![snapshot];
    for pair in versions.windows(2) {
        let previous = states.last().expect("the snapshot is there");
        let next = previous.apply_delta(open(dir, &format!("delta-{}-{}", pair[0], pair[1]))?)?;
        for t in next.types() {
            let shared = previous
                .type_state(t.name())
                .is_some_and(|old| old.ptr_eq(t));
            println!(
                "{} -> {}: {} {}",
                pair[0],
                pair[1],
                t.name(),
                if shared { "shared" } else { "changed" }
            );
        }
        states.push(next);
    }
    let latest = states.last().expect("the snapshot is there");

    // A delta that does not start from the state is refused, and the state
    // is untouched.
    if versions.len() >= 3 {
        let stale = format!("delta-{}-{}", versions[0], versions[1]);
        match latest.apply_delta(open(dir, &stale)?) {
            Err(read::Error::DeltaMismatch {
                state_tag,
                delta_origin_tag,
            }) => {
                println!(
                    "{stale} refused: it applies to state {delta_origin_tag}, not {state_tag}"
                );
            }
            Err(other) => return Err(other.into()),
            Ok(_) => return Err(format!("{stale} applied to the wrong state").into()),
        }
    }

    // A reverse delta goes back through the same call.
    if let [.., before, last] = versions[..] {
        let back = latest.apply_delta(open(dir, &format!("reversedelta-{last}-{before}"))?)?;
        let previous = &states[states.len() - 2];
        assert_eq!(back.checksum(), previous.checksum());
    }

    // What changed between the first and the last state, per type: the
    // diff of Java's version holds. Removed ordinals are read in the older
    // state, added ones in the newer.
    let changes = latest
        .changes_since(&states[0])
        .ok_or("not on one delta chain")?;
    println!("{} deltas", changes.delta_count());
    for (type_name, type_changes) in changes.iter() {
        println!(
            "{type_name}: {} removed, {} added",
            type_changes.removed().len(),
            type_changes.added().len()
        );
    }
    Ok(())
}
