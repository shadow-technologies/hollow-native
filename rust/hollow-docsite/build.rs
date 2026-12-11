// SPDX-License-Identifier: Apache-2.0

//! Generates the structs of `movie.hollow` for the derive, as a crate that
//! consumes a data set it only has the schema of does (`src/movie_api.rs`
//! includes them; `docs/rust/walkthrough.md` quotes this file).

use std::error::Error;
use std::path::Path;

use hollow_native::{codegen, schema};

fn main() -> Result<(), Box<dyn Error>> {
    let text = std::fs::read_to_string("movie.hollow")?;
    let schemas = schema::parse_all(&text)?;
    let source = codegen::generate(&schemas, &codegen::Config::new())?;
    let out = Path::new(&std::env::var("OUT_DIR")?).join("movie_api.rs");
    std::fs::write(out, source)?;
    println!("cargo::rerun-if-changed=movie.hollow");
    Ok(())
}
