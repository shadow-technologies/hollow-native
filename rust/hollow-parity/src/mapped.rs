// SPDX-License-Identifier: Apache-2.0

//! `produce-mapped --out DIR`: publishes the suite's object-mapper model
//! (`parity/README.md`) through the object mapper, versions 1 to 4, a
//! snapshot every cycle.
//!
//! The model is the Rust counterpart of `Mapped.java`, shared with the
//! library's example `derive_mapped`: its types and their (hand-written)
//! `#[derive(Hollow)]` expansion are `models/mapped.rs`, the data formulas
//! `models/mapped_data.rs`. The cycles run through
//! `hollow_native::producer::Producer`, as an application's would and as
//! the Java driver's run through `HollowProducer`.

use std::error::Error;
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};

use hollow_native::producer::{
    FilesystemAnnouncer, FilesystemBlobStager, FilesystemPublisher, Producer,
};

use crate::args::Args;

#[path = "../../hollow-native/examples/models/mapped_data.rs"]
pub(crate) mod data;
#[path = "../../hollow-native/examples/models/mapped.rs"]
pub(crate) mod model;

/// What `models/mapped_data.rs` calls the model.
use model as mapped;

pub(crate) fn run(args: &Args) -> Result<(), Box<dyn Error>> {
    args.allow_only(&["out"])?;
    let out = Path::new(args.require("out")?);
    std::fs::create_dir_all(out)?;
    let staging = crate::produce::staging_dir(out);
    let result = produce(out, &staging);
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// Publishes versions 1 to 4 into `out`, a snapshot every cycle.
fn produce(out: &Path, staging: &Path) -> Result<(), Box<dyn Error>> {
    // The versions are the cycle numbers.
    let next = AtomicI64::new(0);
    let mut producer = Producer::builder(FilesystemPublisher::new(out))
        .announcer(FilesystemAnnouncer::new(out))
        .blob_stager(FilesystemBlobStager::new(staging))
        .num_states_between_snapshots(0)
        .version_minter(move || next.fetch_add(1, Ordering::Relaxed) + 1)
        .build()?;
    // Java's `initializeDataModel(Movie.class)`, Go's
    // `InitializeDataModelFromStructs`: every type `Movie` reaches, with the
    // shard counts its options pin.
    producer.initialize_data_model_for::<mapped::Movie>()?;
    let studios = data::studios();
    for c in 1..=data::CYCLES {
        producer
            .run_cycle(|cycle| {
                let mut writer = cycle.writer();
                for movie in data::cycle(c, &studios) {
                    writer.add(&movie)?;
                }
                Ok::<(), hollow_native::write::Error>(())
            })
            .map_err(|e| format!("cycle {c}: {e}"))?;
    }
    Ok(())
}
