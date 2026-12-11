// SPDX-License-Identifier: Apache-2.0

//! The identifier rules of the generator: Rust identifiers from Hollow
//! names, collision-free, and the derive's naming rules the output relies
//! on (a field's default Hollow name, a collection's default type name).

use std::collections::HashSet;

/// Words of a name: runs of ASCII letters and digits, split where any other
/// character is and before an upper-case letter that follows a lower-case
/// letter or a digit (`movie_title` and `movieTitle` are `movie`, `title`;
/// `HTTPServer` is one word).
fn words(name: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = None;
    let mut prev: Option<char> = None;
    for (i, c) in name.char_indices() {
        if !c.is_ascii_alphanumeric() {
            if let Some(s) = start.take() {
                out.push(&name[s..i]);
            }
            prev = None;
            continue;
        }
        if c.is_ascii_uppercase()
            && prev.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit())
        {
            if let Some(s) = start.take() {
                out.push(&name[s..i]);
            }
        }
        start.get_or_insert(i);
        prev = Some(c);
    }
    if let Some(s) = start {
        out.push(&name[s..]);
    }
    out
}

/// The type names a generated struct cannot take, because the output, or
/// code beside it, names the prelude item: the prelude's types, traits and
/// variants. A type named so gets an `H` prefix (`String` is `HString`, as
/// Java's generated API names it).
const PRELUDE: &[&str] = &[
    "AsMut",
    "AsRef",
    "Box",
    "Clone",
    "Copy",
    "Debug",
    "Default",
    "DoubleEndedIterator",
    "Drop",
    "Eq",
    "Err",
    "ExactSizeIterator",
    "Extend",
    "Fn",
    "FnMut",
    "FnOnce",
    "From",
    "FromIterator",
    "Future",
    "Hash",
    "Into",
    "IntoFuture",
    "IntoIterator",
    "Iterator",
    "None",
    "Ok",
    "Option",
    "Ord",
    "PartialEq",
    "PartialOrd",
    "Result",
    "Self",
    "Send",
    "Sized",
    "Some",
    "String",
    "Sync",
    "ToOwned",
    "ToString",
    "TryFrom",
    "TryInto",
    "Unpin",
    "Vec",
];

/// The methods of a generated handle besides its getters: a field takes
/// another identifier (the derive refuses these).
pub(super) const HANDLE_METHODS: &[&str] = &["ordinal", "located", "read_owned"];

/// A type's identifier before collisions are resolved: the name's words,
/// each starting upper case (the rest kept, so that `Foo` and `FOO` stay
/// apart), `X` before a leading digit, `Record` for a name without a
/// letter or digit, and `H` before a prelude name.
pub(super) fn type_ident(name: &str) -> String {
    let mut out = String::new();
    for word in words(name) {
        if out.is_empty() && word.starts_with(|c: char| c.is_ascii_digit()) {
            out.push('X');
        }
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            out.push_str(chars.as_str());
        }
    }
    if out.is_empty() {
        return "Record".to_owned();
    }
    if PRELUDE.contains(&out.as_str()) {
        out.insert(0, 'H');
    }
    out
}

/// Rust's keywords, strict and reserved (2024 edition), which a field
/// takes as a raw identifier.
const KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "Self", "static", "struct", "super", "trait", "true", "try", "type",
    "typeof", "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

/// The keywords that cannot be raw identifiers: a field named so takes a
/// trailing underscore, which the derive's default naming drops again.
const NOT_RAW: &[&str] = &["crate", "self", "Self", "super"];

/// A field's identifier before collisions are resolved: the name's leading
/// underscores, then its words in lower case joined by underscores
/// (`releaseYear` is `release_year`), `x` before a leading digit, `field`
/// for a name without a letter or digit. Keywords are made raw (`r#type`)
/// by [`raw`].
pub(super) fn field_ident(name: &str) -> String {
    let underscores = name.len() - name.trim_start_matches('_').len();
    let mut out = "_".repeat(underscores);
    let mut first = true;
    for word in words(name) {
        if first {
            if word.starts_with(|c: char| c.is_ascii_digit()) {
                out.push('x');
            }
            first = false;
        } else {
            out.push('_');
        }
        out.push_str(&word.to_ascii_lowercase());
    }
    if out.chars().all(|c| c == '_') {
        // No word: `_` alone is not an identifier, and `__` reads badly.
        out = "field".to_owned();
    }
    out
}

/// `ident` as written in source: raw for a keyword that can be, with a
/// trailing underscore for one that cannot.
pub(super) fn raw(ident: &str) -> String {
    if NOT_RAW.contains(&ident) {
        format!("{ident}_")
    } else if KEYWORDS.contains(&ident) {
        format!("r#{ident}")
    } else {
        ident.to_owned()
    }
}

/// Identifiers handed out in one scope: a name taken already gets trailing
/// underscores until it is free.
#[derive(Default)]
pub(super) struct Namespace(HashSet<String>);

impl Namespace {
    /// Reserves `name` without handing it out.
    pub(super) fn reserve(&mut self, name: &str) {
        self.0.insert(name.to_owned());
    }

    /// The first of `name`, `name_`, `name__`, ... not taken yet, taken now:
    /// for fields.
    pub(super) fn claim(&mut self, name: &str) -> String {
        let mut name = name.to_owned();
        while !self.0.insert(name.clone()) {
            name.push('_');
        }
        name
    }

    /// The first of `name`, `name2`, `name3`, ... not taken yet, taken now:
    /// for types, whose names Rust wants in camel case (and whose handles
    /// append `Ref`).
    pub(super) fn claim_numbered(&mut self, name: &str) -> String {
        if self.0.insert(name.to_owned()) {
            return name.to_owned();
        }
        (2u64..)
            .map(|n| format!("{name}{n}"))
            .find(|candidate| self.0.insert(candidate.clone()))
            .expect("a free name")
    }
}

/// The derive's default Hollow name of a field (see the `model` module
/// documentation): the Rust name without `r#`, leading underscores kept,
/// the rest split at underscores, empty parts dropped, every part after the
/// first starting upper case.
pub(super) fn lower_camel_case(ident: &str) -> String {
    let ident = ident.strip_prefix("r#").unwrap_or(ident);
    let rest = ident.trim_start_matches('_');
    let mut out = ident[..ident.len() - rest.len()].to_owned();
    for (i, part) in rest.split('_').filter(|p| !p.is_empty()).enumerate() {
        if i == 0 {
            out.push_str(part);
            continue;
        }
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    out
}

/// A Rust string literal of `s`, escaped so that any text, line breaks and
/// quotes included, stays inside it.
pub(super) fn string_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            ' '..='~' => out.push(c),
            _ => {
                use std::fmt::Write as _;
                write!(out, "\\u{{{:x}}}", u32::from(c)).expect("writing to a String");
            }
        }
    }
    out.push('"');
    out
}

/// `text` as a Markdown code span, for documentation: whatever it holds
/// (backticks, HTML, Markdown, line breaks) renders as the literal text.
/// Line breaks and other control characters are written as escapes
/// (`\n`, `\u{2028}`), so that the span stays on its line; the span's
/// backtick fence is longer than any run of backticks in the text, and a
/// text that starts or ends with a backtick or a space is padded with a
/// space on each side, which Markdown strips.
pub(super) fn doc_code(text: &str) -> String {
    let mut inner = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' => inner.push_str("\\n"),
            '\r' => inner.push_str("\\r"),
            '\t' => inner.push_str("\\t"),
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => {
                use std::fmt::Write as _;
                write!(inner, "\\u{{{:x}}}", u32::from(c)).expect("writing to a String");
            }
            c => inner.push(c),
        }
    }
    let fence = "`".repeat(longest_backtick_run(&inner) + 1);
    let edges = [' ', '`'];
    let pad = if inner.is_empty() || inner.starts_with(edges) || inner.ends_with(edges) {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{inner}{pad}{fence}")
}

/// `text` as a fenced Markdown code block (`text` language): its lines
/// render as they are, the fence being longer than any run of backticks in
/// them, so that no line can close it.
pub(super) fn doc_code_block(text: &str) -> String {
    let fence = "`".repeat((longest_backtick_run(text) + 1).max(3));
    format!("{fence}text\n{text}\n{fence}")
}

fn longest_backtick_run(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_identifiers() {
        for (name, ident) in [
            ("Movie", "Movie"),
            ("movie_title", "MovieTitle"),
            ("movieTitle", "MovieTitle"),
            ("SetOfString", "SetOfString"),
            ("HTTPServer", "HTTPServer"),
            ("FOO", "FOO"),
            ("2d", "X2d"),
            ("", "Record"),
            ("-", "Record"),
            ("String", "HString"),
            ("Option", "HOption"),
            ("string", "HString"),
            ("vec", "HVec"),
            ("Self", "HSelf"),
            ("Été", "T"),
            ("a\nb", "AB"),
        ] {
            assert_eq!(type_ident(name), ident, "{name:?}");
        }
    }

    #[test]
    fn field_identifiers() {
        for (name, ident) in [
            ("releaseYear", "release_year"),
            ("id", "id"),
            ("actorID", "actor_id"),
            ("_name", "_name"),
            ("f01", "f01"),
            ("2d", "x2d"),
            ("__", "field"),
            ("", "field"),
            ("a b", "a_b"),
            ("type", "type"),
        ] {
            assert_eq!(field_ident(name), ident, "{name:?}");
        }
        assert_eq!(raw("type"), "r#type");
        assert_eq!(raw("gen"), "r#gen");
        assert_eq!(raw("self"), "self_");
        assert_eq!(raw("union"), "union");
        // The derive names a trailing-underscore field without it.
        assert_eq!(lower_camel_case("self_"), "self");
        assert_eq!(lower_camel_case("r#type"), "type");
        assert_eq!(lower_camel_case("release_year"), "releaseYear");
    }

    #[test]
    fn collisions_take_underscores() {
        let mut ns = Namespace::default();
        ns.reserve("ordinal");
        assert_eq!(ns.claim("ordinal"), "ordinal_");
        assert_eq!(ns.claim("a"), "a");
        assert_eq!(ns.claim("a"), "a_");
        assert_eq!(ns.claim("a"), "a__");
        ns.reserve("T2");
        assert_eq!(ns.claim_numbered("T"), "T");
        assert_eq!(ns.claim_numbered("T"), "T3");
    }

    #[test]
    fn documentation_code_holds_any_text() {
        assert_eq!(doc_code("Movie"), "`Movie`");
        assert_eq!(doc_code("a`b"), "``a`b``");
        assert_eq!(doc_code(" pad"), "`  pad `");
        assert_eq!(doc_code("```"), "```` ``` ````");
        assert_eq!(doc_code("a\nb\u{2028}\u{7}"), "`a\\nb\\u{2028}\\u{7}`");
        assert_eq!(doc_code_block("x"), "```text\nx\n```");
        assert_eq!(doc_code_block("a ```` b"), "`````text\na ```` b\n`````");
    }

    #[test]
    fn string_literals_hold_any_text() {
        assert_eq!(string_literal("a\"b\\c"), r#""a\"b\\c""#);
        assert_eq!(
            string_literal("x\n*/\u{2028}é\t"),
            r#""x\n*/\u{2028}\u{e9}\t""#
        );
    }
}
