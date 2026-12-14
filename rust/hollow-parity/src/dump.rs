// SPDX-License-Identifier: Apache-2.0

//! `dump --blobs DIR --out DIR [--filter FILE] [--mode ordinal|logical|both]
//! [--api generated] STEP...`: applies the steps to one consumer-side
//! session and writes, after each, the parity suite's dumps of the state
//! (`parity/README.md`): the ordinal dump, the checksum dump and the
//! logical dump, byte for byte as the Java (`Dump.java`) and Go
//! (`godriver/dump.go`) drivers write them.
//!
//! A step that fails writes `step-<i>.error` and ends the command, which
//! still succeeds when the library refused the step with an error: the
//! failure is the step's result. When the library panicked, the command
//! fails too (after writing the error file): a panic is a defect, and must
//! never pass for a refusal where the reference implementation refuses the
//! same blob.
//!
//! With `--api generated`, [`crate::generated`] builds a program around the
//! typed API `hollow_native::codegen` generates for the data model, and that
//! program runs this command again through [`run_with`], with its records
//! read through the generated handles ([`GeneratedApi`]).

use std::collections::HashMap;
use std::error::Error;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Write};
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use hollow_native::consumer::{Consumer, FilesystemRetriever, RefreshListener};
use hollow_native::read::{
    FieldValue, HollowStr, ObjectState, Ordinal, ReadOptions, ReadState, TypeFilter, TypeState,
};
use hollow_native::schema::{FieldType, Schema};

use crate::args::Args;
use crate::filter::{Filter, FilterOp};
use crate::genapi::GeneratedApi;

pub(crate) fn run(args: &Args) -> Result<(), Box<dyn Error>> {
    match args.get("api") {
        None => run_with(args, None),
        Some("generated") => crate::generated::run(args),
        Some(other) => Err(format!("unknown --api {other}").into()),
    }
}

/// The dump command, reading the ordinal dump's records through `api` when
/// one is given (the generated-API program), with the generic API
/// otherwise.
pub(crate) fn run_with(args: &Args, api: Option<&dyn GeneratedApi>) -> Result<(), Box<dyn Error>> {
    args.allow_only(&["blobs", "out", "filter", "mode"])?;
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
    let options = match args.get("filter") {
        None => ReadOptions::new(),
        Some(path) => ReadOptions::new().filter(load_filter(Path::new(path))?),
    };
    fs::create_dir_all(out)?;
    let mut session = Session::new(blobs, options);
    for (i, step) in args.positional().iter().enumerate() {
        let state = match session.apply(step) {
            Ok(state) => state,
            Err(err) => return step_failed(out, i, step, err),
        };
        if mode.ordinal {
            let consumer = session.consumer_lines();
            write_file(&out.join(format!("step-{i}.ordinal.dump")), |w| {
                write_ordinal(w, &state, consumer.as_ref(), api)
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

/// Why a step failed.
#[derive(Debug)]
pub(crate) enum StepError {
    /// The library refused the step with an error, or the step cannot run
    /// (a missing blob, a malformed step): the step's result.
    Refused(String),
    /// The library panicked: a defect, never a result.
    Panicked(String),
}

impl From<String> for StepError {
    fn from(message: String) -> StepError {
        StepError::Refused(message)
    }
}

impl std::fmt::Display for StepError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StepError::Refused(message) => f.write_str(message),
            StepError::Panicked(message) => write!(f, "panic: {message}"),
        }
    }
}

/// Ends the command after step `i` failed: writes `step-<i>.error`, and
/// fails the command when the library panicked.
fn step_failed(out: &Path, i: usize, step: &str, err: StepError) -> Result<(), Box<dyn Error>> {
    fs::write(out.join(format!("step-{i}.error")), err.to_string())?;
    match err {
        StepError::Refused(_) => Ok(()),
        StepError::Panicked(message) => {
            Err(format!("step {i} ({step}): the library panicked: {message}").into())
        }
    }
}

/// Which dumps to write after each step.
struct Mode {
    /// The ordinal and checksum dumps.
    ordinal: bool,
    logical: bool,
}

/// A consumer-side session over a blob directory, driven by the protocol's
/// steps, as the Java (`Session.java`) and Go (`godriver/session.go`)
/// drivers run them: `snapshot:` and the delta steps after it use the
/// blob reader API on one state; `refresh:` steps move a consumer (created
/// by the first of them, reading the directory through a
/// `FilesystemRetriever`, with the session's filter) with its own update
/// planning. The two are separate: a refresh starts from the consumer's
/// version, whatever reader steps came between, and a delta step applies
/// to the state of the last `snapshot:` step.
pub(crate) struct Session<'a> {
    blobs: &'a Path,
    options: ReadOptions,
    /// The state of the last `snapshot:` step and the deltas after it.
    state: Option<ReadState>,
    /// The consumer of `refresh:` steps, once one ran.
    consumer: Option<Consumer>,
    /// Records the transitions of the refresh in progress.
    recorder: Arc<Transitions>,
    /// The transitions of the latest refresh step, as the dump writes them
    /// (`snapshot:1`, `delta:2`).
    transitions: Vec<String>,
}

/// Records the blobs a refresh applies.
#[derive(Default)]
struct Transitions(Mutex<Vec<String>>);

impl Transitions {
    fn record(&self, transition: String) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(transition);
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl RefreshListener for Transitions {
    fn snapshot_applied(&self, version: i64, _: &ReadState) {
        self.record(format!("snapshot:{version}"));
    }

    fn delta_applied(&self, _: i64, to: i64, _: &ReadState) {
        self.record(format!("delta:{to}"));
    }
}

/// What the ordinal dump says of the consumer: its version and the
/// transitions of the latest refresh step.
pub(crate) struct ConsumerLines {
    pub(crate) version: i64,
    pub(crate) transitions: Vec<String>,
}

impl<'a> Session<'a> {
    /// A session over the blobs in `blobs`, reading with `options` (the
    /// filter of every state, read or refreshed).
    pub(crate) fn new(blobs: &'a Path, options: ReadOptions) -> Session<'a> {
        Session {
            blobs,
            options,
            state: None,
            consumer: None,
            recorder: Arc::default(),
            transitions: Vec::new(),
        }
    }

    /// Applies one step and returns the state it leads to, or why it
    /// failed; a panic of the library is a [`StepError::Panicked`]. A failed
    /// step leaves the session's state as it was.
    pub(crate) fn apply(&mut self, step: &str) -> Result<ReadState, StepError> {
        let (kind, arg) = step
            .split_once(':')
            .ok_or_else(|| format!("malformed step {step:?}"))?;
        let next = match kind {
            "snapshot" => {
                let reader = self.open(&format!("snapshot-{arg}"))?;
                catch_panic(|| self.options.read_snapshot(reader))?
                    .map_err(|e| format!("read snapshot-{arg}: {e}"))?
            }
            "delta" | "reversedelta" => {
                // As the Java driver: deltas apply to the state of a
                // snapshot step.
                let state = self
                    .state
                    .as_ref()
                    .ok_or_else(|| format!("{kind} step before any snapshot"))?;
                let reader = self.open(&format!("{kind}-{arg}"))?;
                catch_panic(|| state.apply_delta(reader))?
                    .map_err(|e| format!("apply {kind}-{arg}: {e}"))?
            }
            "refresh" => {
                let version: i64 = arg
                    .parse()
                    .map_err(|e| format!("refresh step {step:?}: {e}"))?;
                return self.refresh(version);
            }
            _ => return Err(format!("unknown step {step:?}").into()),
        };
        self.state = Some(next.clone());
        Ok(next)
    }

    /// Moves the consumer to `version`, creating it first if no refresh
    /// step ran yet, and returns the state it publishes.
    fn refresh(&mut self, version: i64) -> Result<ReadState, StepError> {
        let (blobs, options, recorder) = (self.blobs, &self.options, &self.recorder);
        let consumer = self.consumer.get_or_insert_with(|| {
            Consumer::builder(FilesystemRetriever::new(blobs))
                .read_options(options.clone())
                .listener(Arc::clone(recorder))
                .build()
        });
        let result = catch_panic(|| consumer.refresh_to(version));
        self.transitions = self.recorder.take();
        let bundle = result?.map_err(|e| format!("refresh to version {version}: {e}"))?;
        Ok(bundle.state().clone())
    }

    /// Checks a single transition without cloning the listener's log into
    /// the measured allocation count.
    pub(crate) fn refreshed_to(&self, version: i64, transition: &str) -> bool {
        self.consumer.as_ref().and_then(|c| c.current().version()) == Some(version)
            && self.transitions == [transition]
    }

    /// The consumer's version and the transitions of the latest refresh
    /// step, once a refresh step has run (and left the consumer at a
    /// version): what the ordinal dumps of every later step start with, as
    /// in the Java and Go drivers.
    pub(crate) fn consumer_lines(&self) -> Option<ConsumerLines> {
        Some(ConsumerLines {
            version: self.consumer.as_ref()?.current().version()?,
            transitions: self.transitions.clone(),
        })
    }

    /// Opens blob `name` of the blob directory, buffered.
    fn open(&self, name: &str) -> Result<BufReader<File>, String> {
        let path = self.blobs.join(name);
        let file = File::open(&path).map_err(|e| format!("open {}: {e}", path.display()))?;
        Ok(BufReader::with_capacity(1 << 16, file))
    }
}

/// Runs `f`, turning a panic into a [`StepError::Panicked`] with its
/// message.
fn catch_panic<T>(f: impl FnOnce() -> T) -> Result<T, StepError> {
    panic::catch_unwind(AssertUnwindSafe(f)).map_err(|payload| {
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown panic".to_owned());
        StepError::Panicked(message)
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
fn write_ordinal(
    w: &mut impl Write,
    state: &ReadState,
    consumer: Option<&ConsumerLines>,
    api: Option<&dyn GeneratedApi>,
) -> io::Result<()> {
    writeln!(w, "#hollow-parity-dump v1 ordinal")?;
    if let Some(consumer) = consumer {
        writeln!(w, "version {}", consumer.version)?;
        writeln!(w, "transitions {}", consumer.transitions.join(","))?;
    }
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
        if let Some(api) = api {
            let mut written = Ok(());
            let known = api.records(state, t, &mut |ordinal, record| {
                if written.is_ok() {
                    written = writeln!(w, "{ordinal}\t{record}");
                }
            });
            written?;
            if !known {
                writeln!(w, "!type {} is not in the generated API", t.name())?;
            }
            continue;
        }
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
                            crate::genapi::push_ref(line, Some(target));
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
    use crate::genapi::{
        push_bool, push_bytes, push_double, push_float, push_int, push_long, push_str,
    };
    match objects.read_value(ordinal, field) {
        None => line.push('~'),
        Some(FieldValue::Int(v)) => push_int(line, Some(v)),
        Some(FieldValue::Long(v)) => push_long(line, Some(v)),
        Some(FieldValue::Bool(v)) => push_bool(line, Some(v)),
        Some(FieldValue::Float(v)) => push_float(line, Some(v)),
        Some(FieldValue::Double(v)) => push_double(line, Some(v)),
        Some(FieldValue::String(s)) => push_str(line, Some(s)),
        Some(FieldValue::Bytes(bytes)) => push_bytes(line, Some(bytes)),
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
pub(crate) fn push_hollow_str(line: &mut String, s: HollowStr<'_>) {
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
pub(crate) fn load_filter(path: &Path) -> Result<TypeFilter, Box<dyn Error>> {
    let rules = Filter::load(path)?.rules;
    let mut filter = TypeFilter::new();
    for rule in rules {
        // An absent, null or empty field names none, as in the Go driver.
        let field = rule.field.as_deref().filter(|f| !f.is_empty());
        let ty = rule.type_name.as_deref().unwrap_or_default();
        filter = match (rule.op, field) {
            (FilterOp::IncludeAll, _) => filter.include_all(),
            (FilterOp::ExcludeAll, _) => filter.exclude_all(),
            (FilterOp::Include, None) => filter.include(ty),
            (FilterOp::Include, Some(f)) => filter.include_field(ty, f),
            (FilterOp::IncludeRecursive, None) => filter.include_recursive(ty),
            (FilterOp::IncludeRecursive, Some(f)) => filter.include_field_recursive(ty, f),
            (FilterOp::Exclude, None) => filter.exclude(ty),
            (FilterOp::Exclude, Some(f)) => filter.exclude_field(ty, f),
            (FilterOp::ExcludeRecursive, None) => filter.exclude_recursive(ty),
            (FilterOp::ExcludeRecursive, Some(f)) => filter.exclude_field_recursive(ty, f),
        };
    }
    Ok(filter)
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
    fn quotes_as_java_does() {
        let mut line = String::new();
        push_quoted(&mut line, "a\"b\\c\u{7f}\u{1f}é😀".encode_utf16());
        assert_eq!(line, r#""a\"b\\c\u007f\u001f\u00e9\ud83d\ude00""#);
    }

    /// Runs `dump` with `steps` over a directory holding the edge-dedup
    /// snapshot, delta and reverse delta, and returns the output directory.
    fn dump_edge_dedup(test: &str, steps: &[&str]) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hollow-parity-dump-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let blobs = dir.join("blobs");
        let out = dir.join("out");
        fs::create_dir_all(&blobs).unwrap();
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../hollow-native/tests/data");
        for blob in ["snapshot-1", "delta-1-2", "reversedelta-2-1"] {
            fs::copy(
                data.join(format!("edge-dedup-{blob}.blob")),
                blobs.join(blob),
            )
            .unwrap();
        }
        let mut argv = vec![
            "--blobs".to_owned(),
            blobs.to_str().unwrap().to_owned(),
            "--out".to_owned(),
            out.to_str().unwrap().to_owned(),
        ];
        argv.extend(steps.iter().map(|s| (*s).to_owned()));
        run(&Args::parse(argv).unwrap()).unwrap();
        out
    }

    /// A step the library refuses is the step's result: the command
    /// succeeds. A panic writes the error file too, but fails the command:
    /// the harness passes a check where both sides refused a step, and a
    /// panic must not pass for Java's refusal.
    #[test]
    fn a_panic_fails_the_command() {
        let out =
            std::env::temp_dir().join(format!("hollow-parity-dump-panic-{}", std::process::id()));
        fs::create_dir_all(&out).unwrap();
        let refused = StepError::Refused("corrupt".into());
        assert!(step_failed(&out, 0, "snapshot:1", refused).is_ok());
        let panicked = catch_panic(|| panic!("index out of bounds")).unwrap_err();
        let err = step_failed(&out, 1, "delta:1-2", panicked).unwrap_err();
        assert!(err.to_string().contains("index out of bounds"), "{err}");
        assert_eq!(
            fs::read_to_string(step_file(&out, 1, "error")).unwrap(),
            "panic: index out of bounds"
        );
        assert_eq!(
            fs::read_to_string(step_file(&out, 0, "error")).unwrap(),
            "corrupt"
        );
        fs::remove_dir_all(&out).unwrap();
    }

    /// Every step leaves its dumps or an error file; a failed step ends the
    /// command. Deltas and reverse deltas apply to the session's state.
    #[test]
    fn steps_write_dumps_or_an_error_file() {
        let out = dump_edge_dedup(
            "steps",
            &[
                "snapshot:1",
                "delta:1-2",
                "reversedelta:2-1",
                "delta:2-3",
                "snapshot:1",
            ],
        );
        for i in 0..3 {
            for kind in ["ordinal.dump", "checksum.dump", "logical.dump"] {
                assert!(step_file(&out, i, kind).exists(), "step {i} {kind}");
            }
        }
        let checksum = |i| fs::read_to_string(step_file(&out, i, "checksum.dump")).unwrap();
        assert_eq!(
            checksum(0),
            "#hollow-parity-dump v1 checksum\nchecksum -1941499162\n"
        );
        assert_ne!(checksum(1), checksum(0));
        assert_eq!(checksum(2), checksum(0), "the reverse delta leads back");
        let error = fs::read_to_string(step_file(&out, 3, "error")).unwrap();
        assert!(error.contains("delta-2-3"), "{error}");
        assert!(!step_file(&out, 4, "ordinal.dump").exists());
        fs::remove_dir_all(out.parent().unwrap()).unwrap();
    }

    /// Refresh steps move one consumer, which plans its own transitions:
    /// the ordinal dumps of every step from the first refresh on carry the
    /// consumer's version and the latest refresh's transitions, as the Java
    /// and Go drivers write them, and a refresh reaches the state the
    /// reader steps reach.
    #[test]
    fn refresh_steps_report_the_consumers_version_and_transitions() {
        let out = dump_edge_dedup(
            "refresh-steps",
            &[
                "snapshot:1",
                "refresh:2",
                "refresh:1",
                "delta:1-2",
                "refresh:7",
            ],
        );
        let ordinal = |i| fs::read_to_string(step_file(&out, i, "ordinal.dump")).unwrap();
        let checksum = |i| fs::read_to_string(step_file(&out, i, "checksum.dump")).unwrap();
        let first_lines = |i| ordinal(i).lines().take(3).collect::<Vec<_>>().join("\n");
        assert!(
            !ordinal(0).contains("\nversion "),
            "a reader step before any refresh"
        );
        assert_eq!(
            first_lines(1),
            "#hollow-parity-dump v1 ordinal\nversion 2\ntransitions snapshot:1,delta:2"
        );
        assert_eq!(
            first_lines(2),
            "#hollow-parity-dump v1 ordinal\nversion 1\ntransitions delta:1"
        );
        // A reader step after a refresh: the consumer's lines stay.
        assert_eq!(
            first_lines(3),
            "#hollow-parity-dump v1 ordinal\nversion 1\ntransitions delta:1"
        );
        assert_eq!(checksum(3), checksum(1), "refresh:2 and delta:1-2 agree");
        assert_eq!(
            ordinal(1).lines().skip(3).collect::<Vec<_>>(),
            ordinal(3).lines().skip(3).collect::<Vec<_>>()
        );
        // Beyond the last version: the refresh stops at the nearest below.
        assert_eq!(
            first_lines(4),
            "#hollow-parity-dump v1 ordinal\nversion 2\ntransitions delta:2"
        );
        fs::remove_dir_all(out.parent().unwrap()).unwrap();
    }

    /// A delta needs a state loaded by a snapshot step, as in the Java and
    /// Go drivers; a delta that does not start from the state is refused; a
    /// refresh to a version below every snapshot fails.
    #[test]
    fn refused_steps_write_an_error_file() {
        let out = dump_edge_dedup("refused", &["delta:1-2"]);
        let error = fs::read_to_string(step_file(&out, 0, "error")).unwrap();
        assert_eq!(error, "delta step before any snapshot");
        fs::remove_dir_all(out.parent().unwrap()).unwrap();

        let out = dump_edge_dedup("foreign", &["snapshot:1", "reversedelta:2-1"]);
        let error = fs::read_to_string(step_file(&out, 1, "error")).unwrap();
        assert!(error.contains("does not originate"), "{error}");
        fs::remove_dir_all(out.parent().unwrap()).unwrap();

        let out = dump_edge_dedup("refresh", &["refresh:0"]);
        let error = fs::read_to_string(step_file(&out, 0, "error")).unwrap();
        assert!(error.contains("no update plan"), "{error}");
        fs::remove_dir_all(out.parent().unwrap()).unwrap();
    }
}
