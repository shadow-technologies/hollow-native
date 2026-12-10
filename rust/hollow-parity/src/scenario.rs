// SPDX-License-Identifier: Apache-2.0

//! The scenario file of the `produce` command (`parity/README.md`): a data
//! model plus, for each producer cycle, every top-level record of that
//! state, inline or in a line-delimited file next to the scenario.
//!
//! The Go orchestrator writes it (`go/parity/scenario/scenario.go`) and the
//! Go and Java drivers read it; this is the same reading. A record's `data`
//! stays a [`Value`]: it is typed by the schema, by the code that populates
//! a write state, which does not live here.

// Removed when the commands that use this module are written.
#![allow(dead_code)]

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use crate::input::{InputError, Members, not_an_object, read_json};
use crate::json::{JsonLines, Options, Value};

/// The read buffer of a records file.
const READ_BUFFER: usize = 1 << 16;

/// A scenario: the data model, the producer's settings and the cycles.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Scenario {
    /// The scenario's name, for reports.
    pub(crate) name: String,
    /// The data model, in Hollow's schema DSL, in effect from the first
    /// cycle until a cycle brings its own.
    pub(crate) schema: String,
    /// Pinned shard counts, by type name (`numShards`).
    pub(crate) num_shards: BTreeMap<String, u32>,
    /// `targetMaxTypeShardSize`: the size in bytes the producer keeps shards
    /// under by choosing shard counts itself. `None` when absent or 0, as
    /// the Go and Java drivers treat it.
    pub(crate) target_max_type_shard_size: Option<u64>,
    /// `typeResharding`: the producer may change a type's shard count
    /// between cycles.
    pub(crate) type_resharding: bool,
    /// The cycles, in order.
    pub(crate) cycles: Vec<Cycle>,
}

/// One producer cycle: every top-level record that exists in that state.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Cycle {
    /// The version the cycle publishes.
    pub(crate) version: i64,
    /// The data model in effect from this cycle on, when it changes here
    /// (a producer redeployed with a changed model).
    pub(crate) schema: Option<String>,
    records: RecordSource,
}

/// Where a cycle's records are.
#[derive(Debug, Clone, PartialEq)]
enum RecordSource {
    Inline(Vec<Record>),
    /// A line-delimited file, already resolved against the scenario's
    /// directory.
    File(PathBuf),
}

/// One top-level record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Record {
    /// The record's type name.
    pub(crate) type_name: String,
    /// Its data, typed by the schema: an object for an object type
    /// (references nest the referenced record), an array for a list or set,
    /// an array of `[key, value]` pairs for a map.
    pub(crate) data: Value,
}

impl Record {
    /// Reads `{"type": ..., "data": ...}`. The errors do not say where the
    /// record is; the caller adds that.
    pub(crate) fn from_value(value: Value) -> Result<Record, InputError> {
        let mut object = value
            .into_object()
            .map_err(|other| not_an_object("", &other))?;
        let type_name = Members::new(&object, "").str("type")?.to_owned();
        let data = object
            .take("data")
            .filter(|data| !data.is_null())
            .ok_or_else(|| Members::new(&object, "").missing("data"))?;
        Ok(Record { type_name, data })
    }
}

/// A `double` field's value from its JSON: a number, or one of the strings
/// `"NaN"`, `"Infinity"`, `"-Infinity"` (`parity/README.md`). `None` for
/// anything else, including a number that overflows a `double`, which
/// the Go driver's `ParseFloat` refuses.
pub(crate) fn double_value(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => Some(n.as_f64()).filter(|d| d.is_finite()),
        Value::String(s) => match s.as_str() {
            "NaN" => Some(f64::NAN),
            "Infinity" => Some(f64::INFINITY),
            "-Infinity" => Some(f64::NEG_INFINITY),
            _ => None,
        },
        _ => None,
    }
}

/// A `float` field's value from its JSON, as [`double_value`]. A number is
/// rounded to `f32` from its text, not through `f64`, as `Float.parseFloat`
/// and `ParseFloat(_, 32)` do; one that overflows a `float` is `None`.
pub(crate) fn float_value(value: &Value) -> Option<f32> {
    match value {
        Value::Number(n) => Some(n.as_f32()).filter(|f| f.is_finite()),
        _ => double_value(value).map(|d| d as f32),
    }
}

impl Scenario {
    /// Reads the scenario file at `path`. A `recordsFile` is resolved
    /// against the file's directory and opened when its cycle's
    /// [`records`](Cycle::records) are read, not here.
    pub(crate) fn load(path: &Path) -> Result<Scenario, InputError> {
        let root = read_json(path, Options::default())?;
        let dir = path.parent().unwrap_or_else(|| Path::new(""));
        Scenario::from_value(root, dir, &path.display().to_string())
    }

    /// Reads a parsed scenario. `dir` is what a `recordsFile` is relative
    /// to and `location` names the document in errors.
    pub(crate) fn from_value(
        root: Value,
        dir: &Path,
        location: &str,
    ) -> Result<Scenario, InputError> {
        let mut root = root
            .into_object()
            .map_err(|other| not_an_object(location, &other))?;
        let (name, schema, num_shards, target_max_type_shard_size, type_resharding) = {
            let members = Members::new(&root, location);
            let name = members.str("name")?.to_owned();
            let schema = members.str("schema")?.to_owned();
            let mut num_shards = BTreeMap::new();
            if let Some(shards) = members.opt_object("numShards")? {
                for (type_name, count) in shards.iter() {
                    let count = count.as_i64().ok_or_else(|| {
                        members.mismatch("numShards", "integer shard counts", count)
                    })?;
                    let count = u32::try_from(count)
                        .ok()
                        .filter(|&c| (1..=i32::MAX as u32).contains(&c))
                        .ok_or_else(|| {
                            members.invalid(
                                "numShards",
                                format_args!("{type_name}: shard count {count} is not positive"),
                            )
                        })?;
                    num_shards.insert(type_name.to_owned(), count);
                }
            }
            let target = match members.opt_i64("targetMaxTypeShardSize")? {
                None | Some(0) => None,
                Some(size) => Some(u64::try_from(size).map_err(|_| {
                    members.invalid("targetMaxTypeShardSize", "must not be negative")
                })?),
            };
            let resharding = members.opt_bool("typeResharding")?.unwrap_or(false);
            (name, schema, num_shards, target, resharding)
        };
        let cycles = match root.take("cycles") {
            Some(Value::Array(items)) => items,
            Some(Value::Null) | None => return Err(Members::new(&root, location).missing("cycles")),
            Some(other) => {
                return Err(Members::new(&root, location).mismatch("cycles", "an array", &other));
            }
        };
        let cycles = cycles
            .into_iter()
            .enumerate()
            .map(|(i, cycle)| Cycle::from_value(cycle, dir, &format!("{location}: cycles[{i}]")))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Scenario {
            name,
            schema,
            num_shards,
            target_max_type_shard_size,
            type_resharding,
            cycles,
        })
    }

    /// The data model in effect at cycle index `cycle`: the scenario's
    /// schema, replaced by the schema of every cycle up to and including
    /// that one that has its own (`SchemaAt` of the Go driver).
    pub(crate) fn schema_at(&self, cycle: usize) -> &str {
        let mut schema = &self.schema;
        for c in self.cycles.iter().take(cycle.saturating_add(1)) {
            if let Some(s) = &c.schema {
                schema = s;
            }
        }
        schema
    }

    /// The first cycle index in `from + 1 .. to` that changes the data
    /// model. A producer has one data model, so `produce` refuses a range
    /// of cycles that has one; `from` itself may carry a new model, which is
    /// the one in effect.
    pub(crate) fn first_schema_change_in(&self, from: usize, to: usize) -> Option<usize> {
        let to = to.min(self.cycles.len());
        (from.saturating_add(1)..to).find(|&i| self.cycles[i].schema.is_some())
    }
}

impl Cycle {
    fn from_value(value: Value, dir: &Path, location: &str) -> Result<Cycle, InputError> {
        let mut object = value
            .into_object()
            .map_err(|other| not_an_object(location, &other))?;
        let (version, schema, file) = {
            let members = Members::new(&object, location);
            let version = members.i64("version")?;
            // An empty string is no schema and no file, as in Go.
            let schema = members
                .opt_str("schema")?
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let file = members.opt_str("recordsFile")?.filter(|f| !f.is_empty());
            (version, schema, file.map(|f| dir.join(f)))
        };
        // A records file takes precedence over inline records, as in the
        // Go and Java drivers. A cycle with neither is an empty state.
        let records = match file {
            Some(path) => RecordSource::File(path),
            None => {
                let items = match object.take("records") {
                    Some(Value::Array(items)) => items,
                    Some(Value::Null) | None => Vec::new(),
                    Some(other) => {
                        return Err(
                            Members::new(&object, location).mismatch("records", "an array", &other)
                        );
                    }
                };
                let records = items
                    .into_iter()
                    .enumerate()
                    .map(|(i, item)| {
                        Record::from_value(item)
                            .map_err(|e| e.within(&format!("{location}: records[{i}]")))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                RecordSource::Inline(records)
            }
        };
        Ok(Cycle {
            version,
            schema,
            records,
        })
    }

    /// The records file, resolved against the scenario's directory, when
    /// the cycle's records are in one.
    pub(crate) fn records_file(&self) -> Option<&Path> {
        match &self.records {
            RecordSource::File(path) => Some(path),
            RecordSource::Inline(_) => None,
        }
    }

    /// The cycle's records, in file order. A records file is streamed, one
    /// line at a time, so a file of any size costs one record of memory;
    /// inline records are lent. Blank lines are skipped. A line that is not
    /// a record is an error naming the file and the line, and the iterator
    /// goes on with the next one.
    pub(crate) fn records(&self) -> Result<Records<'_>, InputError> {
        Ok(match &self.records {
            RecordSource::Inline(records) => Records(Source::Inline(records.iter())),
            RecordSource::File(path) => {
                let file = File::open(path)
                    .map_err(|e| InputError::new(format!("{}: {e}", path.display())))?;
                Records(Source::File {
                    path,
                    lines: JsonLines::new(BufReader::with_capacity(READ_BUFFER, file)),
                })
            }
        })
    }
}

/// The records of a cycle, see [`Cycle::records`].
pub(crate) struct Records<'a>(Source<'a>);

enum Source<'a> {
    Inline(std::slice::Iter<'a, Record>),
    File {
        path: &'a Path,
        lines: JsonLines<BufReader<File>>,
    },
}

impl<'a> Iterator for Records<'a> {
    type Item = Result<Cow<'a, Record>, InputError>;

    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.0 {
            Source::Inline(records) => records.next().map(|r| Ok(Cow::Borrowed(r))),
            Source::File { path, lines } => {
                let item = lines.next()?;
                Some(match item {
                    Ok(value) => Record::from_value(value).map(Cow::Owned).map_err(|e| {
                        e.within(&format!("{}: line {}", path.display(), lines.line()))
                    }),
                    Err(e) => Err(InputError::new(format!("{}: {e}", path.display()))),
                })
            }
        }
    }
}

#[cfg(test)]
mod tests;
