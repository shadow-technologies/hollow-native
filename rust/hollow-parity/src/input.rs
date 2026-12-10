// SPDX-License-Identifier: Apache-2.0

//! Reading the protocol's input files (scenario, filter, queries) out of
//! parsed JSON: one error type, and typed access to an object's members
//! whose errors name the file, the place in it and the member.
//!
//! The Go and Java drivers read these files leniently: members they do not
//! know are ignored and a `null` member is a missing one. This reader does
//! the same, and is strict only where those drivers would fail later: a
//! required member that is missing or of the wrong type is an error here.

// Removed when the commands that use this module are written.
#![allow(dead_code)]

use std::fmt;
use std::path::Path;

use crate::json::{self, Object, Value};

/// An input file that cannot be read or does not fit the protocol. The
/// message names the file and, where it can, the member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InputError(String);

impl InputError {
    /// An error with this message.
    pub(crate) fn new(message: impl Into<String>) -> InputError {
        InputError(message.into())
    }

    /// The error with `context` in front of its message.
    pub(crate) fn within(self, context: &str) -> InputError {
        InputError(format!("{context}: {}", self.0))
    }
}

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for InputError {}

/// The error for a value that should be an object and is not.
pub(crate) fn not_an_object(location: &str, found: &Value) -> InputError {
    let kind = found.kind();
    if location.is_empty() {
        InputError::new(format!("expected an object, found {kind}"))
    } else {
        InputError::new(format!("{location}: expected an object, found {kind}"))
    }
}

/// Reads and parses a JSON file, with the file's name in any error.
pub(crate) fn read_json(path: &Path, options: json::Options) -> Result<Value, InputError> {
    let bytes =
        std::fs::read(path).map_err(|e| InputError::new(format!("{}: {e}", path.display())))?;
    json::parse_with(&bytes, options)
        .map_err(|e| InputError::new(format!("{}: {e}", path.display())))
}

/// An object whose members are read as typed values. `location` says where
/// the object is (`scenario.json: cycles[2]`) and starts every error.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Members<'a> {
    object: &'a Object,
    location: &'a str,
}

impl<'a> Members<'a> {
    /// Reads `object`, which sits at `location`.
    pub(crate) fn new(object: &'a Object, location: &'a str) -> Members<'a> {
        Members { object, location }
    }

    /// Reads `value`, which must be an object.
    pub(crate) fn of(value: &'a Value, location: &'a str) -> Result<Members<'a>, InputError> {
        match value {
            Value::Object(object) => Ok(Members::new(object, location)),
            other => Err(not_an_object(location, other)),
        }
    }

    /// An error message about `key`, starting with the location if there
    /// is one.
    fn about(&self, key: &str, problem: impl fmt::Display) -> InputError {
        if self.location.is_empty() {
            InputError::new(format!("{key}: {problem}"))
        } else {
            InputError::new(format!("{}: {key}: {problem}", self.location))
        }
    }

    /// The error for a member of the wrong kind.
    pub(crate) fn mismatch(&self, key: &str, expected: &str, found: &Value) -> InputError {
        self.about(
            key,
            format_args!("expected {expected}, found {}", found.kind()),
        )
    }

    /// The error for a member with a value out of range.
    pub(crate) fn invalid(&self, key: &str, problem: impl fmt::Display) -> InputError {
        self.about(key, problem)
    }

    /// The error for a missing member.
    pub(crate) fn missing(&self, key: &str) -> InputError {
        self.about(key, "missing required member")
    }

    /// The member, `None` when it is absent or `null`.
    pub(crate) fn get(&self, key: &str) -> Option<&'a Value> {
        self.object.get(key).filter(|v| !v.is_null())
    }

    /// The member, which must be there.
    pub(crate) fn required(&self, key: &str) -> Result<&'a Value, InputError> {
        self.get(key).ok_or_else(|| self.missing(key))
    }

    /// An optional string.
    pub(crate) fn opt_str(&self, key: &str) -> Result<Option<&'a str>, InputError> {
        self.get(key)
            .map(|v| v.as_str().ok_or_else(|| self.mismatch(key, "a string", v)))
            .transpose()
    }

    /// A required string.
    pub(crate) fn str(&self, key: &str) -> Result<&'a str, InputError> {
        self.opt_str(key)?.ok_or_else(|| self.missing(key))
    }

    /// An optional boolean.
    pub(crate) fn opt_bool(&self, key: &str) -> Result<Option<bool>, InputError> {
        self.get(key)
            .map(|v| {
                v.as_bool()
                    .ok_or_else(|| self.mismatch(key, "a boolean", v))
            })
            .transpose()
    }

    /// An optional integer. A number with a fraction or exponent, or
    /// beyond `i64`, is not one (Go's `ParseInt` and Java's `parseLong`
    /// refuse it as well).
    pub(crate) fn opt_i64(&self, key: &str) -> Result<Option<i64>, InputError> {
        self.get(key)
            .map(|v| {
                v.as_i64()
                    .ok_or_else(|| self.mismatch(key, "an integer", v))
            })
            .transpose()
    }

    /// A required integer.
    pub(crate) fn i64(&self, key: &str) -> Result<i64, InputError> {
        self.opt_i64(key)?.ok_or_else(|| self.missing(key))
    }

    /// An optional array.
    pub(crate) fn opt_array(&self, key: &str) -> Result<Option<&'a [Value]>, InputError> {
        self.get(key)
            .map(|v| {
                v.as_array()
                    .ok_or_else(|| self.mismatch(key, "an array", v))
            })
            .transpose()
    }

    /// A required array.
    pub(crate) fn array(&self, key: &str) -> Result<&'a [Value], InputError> {
        self.opt_array(key)?.ok_or_else(|| self.missing(key))
    }

    /// An optional object.
    pub(crate) fn opt_object(&self, key: &str) -> Result<Option<&'a Object>, InputError> {
        self.get(key)
            .map(|v| {
                v.as_object()
                    .ok_or_else(|| self.mismatch(key, "an object", v))
            })
            .transpose()
    }

    /// An optional array of strings.
    pub(crate) fn opt_strings(&self, key: &str) -> Result<Option<Vec<String>>, InputError> {
        let Some(items) = self.opt_array(key)? else {
            return Ok(None);
        };
        items
            .iter()
            .enumerate()
            .map(|(i, v)| {
                v.as_str().map(str::to_owned).ok_or_else(|| {
                    self.about(
                        &format!("{key}[{i}]"),
                        format_args!("expected a string, found {}", v.kind()),
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(text: &str) -> Value {
        json::parse(text).unwrap()
    }

    #[test]
    fn typed_members_and_their_errors() {
        let v = object(r#"{"s":"x","n":5,"f":1.5,"b":true,"a":[1],"o":{},"z":null,"l":["a",2]}"#);
        let m = Members::of(&v, "file.json: item").unwrap();
        assert_eq!(m.str("s").unwrap(), "x");
        assert_eq!(m.i64("n").unwrap(), 5);
        assert_eq!(m.opt_bool("b").unwrap(), Some(true));
        assert_eq!(m.array("a").unwrap().len(), 1);
        assert!(m.opt_object("o").unwrap().is_some());
        // Null and absent are the same.
        assert_eq!(m.opt_str("z").unwrap(), None);
        assert_eq!(m.opt_str("nope").unwrap(), None);
        assert_eq!(
            m.str("z").unwrap_err().to_string(),
            "file.json: item: z: missing required member"
        );
        assert_eq!(
            m.str("n").unwrap_err().to_string(),
            "file.json: item: n: expected a string, found number"
        );
        assert_eq!(
            m.i64("f").unwrap_err().to_string(),
            "file.json: item: f: expected an integer, found number"
        );
        assert_eq!(
            m.opt_bool("s").unwrap_err().to_string(),
            "file.json: item: s: expected a boolean, found string"
        );
        assert_eq!(
            m.opt_strings("l").unwrap_err().to_string(),
            "file.json: item: l[1]: expected a string, found number"
        );
        assert_eq!(
            m.opt_array("o").unwrap_err().to_string(),
            "file.json: item: o: expected an array, found object"
        );
        assert_eq!(
            Members::of(&Value::Null, "here").unwrap_err().to_string(),
            "here: expected an object, found null"
        );
        assert_eq!(
            InputError::new("bad").within("outer").to_string(),
            "outer: bad"
        );
    }

    #[test]
    fn reading_a_file_names_it() {
        let missing = Path::new("/no/such/dir/scenario.json");
        let e = read_json(missing, json::Options::default()).unwrap_err();
        assert!(
            e.to_string().starts_with("/no/such/dir/scenario.json: "),
            "{e}"
        );
    }
}
