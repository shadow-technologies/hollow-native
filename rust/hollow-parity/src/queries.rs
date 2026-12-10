// SPDX-License-Identifier: Apache-2.0

//! The queries file of `query` (`--queries FILE`, `parity/README.md`):
//! `{"queries": [{"kind", "type", "fields", "select", "match", "keys"}]}`.
//!
//! Keys are tuples of JSON scalars. They are written back into the output
//! as they were given (the Go driver prints a `json.Number` as its source
//! text), so the file is read with the source text of floating-point numbers
//! kept ([`Options::float_text`]) and rendered with
//! [`crate::json::write_key_tuple`].

// Removed when the commands that use this module are written.
#![allow(dead_code)]

use std::path::Path;

use crate::input::{InputError, Members, read_json};
use crate::json::{Options, Value};

/// What a query asks of the state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueryKind {
    /// `primaryKey`: look keys up in a primary-key index over `fields`.
    PrimaryKey,
    /// `hash`: look keys up in a hash index that matches on `match`.
    Hash,
    /// `setFind`: look keys up by a set type's hash key in every set of it.
    SetFind,
    /// `mapFind`: look keys up by a map type's hash key in every map of it.
    MapFind,
}

impl QueryKind {
    /// The kind a protocol name stands for.
    pub(crate) fn parse(name: &str) -> Option<QueryKind> {
        Some(match name {
            "primaryKey" => QueryKind::PrimaryKey,
            "hash" => QueryKind::Hash,
            "setFind" => QueryKind::SetFind,
            "mapFind" => QueryKind::MapFind,
            _ => return None,
        })
    }

    /// The protocol's name for the kind, as the output prints it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            QueryKind::PrimaryKey => "primaryKey",
            QueryKind::Hash => "hash",
            QueryKind::SetFind => "setFind",
            QueryKind::MapFind => "mapFind",
        }
    }
}

/// One query.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Query {
    /// What it asks.
    pub(crate) kind: QueryKind,
    /// The type queried.
    pub(crate) type_name: String,
    /// The index's field paths: `fields` of a `primaryKey` query, `match` of
    /// a `hash` query, none for the others.
    pub(crate) fields: Vec<String>,
    /// The field a hash index selects (`select`; empty for the record
    /// itself). Only `hash` queries have one.
    pub(crate) select: String,
    /// The key tuples to look up, each a list of scalars: numbers (with
    /// their source text), strings and booleans.
    pub(crate) keys: Vec<Vec<Value>>,
}

/// The queries of a file.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Queries {
    /// The queries, in file order.
    pub(crate) queries: Vec<Query>,
}

impl Queries {
    /// Reads the queries file at `path`.
    pub(crate) fn load(path: &Path) -> Result<Queries, InputError> {
        let options = Options {
            float_text: true,
            ..Options::default()
        };
        let root = read_json(path, options)?;
        Queries::from_value(&root, &path.display().to_string())
    }

    /// Reads parsed queries; `location` names the document in errors. For
    /// keys to be written back verbatim, the document must have been
    /// parsed with [`Options::float_text`].
    pub(crate) fn from_value(root: &Value, location: &str) -> Result<Queries, InputError> {
        let queries = Members::of(root, location)?
            .array("queries")?
            .iter()
            .enumerate()
            .map(|(i, query)| Query::from_value(query, &format!("{location}: queries[{i}]")))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Queries { queries })
    }
}

impl Query {
    fn from_value(value: &Value, location: &str) -> Result<Query, InputError> {
        let members = Members::of(value, location)?;
        let name = members.str("kind")?;
        let kind = QueryKind::parse(name)
            .ok_or_else(|| members.invalid("kind", format_args!("unknown query kind {name:?}")))?;
        let type_name = members.str("type")?.to_owned();
        let fields_member = match kind {
            QueryKind::PrimaryKey => Some("fields"),
            QueryKind::Hash => Some("match"),
            QueryKind::SetFind | QueryKind::MapFind => None,
        };
        let fields = match fields_member {
            Some(member) => {
                let fields = members.opt_strings(member)?.unwrap_or_default();
                if fields.is_empty() {
                    return Err(members.missing(member));
                }
                fields
            }
            None => Vec::new(),
        };
        let select = match kind {
            QueryKind::Hash => members.opt_str("select")?.unwrap_or("").to_owned(),
            _ => String::new(),
        };
        let mut keys = Vec::new();
        for (i, key) in members
            .opt_array("keys")?
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            let tuple = key.as_array().ok_or_else(|| {
                members.mismatch(&format!("keys[{i}]"), "an array of scalars", key)
            })?;
            for (j, scalar) in tuple.iter().enumerate() {
                if matches!(scalar, Value::Null | Value::Array(_) | Value::Object(_)) {
                    return Err(members.mismatch(
                        &format!("keys[{i}][{j}]"),
                        "a number, string or boolean",
                        scalar,
                    ));
                }
            }
            keys.push(tuple.to_vec());
        }
        Ok(Query {
            kind,
            type_name,
            fields,
            select,
            keys,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    fn queries(text: &str) -> Result<Queries, InputError> {
        let options = Options {
            float_text: true,
            ..Options::default()
        };
        let root = json::parse_with(text.as_bytes(), options).unwrap();
        Queries::from_value(&root, "queries.json")
    }

    #[test]
    fn reads_the_four_kinds() {
        let q = queries(
            r#"{"queries":[
              {"kind":"primaryKey","type":"Movie","fields":["id"],"keys":[[1],[9223372036854775807],[-2]],"match":null},
              {"kind":"hash","type":"Movie","select":"","match":["year","studio.name"],"fields":null,
               "keys":[[2001,"a \u00e9"],[1.5,true]]},
              {"kind":"setFind","type":"SetOfCast","keys":[[3],["x"]],"extra":{}},
              {"kind":"mapFind","type":"MapOfCastToInteger","keys":[]}
            ],"extra":1}"#,
        )
        .unwrap()
        .queries;
        assert_eq!(q.len(), 4);
        assert_eq!(q[0].kind, QueryKind::PrimaryKey);
        assert_eq!(q[0].type_name, "Movie");
        assert_eq!(q[0].fields, ["id"]);
        assert_eq!(q[0].keys.len(), 3);
        assert_eq!(q[0].keys[1][0].as_i64(), Some(i64::MAX));
        assert_eq!(q[1].kind, QueryKind::Hash);
        assert_eq!(q[1].fields, ["year", "studio.name"]);
        assert_eq!(q[1].select, "");
        assert_eq!(q[1].keys[0][1].as_str(), Some("a é"));
        assert_eq!(q[1].keys[1][1].as_bool(), Some(true));
        assert_eq!(q[2].kind, QueryKind::SetFind);
        assert!(q[2].fields.is_empty());
        assert_eq!(q[2].keys.len(), 2);
        assert_eq!(q[3].kind, QueryKind::MapFind);
        assert!(q[3].keys.is_empty());
        let names: Vec<&str> = q.iter().map(|q| q.kind.name()).collect();
        assert_eq!(names, ["primaryKey", "hash", "setFind", "mapFind"]);
        // A key is written back as it was given.
        let mut out = String::new();
        json::write_key_tuple(&mut out, &q[1].keys[1]);
        assert_eq!(out, "[1.5,true]");
        out.clear();
        json::write_key_tuple(&mut out, &q[1].keys[0]);
        assert_eq!(out, r#"[2001,"a \u00e9"]"#);
        assert!(queries(r#"{"queries":[]}"#).unwrap().queries.is_empty());
    }

    #[test]
    fn errors_name_the_member() {
        let cases: &[(&str, &str)] = &[
            ("{}", "queries.json: queries: missing required member"),
            (
                r#"{"queries":[3]}"#,
                "queries.json: queries[0]: expected an object, found number",
            ),
            (
                r#"{"queries":[{}]}"#,
                "queries.json: queries[0]: kind: missing required member",
            ),
            (
                r#"{"queries":[{"kind":"scan","type":"A"}]}"#,
                "queries.json: queries[0]: kind: unknown query kind \"scan\"",
            ),
            (
                r#"{"queries":[{"kind":"setFind"}]}"#,
                "queries.json: queries[0]: type: missing required member",
            ),
            (
                r#"{"queries":[{"kind":"primaryKey","type":"A","keys":[]}]}"#,
                "queries.json: queries[0]: fields: missing required member",
            ),
            (
                r#"{"queries":[{"kind":"hash","type":"A","fields":["id"],"keys":[]}]}"#,
                "queries.json: queries[0]: match: missing required member",
            ),
            (
                r#"{"queries":[{"kind":"hash","type":"A","match":[1]}]}"#,
                "queries.json: queries[0]: match[0]: expected a string, found number",
            ),
            (
                r#"{"queries":[{"kind":"hash","type":"A","match":["a"],"select":4}]}"#,
                "queries.json: queries[0]: select: expected a string, found number",
            ),
            (
                r#"{"queries":[{"kind":"setFind","type":"A","keys":{}}]}"#,
                "queries.json: queries[0]: keys: expected an array, found object",
            ),
            (
                r#"{"queries":[{"kind":"setFind","type":"A","keys":[1]}]}"#,
                "queries.json: queries[0]: keys[0]: expected an array of scalars, found number",
            ),
            (
                r#"{"queries":[{"kind":"setFind","type":"A","keys":[[1,2],[3,[4]]]}]}"#,
                "queries.json: queries[0]: keys[1][1]: expected a number, string or boolean, found array",
            ),
            (
                r#"{"queries":[{"kind":"setFind","type":"A","keys":[[null]]}]}"#,
                "queries.json: queries[0]: keys[0][0]: expected a number, string or boolean, found null",
            ),
        ];
        for (text, message) in cases {
            assert_eq!(queries(text).unwrap_err().to_string(), *message, "{text}");
        }
    }
}
