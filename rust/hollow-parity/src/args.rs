// SPDX-License-Identifier: Apache-2.0

//! The command line of the driver protocol: `--name value` flags, anything
//! else positional.

use std::collections::HashMap;
use std::fmt;

/// A command's flags and positional arguments.
#[derive(Debug, Default)]
pub(crate) struct Args {
    flags: HashMap<String, String>,
    positional: Vec<String>,
}

/// A command line that does not fit the command.
#[derive(Debug)]
pub(crate) struct ArgError(String);

impl fmt::Display for ArgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ArgError {}

impl Args {
    /// Parses the arguments after the command name. A flag given twice
    /// keeps its last value, as in the Go driver.
    pub(crate) fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<Args, ArgError> {
        let mut out = Args::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.strip_prefix("--") {
                Some(name) => {
                    let value = args
                        .next()
                        .ok_or_else(|| ArgError(format!("missing value for --{name}")))?;
                    out.flags.insert(name.to_owned(), value);
                }
                None => out.positional.push(arg),
            }
        }
        Ok(out)
    }

    /// The value of a flag that must be given.
    pub(crate) fn require(&self, name: &str) -> Result<&str, ArgError> {
        self.get(name)
            .ok_or_else(|| ArgError(format!("missing --{name}")))
    }

    /// The value of a flag, if given.
    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.flags.get(name).map(String::as_str)
    }

    /// The value of an integer flag, `default` when it is not given.
    pub(crate) fn int(&self, name: &str, default: i64) -> Result<i64, ArgError> {
        match self.get(name) {
            None => Ok(default),
            Some(v) => v
                .parse()
                .map_err(|_| ArgError(format!("--{name}: not an integer: {v}"))),
        }
    }

    /// The flags given, by name (without `--`), in no particular order.
    pub(crate) fn flags(&self) -> impl Iterator<Item = (&str, &str)> {
        self.flags.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// The positional arguments.
    pub(crate) fn positional(&self) -> &[String] {
        &self.positional
    }

    /// Refuses a flag the command does not know, so that a misspelt flag
    /// fails the command instead of being ignored.
    pub(crate) fn allow_only(&self, known: &[&str]) -> Result<(), ArgError> {
        let mut unknown: Vec<&str> = self
            .flags
            .keys()
            .map(String::as_str)
            .filter(|name| !known.contains(name))
            .collect();
        unknown.sort_unstable();
        match unknown.first() {
            None => Ok(()),
            Some(name) => Err(ArgError(format!("unknown flag --{name}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Args, ArgError> {
        Args::parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn flags_and_positionals() {
        let a = parse(&[
            "--blobs",
            "dir",
            "snapshot:1",
            "--iterations",
            "3",
            "delta:1-2",
        ])
        .unwrap();
        assert_eq!(a.require("blobs").unwrap(), "dir");
        assert_eq!(a.int("iterations", 5).unwrap(), 3);
        assert_eq!(a.int("missing", 5).unwrap(), 5);
        assert_eq!(a.positional(), ["snapshot:1", "delta:1-2"]);
        assert_eq!(a.require("out").unwrap_err().to_string(), "missing --out");
        assert!(
            parse(&["--iterations", "x"])
                .unwrap()
                .int("iterations", 1)
                .is_err()
        );
        assert_eq!(
            parse(&["--out"]).unwrap_err().to_string(),
            "missing value for --out"
        );
        assert!(a.allow_only(&["blobs", "iterations"]).is_ok());
        assert_eq!(
            a.allow_only(&["blobs"]).unwrap_err().to_string(),
            "unknown flag --iterations"
        );
        assert_eq!(
            parse(&["--a", "1", "--a", "2"])
                .unwrap()
                .require("a")
                .unwrap(),
            "2"
        );
    }
}
