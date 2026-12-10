// SPDX-License-Identifier: Apache-2.0

//! The filter file of `dump` and `query` (`--filter FILE`,
//! `parity/README.md`): `{"rules": [{"op": ..., "type": ..., "field": ...}]}`,
//! the ordered calls of Hollow's `TypeFilter` builder.

// Removed when the commands that use this module are written.
#![allow(dead_code)]

use std::path::Path;

use crate::input::{InputError, Members, read_json};
use crate::json::{Options, Value};

/// One operation of the type filter builder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FilterOp {
    /// `includeAll`.
    IncludeAll,
    /// `excludeAll`.
    ExcludeAll,
    /// `include`: a type, or one field of it.
    Include,
    /// `includeRecursive`: a type or field and everything it references.
    IncludeRecursive,
    /// `exclude`: a type, or one field of it.
    Exclude,
    /// `excludeRecursive`: a type or field and everything it references.
    ExcludeRecursive,
}

impl FilterOp {
    /// The operation a protocol name stands for.
    pub(crate) fn parse(name: &str) -> Option<FilterOp> {
        Some(match name {
            "includeAll" => FilterOp::IncludeAll,
            "excludeAll" => FilterOp::ExcludeAll,
            "include" => FilterOp::Include,
            "includeRecursive" => FilterOp::IncludeRecursive,
            "exclude" => FilterOp::Exclude,
            "excludeRecursive" => FilterOp::ExcludeRecursive,
            _ => return None,
        })
    }

    /// Whether the operation names a type; `includeAll` and `excludeAll`
    /// do not.
    pub(crate) fn takes_type(self) -> bool {
        !matches!(self, FilterOp::IncludeAll | FilterOp::ExcludeAll)
    }
}

/// One rule of a filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FilterRule {
    /// What to do.
    pub(crate) op: FilterOp,
    /// The type the rule is about; present for every operation but
    /// `includeAll` and `excludeAll`.
    pub(crate) type_name: Option<String>,
    /// The field of the type, when the rule is about one field (absent or
    /// empty means the whole type, as in the Go driver).
    pub(crate) field: Option<String>,
}

/// A filter: rules to apply in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Filter {
    /// The rules, in file order.
    pub(crate) rules: Vec<FilterRule>,
}

impl Filter {
    /// Reads the filter file at `path`.
    pub(crate) fn load(path: &Path) -> Result<Filter, InputError> {
        let root = read_json(path, Options::default())?;
        Filter::from_value(&root, &path.display().to_string())
    }

    /// Reads a parsed filter; `location` names the document in errors.
    pub(crate) fn from_value(root: &Value, location: &str) -> Result<Filter, InputError> {
        let members = Members::of(root, location)?;
        let rules = members
            .array("rules")?
            .iter()
            .enumerate()
            .map(|(i, rule)| {
                let place = format!("{location}: rules[{i}]");
                let rule = Members::of(rule, &place)?;
                let name = rule.str("op")?;
                let op = FilterOp::parse(name).ok_or_else(|| {
                    rule.invalid("op", format_args!("unknown filter operation {name:?}"))
                })?;
                let type_name = rule.opt_str("type")?.map(str::to_owned);
                if op.takes_type() && type_name.is_none() {
                    return Err(rule.missing("type"));
                }
                let field = rule
                    .opt_str("field")?
                    .filter(|f| !f.is_empty())
                    .map(str::to_owned);
                Ok(FilterRule {
                    op,
                    type_name,
                    field,
                })
            })
            .collect::<Result<Vec<_>, InputError>>()?;
        Ok(Filter { rules })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    fn filter(text: &str) -> Result<Filter, InputError> {
        Filter::from_value(&json::parse(text).unwrap(), "filter.json")
    }

    #[test]
    fn reads_every_operation() {
        let f = filter(
            r#"{"rules":[
                {"op":"excludeAll"},
                {"op":"includeAll","type":null,"field":null},
                {"op":"include","type":"Movie","field":"title","extra":1},
                {"op":"includeRecursive","type":"Movie"},
                {"op":"exclude","type":"Person","field":""},
                {"op":"excludeRecursive","type":"Studio"}
            ],"unknown":[1,2]}"#,
        )
        .unwrap();
        let rules: Vec<(FilterOp, Option<&str>, Option<&str>)> = f
            .rules
            .iter()
            .map(|r| (r.op, r.type_name.as_deref(), r.field.as_deref()))
            .collect();
        assert_eq!(
            rules,
            [
                (FilterOp::ExcludeAll, None, None),
                (FilterOp::IncludeAll, None, None),
                (FilterOp::Include, Some("Movie"), Some("title")),
                (FilterOp::IncludeRecursive, Some("Movie"), None),
                (FilterOp::Exclude, Some("Person"), None),
                (FilterOp::ExcludeRecursive, Some("Studio"), None),
            ]
        );
        assert!(filter(r#"{"rules":[]}"#).unwrap().rules.is_empty());
    }

    #[test]
    fn errors_name_the_member() {
        let cases: &[(&str, &str)] = &[
            ("[]", "filter.json: expected an object, found array"),
            ("{}", "filter.json: rules: missing required member"),
            (
                r#"{"rules":{}}"#,
                "filter.json: rules: expected an array, found object",
            ),
            (
                r#"{"rules":[1]}"#,
                "filter.json: rules[0]: expected an object, found number",
            ),
            (
                r#"{"rules":[{}]}"#,
                "filter.json: rules[0]: op: missing required member",
            ),
            (
                r#"{"rules":[{"op":3}]}"#,
                "filter.json: rules[0]: op: expected a string, found number",
            ),
            (
                r#"{"rules":[{"op":"drop","type":"A"}]}"#,
                "filter.json: rules[0]: op: unknown filter operation \"drop\"",
            ),
            (
                r#"{"rules":[{"op":"includeAll"},{"op":"include"}]}"#,
                "filter.json: rules[1]: type: missing required member",
            ),
            (
                r#"{"rules":[{"op":"exclude","type":"A","field":true}]}"#,
                "filter.json: rules[0]: field: expected a string, found boolean",
            ),
        ];
        for (text, message) in cases {
            assert_eq!(filter(text).unwrap_err().to_string(), *message, "{text}");
        }
    }

    #[test]
    fn loads_a_file() {
        let dir = std::env::temp_dir().join(format!("hollow-parity-filter-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("filter.json");
        std::fs::write(&path, r#"{"rules":[{"op":"include","type":"A"}]}"#).unwrap();
        assert_eq!(Filter::load(&path).unwrap().rules.len(), 1);
        std::fs::write(&path, r#"{"rules":[{"op":"include","type":"A"}"#).unwrap();
        let e = Filter::load(&path).unwrap_err().to_string();
        assert!(
            e.contains("filter.json") && e.contains("unexpected end"),
            "{e}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
