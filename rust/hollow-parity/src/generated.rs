// SPDX-License-Identifier: Apache-2.0

//! `dump --api generated`: the ordinal dump read through a generated typed
//! API, as Go's `godriver/genapi.go` does it.
//!
//! Generated code has to be compiled, so the driver applies the steps with
//! the generic API to learn the data model they reach (every type of every
//! state, an object type's fields being the union over the states),
//! generates its typed API with `hollow_native::codegen` (missing types
//! allowed: a filter leaves types out that the schemas still reference),
//! writes a small program that reads every record of every type through the
//! generated handles (records, typed references, typed collection elements
//! and map entries, each checked against the typed lookups: list `get`, set
//! `contains`, map `get`), builds it with `cargo` in a crate that depends on
//! this workspace by path, and runs it with the dump command's arguments.
//! The program calls back into this driver's dump code ([`crate::genapi`]),
//! so the dump format has one implementation.
//!
//! Programs are cached under the system temp directory, in
//! `hollow-parity-genapi-rust`: one shared `target` directory (the library
//! is compiled once, not per data model), one crate directory per data
//! model under `crates/`, and the built programs under `programs/`, each
//! keyed by a hash of its source and of the sources of this workspace's
//! crates (a changed library builds again). A program is built under a
//! temporary name and renamed when complete, so a killed run leaves at
//! worst a file the next run ignores; entries unused for a day are deleted.
//! The build is offline, with this workspace's `Cargo.lock`, so it uses the
//! dependency versions already in the local registry.
//!
//! A failed build or run is the failure of the first step it leaves without
//! output (`step-<i>.error`, with the compiler's first errors): never a
//! fallback to the generic dump, which would make the check pass vacuously.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::hash::{DefaultHasher, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use hollow_native::codegen::{self, Config, TypeNames};
use hollow_native::read::ReadOptions;
use hollow_native::schema::{FieldType, ObjectSchema, Schema};

use crate::args::Args;
use crate::dump::{Session, load_filter};

/// The cache's directory name under the system temp directory.
const CACHE_DIR: &str = "hollow-parity-genapi-rust";

/// How long an unused cache entry is kept.
const KEEP: Duration = Duration::from_secs(24 * 60 * 60);

/// Runs `dump --api generated`.
pub(crate) fn run(args: &Args) -> Result<(), Box<dyn Error>> {
    args.allow_only(&["blobs", "out", "filter", "mode", "api"])?;
    let blobs = Path::new(args.require("blobs")?);
    let out = Path::new(args.require("out")?);
    fs::create_dir_all(out)?;
    let options = match args.get("filter") {
        None => ReadOptions::new(),
        Some(path) => ReadOptions::new().filter(load_filter(Path::new(path))?),
    };
    let steps = args.positional();
    let schemas = step_schemas(blobs, options, steps);
    let program = match program(&schemas) {
        Ok(program) => program,
        Err(err) => return fail_first_step(out, steps.len(), &err.to_string()),
    };
    let mut command = Command::new(&program);
    let mut flags: Vec<(&str, &str)> = args.flags().filter(|(name, _)| *name != "api").collect();
    flags.sort_unstable();
    for (name, value) in flags {
        command.arg(format!("--{name}")).arg(value);
    }
    command.args(steps);
    let output = command
        .output()
        .map_err(|e| format!("run {}: {e}", program.display()))?;
    if !output.status.success() {
        let message = format!(
            "the generated-API dump program {} failed ({}):\n{}",
            program.display(),
            output.status,
            head(&String::from_utf8_lossy(&output.stderr), 40)
        );
        return fail_first_step(out, steps.len(), &message);
    }
    Ok(())
}

/// Writes `message` as the error of the first of `steps` steps that has no
/// output yet: the failure of the generated-API dump is that step's result.
fn fail_first_step(out: &Path, steps: usize, message: &str) -> Result<(), Box<dyn Error>> {
    let has_output = |i: usize| -> io::Result<bool> {
        let prefix = format!("step-{i}.");
        for entry in fs::read_dir(out)? {
            if entry?.file_name().to_string_lossy().starts_with(&prefix) {
                return Ok(true);
            }
        }
        Ok(false)
    };
    for i in 0..steps.max(1) {
        if !has_output(i)? {
            fs::write(out.join(format!("step-{i}.error")), message)?;
            return Ok(());
        }
    }
    Err(message.into())
}

/// The data model the steps pass through: every type of every state they
/// reach (as filtered), an object type's fields being the union of its
/// fields over the states. The steps stop at the first that fails; the
/// dump program reports it.
fn step_schemas(blobs: &Path, options: ReadOptions, steps: &[String]) -> Vec<Schema> {
    let mut session = Session::new(blobs, options);
    let mut by_name: BTreeMap<String, Schema> = BTreeMap::new();
    for step in steps {
        let Ok(state) = session.apply(step) else {
            break;
        };
        for t in state.types() {
            let schema = t.schema();
            match (by_name.get(schema.name()), schema) {
                (None, _) => {
                    by_name.insert(schema.name().to_owned(), schema.clone());
                }
                (Some(Schema::Object(previous)), Schema::Object(next)) => {
                    if let Ok(union) = previous.union(next) {
                        by_name.insert(schema.name().to_owned(), union.into());
                    }
                }
                (Some(_), _) => {}
            }
        }
    }
    by_name.into_values().collect()
}

/// The dump program of a data model: cached, or built now.
fn program(schemas: &[Schema]) -> Result<PathBuf, Box<dyn Error>> {
    let config = Config::new()
        .allow_missing_types(true)
        .header("Generated by the parity driver for `dump --api generated`.");
    let api = codegen::generate(schemas, &config)?;
    let names = codegen::names(schemas, &config)?;
    let main = program_source(&names);
    let workspace = workspace();
    let key = {
        let mut h = Hash::default();
        h.write(fingerprint(&workspace)?.as_bytes());
        h.write(api.as_bytes());
        h.write(main.as_bytes());
        h.hex()
    };
    let root = std::env::temp_dir().join(CACHE_DIR);
    let programs = root.join("programs");
    let program = programs.join(&key);
    if program.is_file() {
        // Mark it used, for the pruning.
        if let Ok(file) = fs::File::options().append(true).open(&program) {
            let _ = file.set_modified(SystemTime::now());
        }
        return Ok(program);
    }
    fs::create_dir_all(&programs)?;
    prune(&root.join("crates"), &key);
    prune(&programs, &key);
    let built = build(&root, &workspace, &key, &api, &main)?;
    let partial = programs.join(format!("{key}.partial-{}", std::process::id()));
    fs::copy(&built, &partial)?;
    fs::rename(&partial, &program)?;
    forget_build(&root.join("target"), &key);
    Ok(program)
}

/// The workspace this driver was built from: its crates' sources and its
/// lock file.
fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the driver is a crate of the workspace")
        .to_path_buf()
}

/// A fingerprint of the sources the dump programs are built from: the
/// workspace's manifests and lock file, and every source file of the
/// library, the derive and the driver, by content.
fn fingerprint(workspace: &Path) -> io::Result<String> {
    fn walk(dir: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                walk(&path, files)?;
            } else if path.extension().is_some_and(|e| e == "rs") {
                files.push(path);
            }
        }
        Ok(())
    }
    let mut files = vec![workspace.join("Cargo.toml"), workspace.join("Cargo.lock")];
    for krate in ["hollow-native", "hollow-native-derive", "hollow-parity"] {
        files.push(workspace.join(krate).join("Cargo.toml"));
        walk(&workspace.join(krate).join("src"), &mut files)?;
    }
    files.sort();
    let mut h = Hash::default();
    for file in files {
        h.write(file.to_string_lossy().as_bytes());
        h.write(&fs::read(&file)?);
    }
    Ok(h.hex())
}

/// The crate of a dump program: a package of its own (and a workspace of
/// its own) depending on the library and the driver by path, built with
/// the `dev` profile without debug information. Measured on the 19 data
/// models of the default parity run (the 4-CPU machine loaded): the
/// library's first build takes about 20 s and each program about 0.9 s
/// (median), against 41 s and 1.9 s at `opt-level = 1` in the release
/// profile; the scenarios' data is small enough that reading it
/// unoptimised costs nothing measurable in the suite's time.
fn manifest(workspace: &Path, key: &str) -> String {
    let path = |krate: &str| toml_string(&workspace.join(krate).to_string_lossy());
    format!(
        r#"# Generated by the parity driver for `dump --api generated`.
[package]
name = "genapi-{key}"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies]
hollow-native = {{ path = {native}, features = ["derive"] }}
hollow-parity = {{ path = {parity} }}

[workspace]

[profile.dev]
opt-level = 0
debug = false
incremental = false
"#,
        native = path("hollow-native"),
        parity = path("hollow-parity"),
    )
}

/// A TOML basic string of `s`.
fn toml_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => {
                write!(out, "\\u{:04X}", u32::from(c)).expect("writing to a String");
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Builds the program of `key` in its crate directory, into the shared
/// target directory, and returns the built executable.
fn build(
    root: &Path,
    workspace: &Path,
    key: &str,
    api: &str,
    main: &str,
) -> Result<PathBuf, Box<dyn Error>> {
    let dir = root.join("crates").join(key);
    fs::create_dir_all(dir.join("src"))?;
    fs::write(dir.join("Cargo.toml"), manifest(workspace, key))?;
    fs::copy(workspace.join("Cargo.lock"), dir.join("Cargo.lock"))?;
    fs::write(dir.join("src").join("api.rs"), api)?;
    fs::write(dir.join("src").join("main.rs"), main)?;
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let target = root.join("target");
    let output = Command::new(&cargo)
        .args(["build", "--offline", "--quiet", "--manifest-path"])
        .arg(dir.join("Cargo.toml"))
        .env("CARGO_TARGET_DIR", &target)
        .env("CARGO_TERM_COLOR", "never")
        .output()
        .map_err(|e| format!("run {}: {e}", Path::new(&cargo).display()))?;
    if !output.status.success() {
        return Err(format!(
            "building the generated-API dump program in {} failed ({}):\n{}",
            dir.display(),
            output.status,
            head(&String::from_utf8_lossy(&output.stderr), 40)
        )
        .into());
    }
    let exe = target
        .join("debug")
        .join(format!("genapi-{key}{}", std::env::consts::EXE_SUFFIX));
    if !exe.is_file() {
        return Err(format!("cargo built no {}", exe.display()).into());
    }
    Ok(exe)
}

/// Deletes what building the program of `key` left in the shared target
/// directory, once the program is in the cache: the libraries stay, each
/// data model's program does not pile up.
fn forget_build(target: &Path, key: &str) {
    let profile = target.join("debug");
    let _ = fs::remove_file(profile.join(format!("genapi-{key}{}", std::env::consts::EXE_SUFFIX)));
    let _ = fs::remove_file(profile.join(format!("genapi-{key}.d")));
    let prefixes = [
        (profile.join("deps"), format!("genapi_{key}-")),
        (profile.join(".fingerprint"), format!("genapi-{key}-")),
    ];
    for (dir, prefix) in prefixes {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with(&prefix) {
                let path = entry.path();
                let _ = if path.is_dir() {
                    fs::remove_dir_all(&path)
                } else {
                    fs::remove_file(&path)
                };
            }
        }
    }
}

/// Deletes the entries of `dir` unused for a day, but `keep`.
fn prune(dir: &Path, keep: &str) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy() == keep {
            continue;
        }
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > KEEP);
        if old {
            let path = entry.path();
            let _ = if path.is_dir() {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
        }
    }
}

/// The first `lines` lines of `text`.
fn head(text: &str, lines: usize) -> String {
    let mut out: Vec<&str> = text.lines().take(lines + 1).collect();
    if out.len() > lines {
        out.truncate(lines);
        out.push("...");
    }
    out.join("\n")
}

/// A 128-bit content hash (two SipHash states with fixed keys): stable for
/// a given build of the driver, which is all a cache key needs.
struct Hash(DefaultHasher, DefaultHasher);

impl Default for Hash {
    fn default() -> Hash {
        let mut second = DefaultHasher::new();
        second.write_u8(0x5a);
        Hash(DefaultHasher::new(), second)
    }
}

impl Hash {
    fn write(&mut self, bytes: &[u8]) {
        self.0.write_usize(bytes.len());
        self.0.write(bytes);
        self.1.write_usize(bytes.len());
        self.1.write(bytes);
    }

    fn hex(&self) -> String {
        format!("{:016x}{:016x}", self.0.finish(), self.1.finish())
    }
}

/// The source of the dump program of a generated API whose types are
/// `names`: a model per type (bound to each state the steps reach), and
/// per type a function rendering its records through the generated handles,
/// checking each typed lookup against what iteration returned (a
/// disagreement is written `!`, which fails the comparison with Java).
fn program_source(names: &[TypeNames]) -> String {
    let mut s = String::new();
    let mut p = |line: &str| {
        s.push_str(line);
        s.push('\n');
    };
    p("// Generated by the parity driver for `dump --api generated`: do not edit.");
    p("");
    p("mod api {");
    p("    #![allow(dead_code, unreachable_pub, missing_docs)]");
    p("    include!(\"api.rs\");");
    p("}");
    p("");
    p("mod dump {");
    p("    #![allow(non_snake_case, unused_imports, unreachable_pub)]");
    p("    use super::api::*;");
    p("    use ::hollow_native::model::{FieldOptions as __FieldOptions, Model as __Model};");
    p(
        "    use ::hollow_native::read::{Ordinal as __Ordinal, ReadState as __ReadState, TypeState as __TypeState};",
    );
    p("    use ::hollow_parity::genapi as __g;");
    p("");
    p("    pub(crate) struct __Api {");
    for (i, t) in names.iter().enumerate() {
        p(&format!("        __m{i}: __Model<{}>,", t.rust_type()));
    }
    p("    }");
    p("");
    for (i, t) in names.iter().enumerate() {
        p(&format!(
            "    const __O{i}: __FieldOptions = {};",
            t.options()
        ));
    }
    p("");
    p("    impl __Api {");
    p("        pub(crate) fn new() -> Result<__Api, ::hollow_native::model::Error> {");
    p("            Ok(__Api {");
    for (i, _) in names.iter().enumerate() {
        p(&format!(
            "                __m{i}: __Model::with_options(__O{i})?,"
        ));
    }
    p("            })");
    p("        }");
    p("    }");
    p("");
    p("    impl __g::GeneratedApi for __Api {");
    p(
        "        fn records(&self, state: &__ReadState, t: &__TypeState, emit: &mut dyn FnMut(__Ordinal, &str)) -> bool {",
    );
    p("            match t.name() {");
    for (i, t) in names.iter().enumerate() {
        p(&format!(
            "                {:?} => __dump{i}(&self.__m{i}, state, t, emit),",
            t.name()
        ));
    }
    p("                _ => return false,");
    p("            }");
    p("            true");
    p("        }");
    p("    }");
    for (i, t) in names.iter().enumerate() {
        p("");
        p(&format!(
            "    fn __dump{i}(m: &__Model<{}>, state: &__ReadState, t: &__TypeState, emit: &mut dyn FnMut(__Ordinal, &str)) {{",
            t.rust_type()
        ));
        p("        let view = m.bind(state);");
        p("        let mut line = String::new();");
        p("        let _ = t;");
        match t.schema() {
            Schema::Object(o) => object_dump(&mut p, o, t.getters()),
            Schema::List(_) => {
                p("        for l in view.all() {");
                p("            line.clear();");
                p("            line.push('[');");
                p("            let mut n = 0usize;");
                p("            for (i, e) in l.iter().enumerate() {");
                p("                if i > 0 {");
                p("                    line.push(',');");
                p("                }");
                p("                __g::push_ordinal(&mut line, e.ordinal());");
                p("                if l.get(i).map(|x| x.ordinal()) != Some(e.ordinal()) {");
                p("                    line.push('!');");
                p("                }");
                p("                n += 1;");
                p("            }");
                p("            if n != l.len() {");
                p("                line.push('!');");
                p("            }");
                p("            line.push(']');");
                p("            emit(l.ordinal(), &line);");
                p("        }");
            }
            Schema::Set(_) => {
                p("        for s in view.all() {");
                p("            line.clear();");
                p("            line.push('{');");
                p("            let mut n = 0usize;");
                p("            for e in s.iter() {");
                p("                if n > 0 {");
                p("                    line.push(',');");
                p("                }");
                p("                __g::push_ordinal(&mut line, e.ordinal());");
                p("                if !s.contains(e.ordinal()) {");
                p("                    line.push('!');");
                p("                }");
                p("                n += 1;");
                p("            }");
                p("            if n != s.len() {");
                p("                line.push('!');");
                p("            }");
                p("            line.push('}');");
                p("            emit(s.ordinal(), &line);");
                p("        }");
            }
            Schema::Map(_) => {
                p("        for m in view.all() {");
                p("            line.clear();");
                p("            line.push('{');");
                p("            let mut n = 0usize;");
                p("            for (k, v) in m.iter() {");
                p("                if n > 0 {");
                p("                    line.push(',');");
                p("                }");
                p("                __g::push_ordinal(&mut line, k.ordinal());");
                p("                line.push(':');");
                p("                __g::push_ordinal(&mut line, v.ordinal());");
                p(
                    "                if m.get(k.ordinal()).map(|x| x.ordinal()) != Some(v.ordinal()) {",
                );
                p("                    line.push('!');");
                p("                }");
                p("                n += 1;");
                p("            }");
                p("            if n != m.len() {");
                p("                line.push('!');");
                p("            }");
                p("            line.push('}');");
                p("            emit(m.ordinal(), &line);");
                p("        }");
            }
        }
        p("    }");
    }
    p("}");
    p("");
    p("fn main() -> std::process::ExitCode {");
    p("    match dump::__Api::new() {");
    p("        Ok(api) => ::hollow_parity::genapi::run(&api),");
    p("        Err(e) => {");
    p("            eprintln!(\"the generated model does not describe: {e}\");");
    p("            std::process::ExitCode::FAILURE");
    p("        }");
    p("    }");
    p("}");
    s
}

/// The record loop of an object type: each field of the state's schema
/// read through the getter of the generated field of that name.
fn object_dump(p: &mut impl FnMut(&str), o: &ObjectSchema, getters: &[String]) {
    // The generated struct's fields are the schema's (the union over the
    // states), in order; `field_order` maps the state's fields to them.
    let fields: Vec<String> = o
        .fields()
        .iter()
        .map(|f| format!("{:?}", f.name()))
        .collect();
    p(&format!(
        "        let order = __g::field_order(t, &[{}]);",
        fields.join(", ")
    ));
    p("        for r in view.all() {");
    p("            line.clear();");
    p("            for (i, f) in order.iter().enumerate() {");
    p("                if i > 0 {");
    p("                    line.push('\\t');");
    p("                }");
    p("                match f {");
    for (j, (getter, field)) in getters.iter().zip(o.fields()).enumerate() {
        let call = match field.field_type() {
            FieldType::Int => format!("__g::push_int(&mut line, r.{getter}())"),
            FieldType::Long => format!("__g::push_long(&mut line, r.{getter}())"),
            FieldType::Boolean => format!("__g::push_bool(&mut line, r.{getter}())"),
            FieldType::Float => format!("__g::push_float(&mut line, r.{getter}())"),
            FieldType::Double => format!("__g::push_double(&mut line, r.{getter}())"),
            FieldType::String => format!("__g::push_str(&mut line, r.{getter}())"),
            FieldType::Bytes => format!("__g::push_bytes(&mut line, r.{getter}())"),
            FieldType::Reference(_) => {
                format!("__g::push_ref(&mut line, r.{getter}().map(|v| v.ordinal()))")
            }
        };
        p(&format!("                    Some({j}) => {call},"));
    }
    p("                    _ => line.push('?'),");
    p("                }");
    p("            }");
    p("            emit(r.ordinal(), &line);");
    p("        }");
}
