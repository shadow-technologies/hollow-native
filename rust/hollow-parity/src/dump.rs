// SPDX-License-Identifier: Apache-2.0

//! `dump --blobs DIR --out DIR [--filter FILE] [--mode ordinal|logical|both]
//! [--api generated] STEP...`: applies the steps to one consumer-side
//! session and writes, after each, the parity suite's dumps of the state
//! (`parity/README.md`): the ordinal dump, the checksum dump and the
//! logical dump, byte for byte as the Java (`Dump.java`) and Go
//! (`godriver/dump.go`) drivers write them.
//!
//! A step that fails writes `step-<i>.error` and ends the command, which
//! still succeeds: the failure is the step's result.

use std::collections::HashMap;
use std::error::Error;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Write};
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::rc::Rc;

use hollow_native::read::{
    FieldValue, HollowStr, ObjectState, Ordinal, ReadOptions, ReadState, TypeFilter, TypeState,
};
use hollow_native::schema::{FieldType, Schema};

use crate::args::Args;

pub(crate) fn run(args: &Args) -> Result<(), Box<dyn Error>> {
    args.allow_only(&["blobs", "out", "filter", "mode", "api"])?;
    let blobs = Path::new(args.require("blobs")?);
    let out = Path::new(args.require("out")?);
    let mode = match args.get("mode").unwrap_or("both") {
        "both" => Mode {
            ordinal: true,
            logical: true,
        },
        "ordinal" => Mode {
            ordinal: true,
            logical: false,
        },
        "logical" => Mode {
            ordinal: false,
            logical: true,
        },
        other => return Err(format!("unknown --mode {other}").into()),
    };
    let generated = match args.get("api") {
        None => false,
        Some("generated") => true,
        Some(other) => return Err(format!("unknown --api {other}").into()),
    };
    let options = match args.get("filter") {
        None => ReadOptions::new(),
        Some(path) => ReadOptions::new().filter(load_filter(Path::new(path))?),
    };
    fs::create_dir_all(out)?;
    let session = Session { blobs, options };
    for (i, step) in args.positional().iter().enumerate() {
        let result = if generated {
            Err("the generated API (--api generated) is not implemented yet".to_owned())
        } else {
            session.apply(step)
        };
        let state = match result {
            Ok(state) => state,
            Err(message) => {
                fs::write(out.join(format!("step-{i}.error")), message)?;
                return Ok(());
            }
        };
        if mode.ordinal {
            write_file(&out.join(format!("step-{i}.ordinal.dump")), |w| {
                write_ordinal(w, &state)
            })?;
            write_file(&out.join(format!("step-{i}.checksum.dump")), |w| {
                writeln!(w, "#hollow-parity-dump v1 checksum")?;
                writeln!(w, "checksum {}", state.checksum())
            })?;
        }
        if mode.logical {
            write_file(&out.join(format!("step-{i}.logical.dump")), |w| {
                Logical::new(&state).write(w)
            })?;
        }
    }
    Ok(())
}

/// Which dumps to write after each step.
struct Mode {
    /// The ordinal and checksum dumps.
    ordinal: bool,
    logical: bool,
}

/// A consumer-side session over a blob directory, driven by the protocol's
/// steps.
struct Session<'a> {
    blobs: &'a Path,
    options: ReadOptions,
}

impl Session<'_> {
    /// Applies one step and returns the state it leads to, or why it
    /// failed. A panic of the library is the step's failure too.
    fn apply(&self, step: &str) -> Result<ReadState, String> {
        let (kind, arg) = step
            .split_once(':')
            .ok_or_else(|| format!("malformed step {step:?}"))?;
        match kind {
            "snapshot" => {
                let path = self.blobs.join(format!("snapshot-{arg}"));
                let file =
                    File::open(&path).map_err(|e| format!("open {}: {e}", path.display()))?;
                let reader = BufReader::with_capacity(1 << 16, file);
                catch_panic(|| self.options.read_snapshot(reader))?
                    .map_err(|e| format!("read {}: {e}", path.display()))
            }
            "delta" | "reversedelta" | "refresh" => Err(format!(
                "step {step}: {kind} steps are not implemented yet by the Rust driver"
            )),
            _ => Err(format!("unknown step {step:?}")),
        }
    }
}

/// Runs `f`, turning a panic into an error that says where it happened.
fn catch_panic<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    panic::catch_unwind(AssertUnwindSafe(f)).map_err(|payload| {
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown panic".to_owned());
        format!("panic: {message}")
    })
}

/// Creates `path` and writes it with `write`; a panic while reading the
/// state is an error.
fn write_file(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
) -> Result<(), Box<dyn Error>> {
    let mut w = BufWriter::with_capacity(1 << 16, File::create(path)?);
    catch_panic(|| write(&mut w)).map_err(|e| format!("{}: {e}", path.display()))??;
    w.into_inner().map_err(io::IntoInnerError::into_error)?;
    Ok(())
}

/// The ordinal dump: header tags, then every type, sorted by name, with its
/// schema and its records in ascending ordinal order.
fn write_ordinal(w: &mut impl Write, state: &ReadState) -> io::Result<()> {
    writeln!(w, "#hollow-parity-dump v1 ordinal")?;
    let mut line = String::new();
    // Java sorts the tags in a TreeMap: by UTF-16 code units.
    let mut tags: Vec<(&String, &String)> = state.header_tags().iter().collect();
    tags.sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
    for (name, value) in tags {
        line.clear();
        line.push_str("tag ");
        push_quoted(&mut line, name.encode_utf16());
        line.push(' ');
        push_quoted(&mut line, value.encode_utf16());
        writeln!(w, "{line}")?;
    }
    for t in state.types() {
        let populated = t.populated_ordinals();
        let max = populated.last().map_or(-1, i64::from);
        writeln!(
            w,
            "type {} {} count={} max={max} shards={}",
            t.name(),
            kind_name(t),
            populated.len(),
            t.shard_count()
        )?;
        writeln!(w, "schema {}", schema_line(t.schema()))?;
        let mut record = |ordinal: Ordinal, line: &mut String| -> io::Result<()> {
            write!(w, "{ordinal}\t")?;
            line.push('\n');
            w.write_all(line.as_bytes())
        };
        match t {
            TypeState::Object(objects) => {
                for ordinal in populated {
                    line.clear();
                    for field in 0..objects.schema().fields().len() {
                        if field > 0 {
                            line.push('\t');
                        }
                        push_field(&mut line, objects, ordinal, field, |line, target| {
                            write!(line, "@{target}").unwrap();
                        });
                    }
                    record(ordinal, &mut line)?;
                }
            }
            TypeState::List(lists) => {
                for list in lists.records() {
                    line.clear();
                    push_ordinals(&mut line, '[', list.iter(), ']');
                    record(list.ordinal(), &mut line)?;
                }
            }
            TypeState::Set(sets) => {
                for set in sets.records() {
                    line.clear();
                    push_ordinals(&mut line, '{', set.iter(), '}');
                    record(set.ordinal(), &mut line)?;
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
                    record(map.ordinal(), &mut line)?;
                }
            }
        }
    }
    Ok(())
}

/// The kind of a type as the dumps name it: Java's `SchemaType`.
fn kind_name(t: &TypeState) -> String {
    t.kind().to_string().to_ascii_uppercase()
}

/// Appends field `field` of the object at `ordinal`: `~` for null, the
/// value in the dump's canonical form otherwise, and a reference through
/// `push_ref`.
fn push_field(
    line: &mut String,
    objects: &ObjectState,
    ordinal: Ordinal,
    field: usize,
    push_ref: impl FnOnce(&mut String, Ordinal),
) {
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
        Some(FieldValue::Ref(target)) => push_ref(line, target),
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

/// Appends a stored string, quoted: printable ASCII as is, everything else
/// as `\uXXXX` UTF-16 code units, unpaired surrogates included.
fn push_hollow_str(line: &mut String, s: HollowStr<'_>) {
    match s.as_ascii_str() {
        Some(ascii) => push_quoted(line, ascii.encode_utf16()),
        None => push_quoted(line, s.code_units()),
    }
}

/// Appends UTF-16 code units as a quoted, pure-ASCII string (Java's
/// `Json.quote`): `"` and `\` escaped with a backslash, printable ASCII as
/// is, any other unit as `\u` and four lower-case hex digits.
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

/// The canonical schema line of the dumps:
/// `OBJECT Movie pk(id) {id:LONG,title:REFERENCE(String)}`, `LIST L<E>`,
/// `SET S<E> hk(a,b)`, `MAP M<K,V> hk(a)`.
fn schema_line(schema: &Schema) -> String {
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

/// The logical dump: every record rendered with its references inlined,
/// so that the text is independent of ordinal assignment.
struct Logical<'s> {
    state: &'s ReadState,
    /// Each type's renderings so far, by ordinal.
    memo: HashMap<&'s str, Vec<Option<Rc<str>>>>,
}

impl<'s> Logical<'s> {
    fn new(state: &'s ReadState) -> Self {
        Logical {
            state,
            memo: HashMap::new(),
        }
    }

    fn write(&mut self, w: &mut impl Write) -> io::Result<()> {
        writeln!(w, "#hollow-parity-dump v1 logical")?;
        let state = self.state;
        for t in state.types() {
            let mut rendered: Vec<Rc<str>> = t
                .populated_ordinals()
                .iter()
                .map(|ordinal| self.render(t, ordinal))
                .collect();
            rendered.sort_unstable();
            writeln!(
                w,
                "type {} {} count={}",
                t.name(),
                kind_name(t),
                rendered.len()
            )?;
            writeln!(w, "schema {}", schema_line(t.schema()))?;
            for r in &rendered {
                w.write_all(r.as_bytes())?;
                w.write_all(b"\n")?;
            }
        }
        Ok(())
    }

    /// The rendering of the record at `ordinal` of `t`, made once.
    fn render(&mut self, t: &'s TypeState, ordinal: Ordinal) -> Rc<str> {
        let index = ordinal as usize;
        if let Some(Some(done)) = self.memo.get(t.name()).and_then(|m| m.get(index)) {
            return Rc::clone(done);
        }
        let mut out = String::new();
        match t {
            TypeState::Object(objects) => {
                out.push('(');
                for (field, f) in objects.schema().fields().iter().enumerate() {
                    if field > 0 {
                        out.push(',');
                    }
                    let target_type = f.field_type().referenced_type().unwrap_or_default();
                    push_field(&mut out, objects, ordinal, field, |out, target| {
                        out.push_str(&self.render_ref(target_type, target));
                    });
                }
                out.push(')');
            }
            TypeState::List(lists) => {
                let element = lists.schema().element_type();
                out.push('[');
                if let Some(list) = lists.record(ordinal) {
                    for (i, e) in list.iter().enumerate() {
                        if i > 0 {
                            out.push(',');
                        }
                        out.push_str(&self.render_ref(element, e));
                    }
                }
                out.push(']');
            }
            TypeState::Set(sets) => {
                let element = sets.schema().element_type();
                let mut parts: Vec<Rc<str>> = sets
                    .record(ordinal)
                    .into_iter()
                    .flatten()
                    .map(|e| self.render_ref(element, e))
                    .collect();
                parts.sort_unstable();
                push_joined(&mut out, '{', parts.iter().map(|p| &**p), '}');
            }
            TypeState::Map(maps) => {
                let schema = maps.schema();
                let mut parts: Vec<String> = maps
                    .record(ordinal)
                    .into_iter()
                    .flatten()
                    .map(|(k, v)| {
                        format!(
                            "{}={}",
                            self.render_ref(schema.key_type(), k),
                            self.render_ref(schema.value_type(), v)
                        )
                    })
                    .collect();
                parts.sort_unstable();
                push_joined(&mut out, '{', parts.iter().map(String::as_str), '}');
            }
        }
        let out: Rc<str> = out.into();
        let memo = self.memo.entry(t.name()).or_default();
        if memo.len() <= index {
            memo.resize(index + 1, None);
        }
        memo[index] = Some(Rc::clone(&out));
        out
    }

    /// The rendering of the record at `ordinal` of the type named
    /// `type_name`, or `?<type>` when the state does not hold the type (a
    /// filter left it out).
    fn render_ref(&mut self, type_name: &str, ordinal: Ordinal) -> Rc<str> {
        match self.state.type_state(type_name) {
            Some(t) => self.render(t, ordinal),
            None => format!("?{type_name}").into(),
        }
    }
}

/// Appends `open`, the parts separated by commas, and `close`.
fn push_joined<'p>(
    out: &mut String,
    open: char,
    parts: impl Iterator<Item = &'p str>,
    close: char,
) {
    out.push(open);
    for (i, part) in parts.enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(part);
    }
    out.push(close);
}

/// Reads a filter file, `{"rules": [{"op": ..., "type": ..., "field":
/// ...}]}`, into Hollow's type filter, applying the rules in order.
fn load_filter(path: &Path) -> Result<TypeFilter, Box<dyn Error>> {
    let text = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let rules = filter_rules(&text).map_err(|e| format!("filter {}: {e}", path.display()))?;
    let mut filter = TypeFilter::new();
    for rule in rules {
        // An absent, null or empty field names none, as in the Go driver.
        let field = rule.field.as_deref().filter(|f| !f.is_empty());
        let ty = rule.type_name.as_deref().unwrap_or_default();
        filter = match (rule.op.as_str(), field) {
            ("includeAll", _) => filter.include_all(),
            ("excludeAll", _) => filter.exclude_all(),
            ("include", None) => filter.include(ty),
            ("include", Some(f)) => filter.include_field(ty, f),
            ("includeRecursive", None) => filter.include_recursive(ty),
            ("includeRecursive", Some(f)) => filter.include_field_recursive(ty, f),
            ("exclude", None) => filter.exclude(ty),
            ("exclude", Some(f)) => filter.exclude_field(ty, f),
            ("excludeRecursive", None) => filter.exclude_recursive(ty),
            ("excludeRecursive", Some(f)) => filter.exclude_field_recursive(ty, f),
            (op, _) => return Err(format!("unknown filter op {op:?}").into()),
        };
    }
    Ok(filter)
}

/// One rule of a filter file.
#[derive(Debug, Default, PartialEq)]
struct FilterRule {
    op: String,
    type_name: Option<String>,
    field: Option<String>,
}

/// The rules of a filter file, in order.
///
/// TEMPORARY: a minimal reader of the filter file's JSON, until the
/// driver's general JSON parser (`json.rs`, on another branch) arrives;
/// then this function becomes a few lines over it.
fn filter_rules(text: &str) -> Result<Vec<FilterRule>, String> {
    let mut p = MiniJson {
        bytes: text.as_bytes(),
        pos: 0,
    };
    let value = p.value()?;
    p.skip_ws();
    if p.pos != p.bytes.len() {
        return Err("trailing data after the JSON value".into());
    }
    let Json::Object(members) = value else {
        return Err("not a JSON object".into());
    };
    let Some(Json::Array(rules)) = members
        .into_iter()
        .find(|(k, _)| k == "rules")
        .map(|(_, v)| v)
    else {
        return Err("no \"rules\" array".into());
    };
    let string = |v: Json| match v {
        Json::String(s) => Ok(Some(s)),
        Json::Null => Ok(None),
        _ => Err("a rule's op, type and field are strings".to_owned()),
    };
    let mut out = Vec::with_capacity(rules.len());
    for rule in rules {
        let Json::Object(members) = rule else {
            return Err("a rule is not an object".into());
        };
        let mut r = FilterRule::default();
        for (key, value) in members {
            match key.as_str() {
                "op" => r.op = string(value)?.unwrap_or_default(),
                "type" => r.type_name = string(value)?,
                "field" => r.field = string(value)?,
                _ => {}
            }
        }
        out.push(r);
    }
    Ok(out)
}

/// A JSON value, as the temporary filter reader needs it.
enum Json {
    Null,
    Other,
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

/// TEMPORARY: a minimal recursive-descent JSON reader for the filter file
/// (see [`filter_rules`]).
struct MiniJson<'t> {
    bytes: &'t [u8],
    pos: usize,
}

impl MiniJson<'_> {
    fn skip_ws(&mut self) {
        while self
            .bytes
            .get(self.pos)
            .is_some_and(u8::is_ascii_whitespace)
        {
            self.pos += 1;
        }
    }

    fn eat(&mut self, b: u8) -> bool {
        self.skip_ws();
        let found = self.bytes.get(self.pos) == Some(&b);
        if found {
            self.pos += 1;
        }
        found
    }

    fn value(&mut self) -> Result<Json, String> {
        self.skip_ws();
        match self.bytes.get(self.pos) {
            Some(b'{') => {
                self.pos += 1;
                let mut members = Vec::new();
                if self.eat(b'}') {
                    return Ok(Json::Object(members));
                }
                loop {
                    self.skip_ws();
                    let Json::String(key) = self.value()? else {
                        return Err(format!("expected a member name at byte {}", self.pos));
                    };
                    if !self.eat(b':') {
                        return Err(format!("expected ':' at byte {}", self.pos));
                    }
                    members.push((key, self.value()?));
                    if self.eat(b'}') {
                        return Ok(Json::Object(members));
                    }
                    if !self.eat(b',') {
                        return Err(format!("expected ',' or '}}' at byte {}", self.pos));
                    }
                }
            }
            Some(b'[') => {
                self.pos += 1;
                let mut items = Vec::new();
                if self.eat(b']') {
                    return Ok(Json::Array(items));
                }
                loop {
                    items.push(self.value()?);
                    if self.eat(b']') {
                        return Ok(Json::Array(items));
                    }
                    if !self.eat(b',') {
                        return Err(format!("expected ',' or ']' at byte {}", self.pos));
                    }
                }
            }
            Some(b'"') => self.string().map(Json::String),
            Some(_) => {
                // A number, true, false or null: the filter reader needs
                // only to tell null apart.
                let start = self.pos;
                while self
                    .bytes
                    .get(self.pos)
                    .is_some_and(|b| b.is_ascii_alphanumeric() || b"+-.".contains(b))
                {
                    self.pos += 1;
                }
                match &self.bytes[start..self.pos] {
                    b"null" => Ok(Json::Null),
                    b"" => Err(format!("unexpected byte at {start}")),
                    _ => Ok(Json::Other),
                }
            }
            None => Err("unexpected end of JSON".into()),
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.pos += 1;
        let mut units: Vec<u16> = Vec::new();
        let mut out = String::new();
        loop {
            let rest = &self.bytes[self.pos..];
            let Some(&b) = rest.first() else {
                return Err("unterminated string".into());
            };
            if b != b'\\' && !units.is_empty() {
                out.push_str(&String::from_utf16_lossy(&units));
                units.clear();
            }
            match b {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    let escape = rest.get(1).ok_or("unterminated escape")?;
                    self.pos += 2;
                    let c = match escape {
                        b'u' => {
                            let hex = self
                                .bytes
                                .get(self.pos..self.pos + 4)
                                .and_then(|h| std::str::from_utf8(h).ok())
                                .and_then(|h| u16::from_str_radix(h, 16).ok())
                                .ok_or("bad \\u escape")?;
                            self.pos += 4;
                            units.push(hex);
                            continue;
                        }
                        b'n' => '\n',
                        b't' => '\t',
                        b'r' => '\r',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        &other => char::from(other),
                    };
                    out.push_str(&String::from_utf16_lossy(&units));
                    units.clear();
                    out.push(c);
                }
                _ => {
                    // Copy the run of plain bytes, which is valid UTF-8:
                    // the text came from a str.
                    let n = rest
                        .iter()
                        .position(|&b| b == b'"' || b == b'\\')
                        .unwrap_or(rest.len());
                    out.push_str(std::str::from_utf8(&rest[..n]).map_err(|e| e.to_string())?);
                    self.pos += n;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// The name of a dump or error file.
    fn step_file(dir: &Path, i: usize, kind: &str) -> PathBuf {
        dir.join(format!("step-{i}.{kind}"))
    }

    #[test]
    fn reads_filter_rules() {
        let rules = filter_rules(
            r#" {"rules": [ {"op": "excludeAll"}, {"op":"include","type":"Mov\u0069e","field":null},
                {"op": "excludeRecursive", "type": "A", "field": "b\"c", "extra": [1, -2.5e3, true]} ],
                "other": {}} "#,
        )
        .unwrap();
        assert_eq!(
            rules,
            [
                FilterRule {
                    op: "excludeAll".into(),
                    ..FilterRule::default()
                },
                FilterRule {
                    op: "include".into(),
                    type_name: Some("Movie".into()),
                    field: None
                },
                FilterRule {
                    op: "excludeRecursive".into(),
                    type_name: Some("A".into()),
                    field: Some("b\"c".into())
                },
            ]
        );
        assert_eq!(
            filter_rules(r#"{"rules":[{"op":"x","type":"\ud83d\ude00é\n"}]}"#).unwrap()[0]
                .type_name,
            Some("😀é\n".into())
        );
        for bad in [
            "",
            "[]",
            "{\"rules\": 1}",
            "{\"rules\": [1]}",
            "{\"rules\": [",
            "{} x",
            "{\"a\" 1}",
        ] {
            assert!(filter_rules(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn quotes_as_java_does() {
        let mut line = String::new();
        push_quoted(&mut line, "a\"b\\c\u{7f}\u{1f}é😀".encode_utf16());
        assert_eq!(line, r#""a\"b\\c\u007f\u001f\u00e9\ud83d\ude00""#);
    }

    /// Every step leaves its dumps or an error file: a step kind not
    /// implemented yet fails cleanly, and ends the command.
    #[test]
    fn unimplemented_steps_write_an_error_file() {
        let dir =
            std::env::temp_dir().join(format!("hollow-parity-dump-test-{}", std::process::id()));
        let blobs = dir.join("blobs");
        let out = dir.join("out");
        fs::create_dir_all(&blobs).unwrap();
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../hollow-native/tests/data");
        fs::copy(
            data.join("edge-dedup-snapshot-1.blob"),
            blobs.join("snapshot-1"),
        )
        .unwrap();
        let args = Args::parse(
            [
                "--blobs",
                blobs.to_str().unwrap(),
                "--out",
                out.to_str().unwrap(),
                "snapshot:1",
                "delta:1-2",
                "snapshot:1",
            ]
            .map(String::from),
        )
        .unwrap();
        run(&args).unwrap();
        for kind in ["ordinal.dump", "checksum.dump", "logical.dump"] {
            assert!(step_file(&out, 0, kind).exists(), "{kind}");
        }
        let error = fs::read_to_string(step_file(&out, 1, "error")).unwrap();
        assert!(error.contains("not implemented yet"), "{error}");
        assert!(!step_file(&out, 2, "ordinal.dump").exists());
        let checksum = fs::read_to_string(step_file(&out, 0, "checksum.dump")).unwrap();
        assert_eq!(
            checksum,
            "#hollow-parity-dump v1 checksum\nchecksum -1941499162\n"
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
