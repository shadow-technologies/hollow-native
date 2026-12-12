// SPDX-License-Identifier: Apache-2.0

//! The parity driver's `produce-mapped` command on this API, as an
//! application would write it: the suite's object-mapper model (one of each
//! mapping feature, `models/mapped.rs`, with its derive expansion written
//! out), published through the object mapper over four cycles, then read
//! back through the typed API.
//!
//! ```text
//! cargo run --example derive_mapped -- OUT
//! ```

use std::error::Error;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use hollow_native::blob::Blob;
use hollow_native::consumer::{Consumer, FilesystemRetriever};
use hollow_native::model::Model;
use hollow_native::write::{self, WriteState};

#[path = "models/mapped.rs"]
mod mapped;
#[path = "models/mapped_data.rs"]
mod mapped_data;

use mapped::Movie;

/// `produce-mapped --out DIR`: publishes versions 1 to 4, a snapshot every
/// cycle and the deltas between them, through the object mapper. The cycles
/// run on the write state directly; an application would run them through a
/// `Producer`, with `initialize_data_model_for::<Movie>()` and
/// `run_cycle`, which publish the same blobs.
fn produce_mapped(out: &Path) -> Result<(), Box<dyn Error>> {
    std::fs::create_dir_all(out)?;
    let mut state = WriteState::new();
    // Java's `initializeDataModel(Movie.class)`: every type Movie reaches,
    // with the shard counts its options pin.
    state.register::<Movie>()?;
    let studios = mapped_data::studios();
    for c in 1..=mapped_data::CYCLES {
        let version = i64::from(c);
        state.prepare_for_next_cycle();
        {
            let mut writer = state.writer();
            for movie in mapped_data::cycle(c, &studios) {
                writer.add(&movie)?;
            }
        }
        write_blob(out, Blob::Snapshot { version }, |w| state.write_snapshot(w))?;
        if version > 1 {
            let (from, to) = (version - 1, version);
            write_blob(out, Blob::Delta { from, to }, |w| state.write_delta(w))?;
            write_blob(out, Blob::ReverseDelta { from: to, to: from }, |w| {
                state.write_reverse_delta(w)
            })?;
        }
        hollow_native::blob::write_announcement(out, version)?;
    }
    Ok(())
}

/// Writes one blob into `dir`.
fn write_blob(
    dir: &Path,
    blob: Blob,
    write: impl FnOnce(&mut BufWriter<File>) -> Result<(), write::Error>,
) -> Result<(), Box<dyn Error>> {
    let mut file = BufWriter::new(File::create(blob.local_path(dir))?);
    write(&mut file)?;
    file.into_inner().map_err(|e| e.into_error())?;
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let out = std::env::args().nth(1).ok_or("usage: derive_mapped OUT")?;
    let out = Path::new(&out);
    produce_mapped(out)?;

    // Read the last version back through the typed API.
    let movies = Model::<Movie>::new()?;
    for schema in movies.schemas() {
        println!("{schema}");
    }
    let consumer = Consumer::builder(FilesystemRetriever::new(out)).build();
    let bundle = consumer.refresh_to(i64::from(mapped_data::CYCLES))?;
    let view = movies.bind(bundle.state());
    for movie in view.all() {
        let studio = movie.studio().and_then(|s| s.name()).map(|n| n.to_string());
        let genre = movie.genre().and_then(|g| g.get());
        let awards: Vec<_> = movie
            .awards()
            .into_iter()
            .flat_map(|m| m.iter())
            .map(|(name, year)| (name.to_string(), year))
            .collect();
        let release_years: Vec<_> = movie
            .releases()
            .into_iter()
            .flat_map(|s| s.iter())
            .filter_map(|r| Some((r.country()?.code()?.to_string(), r.year()?)))
            .collect();
        println!(
            "{:?} {:?} {studio:?} {genre:?} {awards:?} {release_years:?} premiere {:?}",
            movie.id(),
            movie.title(),
            movie.premiere(),
        );
        // The owned value comes back equal, but for its `skip` fields.
        let owned = movie.read_owned()?;
        assert!(owned.cache.is_empty());
    }
    Ok(())
}
