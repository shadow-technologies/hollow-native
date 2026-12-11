// SPDX-License-Identifier: Apache-2.0

//! `produce --scenario FILE --out DIR [--from-cycle I] [--to-cycle J]
//! [--restore-version V] [--incremental true]`: runs cycles `[I, J)` of a
//! scenario and publishes their blobs into `DIR` with Hollow's filesystem
//! layout (`parity/README.md`).
//!
//! The cycles run on the write state directly, as Java's and Go's producers
//! run them with `withNumStatesBetweenSnapshots(0)`: each cycle that changes
//! the state publishes its snapshot and, continuing a delta chain, the delta
//! from the previous version and the reverse delta back; a cycle that
//! changes nothing publishes nothing. Adding a scenario's records is the
//! business of [`crate::ingest`]; a later version of this command runs the
//! same cycles through `hollow_native::producer::Producer`.

use std::error::Error;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;

use hollow_native::blob::Blob;
use hollow_native::producer::header_tags;
use hollow_native::read::ReadState;
use hollow_native::schema::{self, Schema};
use hollow_native::write::{self, WriteState};

use crate::args::Args;
use crate::ingest::{Ingest, Scratch};
use crate::scenario::{Cycle, Scenario};

pub(crate) fn run(args: &Args) -> Result<(), Box<dyn Error>> {
    args.allow_only(&[
        "scenario",
        "out",
        "from-cycle",
        "to-cycle",
        "restore-version",
        "incremental",
    ])?;
    let scenario = Scenario::load(Path::new(args.require("scenario")?))?;
    let out = Path::new(args.require("out")?);
    let cycles = scenario.cycles.len() as i64;
    let from = args.int("from-cycle", 0)?;
    let to = args.int("to-cycle", cycles)?;
    if from < 0 || to > cycles || from > to {
        return Err(format!("cycles [{from}, {to}) out of range for {cycles} cycles").into());
    }
    let (from, to) = (from as usize, to as usize);
    // A producer has one data model: the one in effect at its first cycle.
    if let Some(i) = scenario.first_schema_change_in(from, to) {
        return Err(format!(
            "cycles {from}..{to} span a data model change at cycle {i}; produce them separately"
        )
        .into());
    }
    let restore = args
        .get("restore-version")
        .map(|v| {
            v.parse::<i64>()
                .map_err(|_| format!("--restore-version: not an integer: {v}"))
        })
        .transpose()?;
    if args.get("incremental") == Some("true") {
        return Err("produce --incremental is not implemented yet".into());
    }
    let schemas =
        schema::parse_all(scenario.schema_at(from)).map_err(|e| format!("parse schema: {e}"))?;
    fs::create_dir_all(out)?;

    let mut state = new_state(&scenario, &schemas)?;
    let mut last = None;
    if let Some(version) = restore {
        let path = Blob::Snapshot { version }.local_path(out);
        let file =
            File::open(&path).map_err(|e| format!("restore {version}: {}: {e}", path.display()))?;
        let read = ReadState::read_snapshot(file).map_err(|e| format!("restore {version}: {e}"))?;
        state
            .restore_from(&read)
            .map_err(|e| format!("restore {version}: {e}"))?;
        last = Some((version, delta_chain_counter(&read)));
    }
    let ingest = Ingest::new(&state, &schemas)?;
    for cycle in &scenario.cycles[from..to] {
        last = run_cycle(&mut state, cycle.version, last, out, |state| {
            populate(state, &ingest, cycle)
        })
        .map_err(|e| format!("cycle {}: {e}", cycle.version))?;
    }
    Ok(())
}

/// A write state configured as the scenario's producer, with the data model
/// registered: the types whose shard count the scenario pins first, as the
/// Java and Go drivers register them, then every type in schema order.
pub(crate) fn new_state(
    scenario: &Scenario,
    schemas: &[Schema],
) -> Result<WriteState, write::Error> {
    let mut state = WriteState::new();
    if let Some(target) = scenario.target_max_type_shard_size {
        state.set_target_max_type_shard_size(target);
    }
    state.set_type_resharding(scenario.type_resharding);
    register(&state, scenario, schemas)?;
    Ok(state)
}

/// Registers the data model, pinning the shard counts the scenario fixes.
pub(crate) fn register(
    state: &WriteState,
    scenario: &Scenario,
    schemas: &[Schema],
) -> Result<(), write::Error> {
    for s in schemas {
        if let Some(&shards) = scenario.num_shards.get(s.name()) {
            state.add_type_with_shards(s.clone(), shards)?;
        }
    }
    for s in schemas {
        state.add_type(s.clone())?;
    }
    Ok(())
}

/// The delta chain counter a restored state carries.
fn delta_chain_counter(state: &ReadState) -> i64 {
    state
        .header_tags()
        .get(header_tags::DELTA_CHAIN_COUNTER)
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

/// Adds every record of a cycle.
pub(crate) fn populate(
    state: &WriteState,
    ingest: &Ingest,
    cycle: &Cycle,
) -> Result<(), Box<dyn Error>> {
    let mut writer = state.writer();
    let mut scratch = Scratch::default();
    for record in cycle.records()? {
        let record = record?;
        ingest
            .add_record(&mut writer, &mut scratch, &record.type_name, &record.data)
            .map_err(|e| format!("add {}: {e}", record.type_name))?;
    }
    Ok(())
}

/// Runs one cycle publishing `version` after the version `last` (with its
/// delta chain counter), `populate` adding its records, and returns the
/// version the chain is at afterwards: what a producer's cycle does with
/// `withNumStatesBetweenSnapshots(0)`.
pub(crate) fn run_cycle(
    state: &mut WriteState,
    version: i64,
    last: Option<(i64, i64)>,
    out: &Path,
    populate: impl FnOnce(&WriteState) -> Result<(), Box<dyn Error>>,
) -> Result<Option<(i64, i64)>, Box<dyn Error>> {
    state.prepare_for_next_cycle();
    let start = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    state.set_header_tag(header_tags::CYCLE_START, start.to_string());
    populate(state)?;
    if !state.has_changed_since_last_cycle() {
        state.reset_to_last_prepare_for_next_cycle();
        return Ok(last);
    }
    let counter = last.map_or(0, |(_, c)| c) + 1;
    state.set_header_tag(
        header_tags::SCHEMA_HASH,
        schema_hash(&state.schemas()).to_string(),
    );
    state.set_header_tag(header_tags::TO_VERSION, version.to_string());
    state.set_header_tag(header_tags::DELTA_CHAIN_COUNTER, counter.to_string());
    state.set_header_tag(header_tags::PARTITIONED_ORDINAL_MAP, "false");
    state.remove_header_tag(header_tags::TYPE_RESHARDING_INVOKED);

    // The header blob first, as Java's producer publishes it.
    publish(out, Blob::Header { version }, |w| state.write_header(w))?;
    publish(out, Blob::Snapshot { version }, |w| state.write_snapshot(w))?;
    if let Some((from, _)) = last {
        publish(out, Blob::Delta { from, to: version }, |w| {
            state.write_delta(w)
        })?;
        publish(
            out,
            Blob::ReverseDelta {
                from: version,
                to: from,
            },
            |w| state.write_reverse_delta(w),
        )?;
    }
    Ok(Some((version, counter)))
}

/// Writes a blob to its file in `dir`, through a temporary file renamed
/// into place, so that a failed write leaves no blob behind.
fn publish(
    dir: &Path,
    blob: Blob,
    write: impl FnOnce(&mut BufWriter<File>) -> Result<(), write::Error>,
) -> Result<(), Box<dyn Error>> {
    let path = blob.local_path(dir);
    let mut tmp = path.clone().into_os_string();
    tmp.push(".tmp");
    let mut file = BufWriter::with_capacity(1 << 16, File::create(&tmp)?);
    let written = write(&mut file)
        .map_err(Box::<dyn Error>::from)
        .and_then(|()| {
            file.into_inner().map_err(|e| e.into_error())?;
            Ok(())
        });
    if let Err(err) = written {
        let _ = fs::remove_file(&tmp);
        return Err(format!("write {}: {err}", path.display()).into());
    }
    fs::rename(&tmp, &path)?;
    Ok(())
}

/// Java's `HollowSchemaHash`: the hash of the schemas' text, in name order,
/// with Hollow's string hash (`HashCodes.hashCode(String)`: MurmurHash3,
/// seed `0xeab524b9`, of the UTF-16 code units each written as a varint).
fn schema_hash(schemas: &[Schema]) -> i32 {
    let mut sorted: Vec<&Schema> = schemas.iter().collect();
    sorted.sort_by(|a, b| a.name().cmp(b.name()));
    let text: String = sorted.iter().map(|s| s.to_string()).collect();
    let mut bytes = Vec::with_capacity(text.len());
    for unit in text.encode_utf16() {
        let v = u32::from(unit);
        if v >= 1 << 14 {
            bytes.push(0x80 | (v >> 14) as u8);
        }
        if v >= 1 << 7 {
            bytes.push(0x80 | (v >> 7 & 0x7f) as u8);
        }
        bytes.push((v & 0x7f) as u8);
    }
    murmur3_32(&bytes, 0xeab5_24b9) as i32
}

/// MurmurHash3 x86 32-bit.
fn murmur3_32(data: &[u8], seed: u32) -> u32 {
    let mix = |k: u32| {
        k.wrapping_mul(0xcc9e_2d51)
            .rotate_left(15)
            .wrapping_mul(0x1b87_3593)
    };
    let mut h = seed;
    let mut blocks = data.chunks_exact(4);
    for b in &mut blocks {
        h ^= mix(u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        h = h.rotate_left(13).wrapping_mul(5).wrapping_add(0xe654_6b64);
    }
    let tail = blocks.remainder();
    if !tail.is_empty() {
        h ^= mix(tail
            .iter()
            .rev()
            .fold(0u32, |k, &b| (k << 8) | u32::from(b)));
    }
    h ^= data.len() as u32;
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `HashCodes.hashCode("Movie")` in Java.
    #[test]
    fn hollow_string_hash() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"Movie");
        assert_eq!(murmur3_32(&bytes, 0xeab5_24b9) as i32, 1_703_479_209);
    }
}
