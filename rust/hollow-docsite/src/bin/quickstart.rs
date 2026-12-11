// SPDX-License-Identifier: Apache-2.0

//! The first-run program of `docs/rust/get-started.md`: publishes three
//! versions of a small data set to a new temporary directory, one second
//! apart, and follows them with a consumer.

use std::error::Error;
use std::time::{Duration, SystemTime};

fn main() -> Result<(), Box<dyn Error>> {
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .subsec_nanos();
    let dir = std::env::temp_dir().join(format!("hollow-quickstart-{nanos}"));
    std::fs::create_dir_all(&dir)?;
    println!("publishing to {}", dir.display());
    hollow_docsite::quickstart::run(&dir, 3, Duration::from_secs(1), &mut std::io::stdout())
}
