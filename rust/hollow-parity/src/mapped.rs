// SPDX-License-Identifier: Apache-2.0

//! `produce-mapped --out DIR`: publishes the suite's object-mapper model
//! (`parity/README.md`) through the object mapper, versions 1 to 4, a
//! snapshot every cycle.
//!
//! The model is the Rust counterpart of `Mapped.java`, shared with the
//! library's example `derive_mapped`: its types and their (hand-written)
//! `#[derive(Hollow)]` expansion are `models/mapped.rs`, the data formulas
//! `models/mapped_data.rs`. The cycles run on the write state directly, as
//! the driver's `produce` runs them, through [`crate::produce::run_cycle`];
//! a later version runs them through `hollow_native::producer::Producer`.

use std::error::Error;
use std::path::Path;

use hollow_native::write::WriteState;

use crate::args::Args;

#[path = "../../hollow-native/examples/models/mapped.rs"]
pub(crate) mod model;
#[path = "../../hollow-native/examples/models/mapped_data.rs"]
pub(crate) mod data;

/// What `models/mapped_data.rs` calls the model.
use model as mapped;

pub(crate) fn run(args: &Args) -> Result<(), Box<dyn Error>> {
    args.allow_only(&["out"])?;
    let out = Path::new(args.require("out")?);
    std::fs::create_dir_all(out)?;
    let mut state = WriteState::new();
    // Java's `initializeDataModel(Movie.class)`, Go's
    // `InitializeDataModelFromStructs`: every type `Movie` reaches, with the
    // shard counts its options pin.
    state.register::<mapped::Movie>()?;
    let studios = data::studios();
    let mut last = None;
    for c in 1..=data::CYCLES {
        let version = i64::from(c);
        last = crate::produce::run_cycle(&mut state, version, last, out, |state| {
            let mut writer = state.writer();
            for movie in data::cycle(c, &studios) {
                writer.add(&movie)?;
            }
            Ok(())
        })
        .map_err(|e| format!("cycle {c}: {e}"))?;
    }
    Ok(())
}
