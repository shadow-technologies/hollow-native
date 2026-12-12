// SPDX-License-Identifier: Apache-2.0

//! `codegen::generate` on random data models with awkward names: it never
//! panics, its output is deterministic (the same text for the same schemas
//! in any order), and the output parses back to the same data model.
//!
//! "Parses back" is checked by a small CHECKER written here, independent of
//! the generator: it reads the generated text as the derive reads its
//! input (struct identifiers and `name` options, fields in order with their
//! Rust types and `#[hollow(...)]` options, string literals unescaped) and
//! computes the schemas the way the runtime's describe step does (a field's
//! default name in lower camel case, `inline` scalars, collections named
//! `ListOf`/`SetOf`/`MapOf...To...` after their parts' default names, a
//! set's default hash key from its element type, `element(...)` and the
//! other part options). The schemas it computes must be the random ones.
//!
//! What this proves: for any data model the random generator makes (names
//! drawn from prelude names, keywords, case variants, characters that are
//! not identifiers, quotes and line breaks; nested collections with their
//! own names and hash keys; keys in any order, through references, or with
//! commas), the generator's naming rules and its choice of options compose
//! into source that maps back to exactly the model, under a second
//! implementation of the mapping rules; and the identifiers it writes are
//! valid Rust identifiers, unique in their scope. What it does not prove:
//! that the real derive and runtime agree with the checker; that is what
//! the goldens of `tests/codegen.rs`, compiled with the derive, check, one
//! of them (`awkward`) on names of the same kinds. Nothing is compiled
//! here.

use std::collections::{BTreeMap, BTreeSet};

use hollow_native::codegen::{self, Config};
use hollow_native::schema::{
    Field, FieldType, ListSchema, MapSchema, ObjectSchema, Schema, SetSchema,
};

#[path = "../src/test_util.rs"]
#[allow(dead_code)]
mod test_util;

use test_util::Rng;

// ------------------------------------------------------------------------
// Random data models

/// Names a Rust generator finds hard, mixed with ordinary ones.
const AWKWARD: &[&str] = &[
    "String",
    "Option",
    "Vec",
    "Result",
    "Self",
    "Box",
    "Some",
    "type",
    "self",
    "crate",
    "super",
    "fn",
    "gen",
    "ordinal",
    "located",
    "read_owned",
    "foo",
    "Foo",
    "FOO",
    "fooBar",
    "foo_bar",
    "FooRef",
    "_",
    "_name",
    "__x",
    "a__b",
    "2d",
    "a b",
    "a,b",
    " pad ",
    "q\"uote",
    "back\\slash",
    "line\nbreak",
    "*/",
    "//",
    "é",
    "日本",
    "x\u{2028}y",
    "tab\tbed",
    "Integer",
    "ListOfFoo",
    "SetOfString",
    "Ref",
];

const ORDINARY: &[&str] = &[
    "Movie",
    "Actor",
    "title",
    "id",
    "releaseYear",
    "Studio",
    "name",
    "country",
    "Tag",
    "value",
];

fn name(rng: &mut Rng, taken: &mut BTreeSet<String>) -> String {
    loop {
        let mut n = if rng.one_in(2) {
            (*rng.pick(AWKWARD)).to_owned()
        } else {
            (*rng.pick(ORDINARY)).to_owned()
        };
        if rng.one_in(3) {
            let suffixes: &[&str] = &["", "2", "_", "Ref", "X", "é"];
            let suffix: &&str = rng.pick(suffixes);
            n.push_str(suffix);
        }
        if taken.insert(n.clone()) {
            return n;
        }
    }
}

/// A random valid data model: object types and collections, each
/// referencing only types made before it (Hollow models are acyclic), with
/// valid primary keys and hash keys.
fn random_model(rng: &mut Rng) -> Vec<Schema> {
    let mut taken = BTreeSet::new();
    let mut out: Vec<Schema> = Vec::new();
    // For each object type: its scalar fields (key candidates) and whether
    // it has a primary key.
    let count = 1 + rng.index(9);
    for _ in 0..count {
        let type_name = name(rng, &mut taken);
        let make_collection = !out.is_empty() && rng.one_in(3);
        if make_collection {
            out.push(random_collection(rng, &out, type_name));
            continue;
        }
        let mut field_names = BTreeSet::new();
        let mut fields = Vec::new();
        for _ in 0..rng.index(6) {
            let field = name(rng, &mut field_names);
            let field_type = if !out.is_empty() && rng.one_in(3) {
                FieldType::Reference(rng.pick(&out).name().to_owned())
            } else {
                rng.pick(&[
                    FieldType::Int,
                    FieldType::Long,
                    FieldType::Float,
                    FieldType::Double,
                    FieldType::Boolean,
                    FieldType::String,
                    FieldType::Bytes,
                ])
                .clone()
            };
            fields.push(Field::new(field, field_type));
        }
        let key = random_key(rng, &out, &fields);
        let key: Vec<&str> = key.iter().map(String::as_str).collect();
        out.push(ObjectSchema::new(type_name, fields, &key).unwrap().into());
    }
    out
}

/// A primary key: none, scalar fields in any order, or a path through a
/// reference to an object type's scalar field.
fn random_key(rng: &mut Rng, types: &[Schema], fields: &[Field]) -> Vec<String> {
    let scalars: Vec<&Field> = fields
        .iter()
        .filter(|f| f.field_type().referenced_type().is_none())
        .collect();
    let mut key = Vec::new();
    if rng.one_in(2) {
        return key;
    }
    for f in &scalars {
        if rng.one_in(2) {
            key.push(f.name().to_owned());
        }
    }
    if rng.one_in(2) {
        key.reverse();
    }
    for f in fields {
        let Some(target) = f.field_type().referenced_type() else {
            continue;
        };
        let Some(Schema::Object(o)) = types.iter().find(|t| t.name() == target) else {
            continue;
        };
        let inner = o
            .fields()
            .iter()
            .find(|g| g.field_type().referenced_type().is_none() && !g.name().contains('.'));
        if let (Some(inner), true) = (inner, rng.one_in(2)) {
            if !f.name().contains('.') {
                key.push(format!("{}.{}", f.name(), inner.name()));
            }
        }
    }
    // A path cannot hold a field name with a dot; give each path once.
    let mut seen = BTreeSet::new();
    key.retain(|p| (p.contains('.') || !p.contains('.')) && seen.insert(p.clone()));
    key.retain(|p| {
        let first = p.split('.').next().unwrap_or_default();
        fields.iter().any(|f| f.name() == first) && (p.contains('.') || !first.contains('.'))
    });
    key
}

/// A list, set or map over earlier types, named by default or not, with a
/// hash key that is the default, none, or one of the element's scalar
/// fields.
fn random_collection(rng: &mut Rng, types: &[Schema], type_name: String) -> Schema {
    let element = rng.pick(types).name().to_owned();
    let hash_key = |rng: &mut Rng| -> Vec<String> {
        match types.iter().find(|t| t.name() == element) {
            Some(Schema::Object(o)) if rng.one_in(2) => o
                .fields()
                .iter()
                .filter(|f| f.field_type().referenced_type().is_none() && !f.name().contains('.'))
                .take(1 + rng.index(2))
                .map(|f| f.name().to_owned())
                .collect(),
            _ => Vec::new(),
        }
    };
    let default = rng.one_in(3);
    match rng.index(3) {
        0 => {
            let n = if default {
                format!("ListOf{}", default_name(types, &element))
            } else {
                type_name
            };
            ListSchema::new(unique(types, n), element).unwrap().into()
        }
        1 => {
            let key = hash_key(rng);
            let key: Vec<&str> = key.iter().map(String::as_str).collect();
            let n = if default {
                format!("SetOf{}", default_name(types, &element))
            } else {
                type_name
            };
            SetSchema::new(unique(types, n), element, &key)
                .unwrap()
                .into()
        }
        _ => {
            let value = rng.pick(types).name().to_owned();
            let key = hash_key(rng);
            let key: Vec<&str> = key.iter().map(String::as_str).collect();
            let n = if default {
                format!(
                    "MapOf{}To{}",
                    default_name(types, &element),
                    default_name(types, &value)
                )
            } else {
                type_name
            };
            MapSchema::new(unique(types, n), element, value, &key)
                .unwrap()
                .into()
        }
    }
}

/// `n`, or `n` with a suffix when a type has that name already.
fn unique(types: &[Schema], mut n: String) -> String {
    while types.iter().any(|t| t.name() == n) {
        n.push('2');
    }
    n
}

/// The runtime's default name of a type's Rust form.
fn default_name(types: &[Schema], name: &str) -> String {
    match types.iter().find(|t| t.name() == name) {
        Some(Schema::List(l)) => format!("ListOf{}", default_name(types, l.element_type())),
        Some(Schema::Set(s)) => format!("SetOf{}", default_name(types, s.element_type())),
        Some(Schema::Map(m)) => format!(
            "MapOf{}To{}",
            default_name(types, m.key_type()),
            default_name(types, m.value_type())
        ),
        _ => name.to_owned(),
    }
}

// ------------------------------------------------------------------------
// The checker: the generated text read back as the derive reads it

/// A Rust type as written in the generated code.
#[derive(Debug, Clone)]
enum RustType {
    /// A path without generic arguments: `i32`, `String`, a struct.
    Path(String),
    /// A path with generic arguments: `Option<T>`, `Vec<T>`, `...::SetOf<T>`,
    /// `...::MapOf<K, V>`.
    Generic(String, Vec<RustType>),
}

/// `#[hollow(...)]` options, as the derive's grammar has them.
#[derive(Debug, Default, Clone)]
struct Options {
    flags: BTreeSet<String>,
    strings: BTreeMap<String, String>,
    paths: BTreeMap<String, Vec<String>>,
    nested: BTreeMap<String, Options>,
}

#[derive(Debug)]
struct ParsedField {
    ident: String,
    ty: RustType,
    options: Options,
}

#[derive(Debug)]
struct ParsedStruct {
    ident: String,
    options: Options,
    fields: Vec<ParsedField>,
}

/// A cursor over the generated text.
struct Lexer<'a> {
    s: &'a str,
}

impl<'a> Lexer<'a> {
    fn skip_ws(&mut self) {
        self.s = self.s.trim_start();
    }

    fn eat(&mut self, token: &str) -> bool {
        self.skip_ws();
        match self.s.strip_prefix(token) {
            Some(rest) => {
                self.s = rest;
                true
            }
            None => false,
        }
    }

    fn expect(&mut self, token: &str) {
        assert!(
            self.eat(token),
            "expected {token:?} at {:?}",
            &self.s[..self.s.len().min(60)]
        );
    }

    /// An identifier (raw or not) or a path of them (`::a::b`).
    fn path(&mut self) -> String {
        self.skip_ws();
        let mut end = 0;
        loop {
            if self.s[end..].starts_with("::") {
                end += 2;
                continue;
            }
            match self.s[end..].chars().next() {
                Some(c) if c.is_ascii_alphanumeric() || c == '_' || c == '#' => end += 1,
                _ => break,
            }
        }
        let (path, rest) = self.s.split_at(end);
        assert!(
            !path.is_empty(),
            "expected a path at {:?}",
            &self.s[..self.s.len().min(60)]
        );
        self.s = rest;
        path.to_owned()
    }

    /// A string literal, unescaped.
    fn string(&mut self) -> String {
        self.expect("\"");
        let mut out = String::new();
        let mut chars = self.s.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => {
                    self.s = &self.s[i + 1..];
                    return out;
                }
                '\\' => match chars.next().map(|(_, c)| c) {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => out.push('\r'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('u') => {
                        let mut hex = String::new();
                        assert_eq!(chars.next().map(|(_, c)| c), Some('{'));
                        for (_, c) in chars.by_ref() {
                            if c == '}' {
                                break;
                            }
                            hex.push(c);
                        }
                        out.push(char::from_u32(u32::from_str_radix(&hex, 16).unwrap()).unwrap());
                    }
                    other => panic!("unknown escape {other:?}"),
                },
                c => out.push(c),
            }
        }
        panic!("unterminated string")
    }

    fn rust_type(&mut self) -> RustType {
        let path = self.path();
        if !self.eat("<") {
            return RustType::Path(path);
        }
        let mut args = vec![self.rust_type()];
        while self.eat(",") {
            args.push(self.rust_type());
        }
        self.expect(">");
        RustType::Generic(path, args)
    }

    /// The options inside `#[hollow(` ... `)]`, up to the closing
    /// parenthesis, which is consumed.
    fn options(&mut self) -> Options {
        let mut o = Options::default();
        loop {
            if self.eat(")") {
                return o;
            }
            let key = self.path();
            if self.eat("=") {
                self.skip_ws();
                if self.eat("[") {
                    let mut list = Vec::new();
                    while !self.eat("]") {
                        list.push(self.string());
                        self.eat(",");
                    }
                    o.paths.insert(key, list);
                } else {
                    let value = self.string();
                    if key.ends_with("key") {
                        // `primary_key = "a, b"`, `hash_key = ""`: split at
                        // commas, trimmed, as the derive does.
                        let list = if value.trim().is_empty() {
                            Vec::new()
                        } else {
                            value.split(',').map(|p| p.trim().to_owned()).collect()
                        };
                        o.paths.insert(key, list);
                    } else {
                        o.strings.insert(key, value);
                    }
                }
            } else if self.eat("(") {
                let nested = self.options();
                o.nested.insert(key, nested);
            } else {
                o.flags.insert(key);
            }
            self.eat(",");
        }
    }

    /// Attributes before an item: the `#[hollow(...)]` options (docs and
    /// derives skipped).
    fn attributes(&mut self) -> Options {
        let mut options = Options::default();
        loop {
            self.skip_ws();
            if self.eat("#[hollow(") {
                options = self.options();
                self.expect("]");
            } else if self.eat("#[doc = ") {
                self.string();
                self.expect("]");
            } else if self.eat("#[allow(") || self.eat("#[derive(") {
                let end = self.s.find(")]").unwrap();
                self.s = &self.s[end + 2..];
            } else {
                return options;
            }
        }
    }
}

/// Reads the generated source back into its structs.
fn parse_generated(source: &str) -> Vec<ParsedStruct> {
    let body: String = source
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut lexer = Lexer { s: &body };
    let mut out = Vec::new();
    loop {
        lexer.skip_ws();
        if lexer.s.is_empty() {
            return out;
        }
        let options = lexer.attributes();
        lexer.expect("pub struct");
        let ident = lexer.path();
        lexer.expect("{");
        let mut fields = Vec::new();
        while !lexer.eat("}") {
            let options = lexer.attributes();
            lexer.expect("pub ");
            let ident = lexer.path();
            lexer.expect(":");
            let ty = lexer.rust_type();
            lexer.expect(",");
            fields.push(ParsedField { ident, ty, options });
        }
        out.push(ParsedStruct {
            ident,
            options,
            fields,
        });
    }
}

/// The derive's default Hollow name of a field, written again here.
fn camel(ident: &str) -> String {
    let ident = ident.strip_prefix("r#").unwrap_or(ident);
    let rest = ident.trim_start_matches('_');
    let mut out = ident[..ident.len() - rest.len()].to_owned();
    for (i, part) in rest.split('_').filter(|p| !p.is_empty()).enumerate() {
        let mut chars = part.chars();
        let first = chars.next().unwrap();
        if i == 0 {
            out.push(first);
        } else {
            out.extend(first.to_uppercase());
        }
        out.push_str(chars.as_str());
    }
    out
}

/// Whether `ident` (as written) is a valid Rust identifier.
fn valid_ident(ident: &str) -> bool {
    const KEYWORDS: &[&str] = &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
        "extern", "false", "fn", "for", "gen", "if", "impl", "in", "let", "loop", "match", "mod",
        "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super",
        "trait", "true", "type", "unsafe", "use", "where", "while", "abstract", "become", "box",
        "do", "final", "macro", "override", "priv", "typeof", "unsized", "virtual", "yield", "try",
    ];
    let (raw, plain) = match ident.strip_prefix("r#") {
        Some(rest) => (true, rest),
        None => (false, ident),
    };
    let well_formed = !plain.is_empty()
        && plain != "_"
        && !plain.starts_with(|c: char| c.is_ascii_digit())
        && plain.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    well_formed
        && if raw {
            !["crate", "self", "Self", "super"].contains(&plain)
        } else {
            !KEYWORDS.contains(&plain)
        }
}

/// What the checker's describe step builds: every schema by name.
struct Describer<'p> {
    structs: BTreeMap<&'p str, &'p ParsedStruct>,
    out: BTreeMap<String, Schema>,
}

impl<'p> Describer<'p> {
    fn struct_name(s: &ParsedStruct) -> String {
        s.options
            .strings
            .get("name")
            .cloned()
            .unwrap_or_else(|| s.ident.clone())
    }

    fn add(&mut self, schema: Schema) {
        if let Some(previous) = self.out.insert(schema.name().to_owned(), schema.clone()) {
            assert_eq!(previous, schema, "two schemas named {}", schema.name());
        }
    }

    fn describe_struct(&mut self, s: &'p ParsedStruct) -> String {
        let name = Self::struct_name(s);
        let mut fields = Vec::new();
        let mut key = Vec::new();
        for f in &s.fields {
            let field_name = f
                .options
                .strings
                .get("name")
                .cloned()
                .unwrap_or_else(|| camel(&f.ident));
            let RustType::Generic(option, args) = &f.ty else {
                panic!("a generated field is an Option: {:?}", f.ty)
            };
            assert_eq!(option, "Option");
            let inner = &args[0];
            let inline = f.options.flags.contains("inline");
            let field_type = match inner {
                RustType::Path(p) if inline => match p.as_str() {
                    "i32" => FieldType::Int,
                    "i64" => FieldType::Long,
                    "f32" => FieldType::Float,
                    "f64" => FieldType::Double,
                    "bool" => FieldType::Boolean,
                    "String" => FieldType::String,
                    other => panic!("inline {other}"),
                },
                RustType::Generic(vec, a)
                    if vec == "Vec" && matches!(&a[0], RustType::Path(p) if p == "u8") =>
                {
                    FieldType::Bytes
                }
                other => FieldType::Reference(self.describe_type(other, &f.options)),
            };
            if f.options.flags.contains("key") {
                key.push(field_name.clone());
            }
            fields.push(Field::new(field_name, field_type));
        }
        if let Some(paths) = s.options.paths.get("primary_key") {
            assert!(key.is_empty(), "key fields and primary_key");
            key = paths.clone();
        }
        let key: Vec<&str> = key.iter().map(String::as_str).collect();
        self.add(
            ObjectSchema::new(name.clone(), fields, &key)
                .unwrap()
                .into(),
        );
        name
    }

    /// The default name of a Rust type: what `HollowType::type_name` gives.
    fn default_name(&self, ty: &RustType) -> String {
        match ty {
            RustType::Path(p) => Self::struct_name(self.structs[p.as_str()]),
            RustType::Generic(p, args) if p == "Vec" => {
                format!("ListOf{}", self.default_name(&args[0]))
            }
            RustType::Generic(p, args) if p.ends_with("::SetOf") => {
                format!("SetOf{}", self.default_name(&args[0]))
            }
            RustType::Generic(p, args) if p.ends_with("::MapOf") => format!(
                "MapOf{}To{}",
                self.default_name(&args[0]),
                self.default_name(&args[1])
            ),
            other => panic!("not a Hollow type: {other:?}"),
        }
    }

    /// The default hash key of a set or map whose elements are `name`.
    fn default_hash_key(&self, name: &str) -> Vec<String> {
        match self.out.get(name) {
            Some(Schema::Object(o)) => match (o.primary_key(), o.fields()) {
                (Some(key), _) => key.to_vec(),
                (None, [only]) if only.field_type().referenced_type().is_none() => {
                    vec![only.name().to_owned()]
                }
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// The options of a collection's part: `<part>(...)` and
    /// `<part>_type_name`.
    fn part(options: &Options, nested: &str, name_option: &str) -> Options {
        let mut o = options.nested.get(nested).cloned().unwrap_or_default();
        if let Some(name) = options.strings.get(name_option) {
            assert!(!o.strings.contains_key("type_name"), "a part named twice");
            o.strings.insert("type_name".to_owned(), name.clone());
        }
        o
    }

    /// Describes the type `ty` with `options`; returns its name.
    fn describe_type(&mut self, ty: &RustType, options: &Options) -> String {
        let name = options
            .strings
            .get("type_name")
            .cloned()
            .unwrap_or_else(|| self.default_name(ty));
        match ty {
            RustType::Path(p) => {
                let s = self.structs[p.as_str()];
                let described = self.describe_struct(s);
                assert_eq!(described, name, "a struct named by its field");
            }
            RustType::Generic(p, args) if p == "Vec" => {
                let e = self.describe_type(
                    &args[0],
                    &Self::part(options, "element", "element_type_name"),
                );
                self.add(ListSchema::new(name.clone(), e).unwrap().into());
            }
            RustType::Generic(p, args) if p.ends_with("::SetOf") => {
                let e = self.describe_type(
                    &args[0],
                    &Self::part(options, "element", "element_type_name"),
                );
                let key = options
                    .paths
                    .get("hash_key")
                    .cloned()
                    .unwrap_or_else(|| self.default_hash_key(&e));
                let key: Vec<&str> = key.iter().map(String::as_str).collect();
                self.add(SetSchema::new(name.clone(), e, &key).unwrap().into());
            }
            RustType::Generic(p, args) if p.ends_with("::MapOf") => {
                let k =
                    self.describe_type(&args[0], &Self::part(options, "map_key", "key_type_name"));
                let v = self.describe_type(
                    &args[1],
                    &Self::part(options, "map_value", "value_type_name"),
                );
                let key = options
                    .paths
                    .get("hash_key")
                    .cloned()
                    .unwrap_or_else(|| self.default_hash_key(&k));
                let key: Vec<&str> = key.iter().map(String::as_str).collect();
                self.add(MapSchema::new(name.clone(), k, v, &key).unwrap().into());
            }
            other => panic!("not a Hollow type: {other:?}"),
        }
        name
    }
}

/// The schemas the generated source maps to, every struct a root; checks
/// on the way that identifiers are valid and unique.
fn check(source: &str) -> BTreeMap<String, Schema> {
    let parsed = parse_generated(source);
    let mut idents = BTreeSet::new();
    let mut handles = BTreeSet::new();
    for s in &parsed {
        assert!(valid_ident(&s.ident), "struct {:?}", s.ident);
        assert!(idents.insert(s.ident.clone()), "struct {} twice", s.ident);
        let handle = s
            .options
            .strings
            .get("handle")
            .cloned()
            .unwrap_or_else(|| format!("{}Ref", s.ident));
        handles.insert(handle);
        let mut fields = BTreeSet::from([
            "ordinal".to_owned(),
            "located".to_owned(),
            "read_owned".to_owned(),
        ]);
        for f in &s.fields {
            assert!(valid_ident(&f.ident), "field {:?}", f.ident);
            let plain = f.ident.strip_prefix("r#").unwrap_or(&f.ident).to_owned();
            assert!(
                fields.insert(plain),
                "field {} twice in {}",
                f.ident,
                s.ident
            );
        }
    }
    assert!(idents.is_disjoint(&handles), "a handle named as a struct");
    assert_eq!(handles.len(), parsed.len(), "two handles with one name");
    let mut d = Describer {
        structs: parsed.iter().map(|s| (s.ident.as_str(), s)).collect(),
        out: BTreeMap::new(),
    };
    for s in &parsed {
        d.describe_struct(s);
    }
    d.out
}

#[test]
fn random_models_round_trip_through_the_generated_text() {
    let mut rng = Rng::new(0x5eed_c0de);
    for case in 0..400 {
        let schemas = random_model(&mut rng);
        let config = Config::new();
        let source = codegen::generate(&schemas, &config)
            .unwrap_or_else(|e| panic!("case {case}: {e}\n{schemas:#?}"));
        // Deterministic, whatever the order of the schemas.
        let mut shuffled = schemas.clone();
        for i in (1..shuffled.len()).rev() {
            shuffled.swap(i, rng.index(i + 1));
        }
        assert_eq!(
            codegen::generate(&shuffled, &config).unwrap(),
            source,
            "case {case}"
        );
        // Every name the derive reads is in a string literal: no schema
        // name reaches the text outside one (line breaks end nothing).
        assert!(!source.contains("\n*/"), "case {case}");

        let described = check(&source);
        // Every collection is reachable from a struct, but a collection
        // nobody references is not: compare what is reachable.
        let expected: BTreeMap<String, Schema> = schemas
            .iter()
            .filter(|s| described.contains_key(s.name()) || matches!(s, Schema::Object(_)))
            .map(|s| (s.name().to_owned(), s.clone()))
            .collect();
        assert_eq!(described, expected, "case {case}\n{source}");
        let unreferenced: Vec<&Schema> = schemas
            .iter()
            .filter(|s| !described.contains_key(s.name()))
            .collect();
        for s in unreferenced {
            assert!(
                !matches!(s, Schema::Object(_)),
                "case {case}: {} not generated",
                s.name()
            );
        }
    }
}

#[test]
fn missing_types_are_placeholders_when_allowed() {
    let mut rng = Rng::new(7);
    for case in 0..200 {
        let schemas = random_model(&mut rng);
        if schemas.len() < 2 {
            continue;
        }
        // Leave a type out, as a filter does.
        let left_out = rng.index(schemas.len());
        let kept: Vec<Schema> = schemas
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != left_out)
            .map(|(_, s)| s.clone())
            .collect();
        let strict = codegen::generate(&kept, &Config::new());
        let lenient = codegen::generate(&kept, &Config::new().allow_missing_types(true))
            .unwrap_or_else(|e| panic!("case {case}: {e}"));
        let referenced = kept.iter().any(|s| match s {
            Schema::Object(o) => o
                .fields()
                .iter()
                .any(|f| f.field_type().referenced_type() == Some(schemas[left_out].name())),
            Schema::List(l) => l.element_type() == schemas[left_out].name(),
            Schema::Set(x) => x.element_type() == schemas[left_out].name(),
            Schema::Map(m) => [m.key_type(), m.value_type()].contains(&schemas[left_out].name()),
        });
        if referenced {
            assert!(
                matches!(strict, Err(codegen::Error::MissingType { .. })),
                "case {case}: {strict:?}"
            );
            // The placeholder is a struct without fields, read back as an
            // object type without fields.
            let described = check(&lenient);
            let placeholder = &described[schemas[left_out].name()];
            assert!(
                matches!(placeholder, Schema::Object(o) if o.fields().is_empty()),
                "case {case}: {placeholder:?}"
            );
        } else {
            assert_eq!(strict.unwrap(), lenient, "case {case}");
        }
    }
}
