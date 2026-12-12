// SPDX-License-Identifier: Apache-2.0

//! A generic dump: every type of a state, every populated record, every
//! field, element and entry, written as text, without knowing the data
//! model. It writes the parity suite's ordinal dump (`parity/README.md`),
//! which is what the Rust driver's `dump` command does.
//!
//! ```text
//! cargo run --example dump -- BLOBS snapshot:1 delta:1-2 reversedelta:2-1
//! ```

use std::error::Error;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Write};
use std::path::Path;

use hollow_native::read::{FieldValue, HollowStr, ObjectState, Ordinal, ReadState, TypeState};
use hollow_native::schema::{FieldType, Schema};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let blobs = args.next().ok_or("usage: dump BLOBS STEP...")?;
    let mut state = ReadState::empty();
    for step in args {
        state = apply_step(&state, Path::new(&blobs), &step)?;
    }
    let mut out = BufWriter::new(io::stdout().lock());
    write_ordinal_dump(&mut out, &state)?;
    writeln!(out, "checksum {}", state.checksum())?;
    out.flush()?;
    Ok(())
}

/// Applies one step of the driver protocol: `snapshot:<v>` loads a
/// snapshot, `delta:<a>-<b>` and `reversedelta:<a>-<b>` apply a delta.
fn apply_step(state: &ReadState, blobs: &Path, step: &str) -> Result<ReadState, Box<dyn Error>> {
    let (kind, versions) = step.split_once(':').ok_or("malformed step")?;
    let blob = BufReader::new(File::open(blobs.join(format!("{kind}-{versions}")))?);
    Ok(match kind {
        "snapshot" => ReadState::read_snapshot(blob)?,
        "delta" | "reversedelta" => state.apply_delta(blob)?,
        _ => return Err(format!("unknown step {step}").into()),
    })
}

/// Writes the ordinal dump: header tags, then each type (sorted by name)
/// with its schema and its records in ascending ordinal order.
fn write_ordinal_dump(out: &mut impl Write, state: &ReadState) -> io::Result<()> {
    writeln!(out, "#hollow-parity-dump v1 ordinal")?;
    let mut line = String::new();
    for (name, value) in state.header_tags() {
        line.clear();
        line.push_str("tag ");
        push_quoted(&mut line, name.encode_utf16());
        line.push(' ');
        push_quoted(&mut line, value.encode_utf16());
        writeln!(out, "{line}")?;
    }
    for t in state.types() {
        let populated = t.populated_ordinals();
        let max = populated.last().map_or(-1, i64::from);
        let kind = t.kind().to_string().to_ascii_uppercase();
        writeln!(
            out,
            "type {} {kind} count={} max={max} shards={}",
            t.name(),
            populated.len(),
            t.shard_count()
        )?;
        writeln!(out, "schema {}", canonical_schema(t.schema()))?;
        match t {
            TypeState::Object(objects) => {
                for ordinal in populated {
                    line.clear();
                    push_object(&mut line, objects, ordinal);
                    writeln!(out, "{ordinal}\t{line}")?;
                }
            }
            TypeState::List(lists) => {
                for list in lists.records() {
                    line.clear();
                    push_ordinals(&mut line, '[', list.iter(), ']');
                    writeln!(out, "{}\t{line}", list.ordinal())?;
                }
            }
            TypeState::Set(sets) => {
                for set in sets.records() {
                    line.clear();
                    push_ordinals(&mut line, '{', set.iter(), '}');
                    writeln!(out, "{}\t{line}", set.ordinal())?;
                }
            }
            TypeState::Map(maps) => {
                for map in maps.records() {
                    line.clear();
                    line.push('{');
                    for (i, (key, value)) in map.iter().enumerate() {
                        if i > 0 {
                            line.push(',');
                        }
                        write!(line, "{key}:{value}").unwrap();
                    }
                    line.push('}');
                    writeln!(out, "{}\t{line}", map.ordinal())?;
                }
            }
        }
    }
    Ok(())
}

/// Appends the fields of the object at `ordinal`, tab-separated, in schema
/// order: `~` for null, the value in the dump's canonical form otherwise.
fn push_object(line: &mut String, objects: &ObjectState, ordinal: Ordinal) {
    for field in 0..objects.schema().fields().len() {
        if field > 0 {
            line.push('\t');
        }
        match objects.read_value(ordinal, field) {
            None => line.push('~'),
            Some(FieldValue::Int(v)) => write!(line, "{v}").unwrap(),
            Some(FieldValue::Long(v)) => write!(line, "{v}").unwrap(),
            Some(FieldValue::Bool(v)) => write!(line, "{v}").unwrap(),
            Some(FieldValue::Float(v)) => write!(line, "f{:08x}", v.to_bits()).unwrap(),
            Some(FieldValue::Double(v)) => write!(line, "d{:016x}", v.to_bits()).unwrap(),
            Some(FieldValue::String(s)) => push_hollow_str(line, s),
            Some(FieldValue::Bytes(bytes)) => {
                line.push('x');
                for b in bytes {
                    write!(line, "{b:02x}").unwrap();
                }
            }
            Some(FieldValue::Ref(target)) => write!(line, "@{target}").unwrap(),
        }
    }
}

/// Appends `open`, the ordinals separated by commas, and `close`.
fn push_ordinals(
    line: &mut String,
    open: char,
    ordinals: impl Iterator<Item = Ordinal>,
    close: char,
) {
    line.push(open);
    for (i, ordinal) in ordinals.enumerate() {
        if i > 0 {
            line.push(',');
        }
        write!(line, "{ordinal}").unwrap();
    }
    line.push(close);
}

/// Appends a stored string, quoted: printable ASCII as is (in place, when
/// the whole string is ASCII), everything else as `\uXXXX` UTF-16 code
/// units, unpaired surrogates included.
fn push_hollow_str(line: &mut String, s: HollowStr<'_>) {
    match s.as_ascii_str() {
        Some(ascii) => push_quoted(line, ascii.encode_utf16()),
        None => push_quoted(line, s.code_units()),
    }
}

/// Appends UTF-16 code units as a quoted, pure-ASCII string.
fn push_quoted(line: &mut String, units: impl Iterator<Item = u16>) {
    line.push('"');
    for unit in units {
        match unit {
            0x22 | 0x5c => {
                line.push('\\');
                line.push(char::from(unit as u8));
            }
            0x20..0x7f => line.push(char::from(unit as u8)),
            _ => write!(line, "\\u{unit:04x}").unwrap(),
        }
    }
    line.push('"');
}

/// The canonical schema line of the dump format:
/// `OBJECT Movie pk(id) {id:LONG,title:REFERENCE(String)}`, `LIST L<E>`,
/// `SET S<E> hk(a,b)`, `MAP M<K,V> hk(a)`.
fn canonical_schema(schema: &Schema) -> String {
    let key = |paths: Option<&[String]>, label: &str| match paths {
        Some(paths) if !paths.is_empty() => format!(" {label}({})", paths.join(",")),
        _ => String::new(),
    };
    match schema {
        Schema::Object(object) => {
            let fields: Vec<String> = object
                .fields()
                .iter()
                .map(|f| {
                    let java = match f.field_type() {
                        FieldType::Int => "INT".to_owned(),
                        FieldType::Long => "LONG".to_owned(),
                        FieldType::Boolean => "BOOLEAN".to_owned(),
                        FieldType::Float => "FLOAT".to_owned(),
                        FieldType::Double => "DOUBLE".to_owned(),
                        FieldType::String => "STRING".to_owned(),
                        FieldType::Bytes => "BYTES".to_owned(),
                        FieldType::Reference(target) => format!("REFERENCE({target})"),
                    };
                    format!("{}:{java}", f.name())
                })
                .collect();
            format!(
                "OBJECT {}{} {{{}}}",
                object.name(),
                key(object.primary_key(), "pk"),
                fields.join(",")
            )
        }
        Schema::List(list) => format!("LIST {}<{}>", list.name(), list.element_type()),
        Schema::Set(set) => format!(
            "SET {}<{}>{}",
            set.name(),
            set.element_type(),
            key(set.hash_key(), "hk")
        ),
        Schema::Map(map) => format!(
            "MAP {}<{},{}>{}",
            map.name(),
            map.key_type(),
            map.value_type(),
            key(map.hash_key(), "hk")
        ),
    }
}
