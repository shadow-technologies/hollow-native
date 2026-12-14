// SPDX-License-Identifier: Apache-2.0

use std::{error, fmt, io};

use super::validation::ValidationStatus;
use crate::blob::Blob;
use crate::{consumer, read, write};

/// Why a producer cycle, restore or initialization failed.
///
/// A failed cycle changes nothing consumers see: the producer returns to
/// the last announced state, and the next cycle continues the delta chain
/// from there (see [`Producer::run_cycle`](super::Producer::run_cycle)).
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The populate closure returned an error (its own type, boxed).
    Populate(Box<dyn error::Error + Send + Sync>),
    /// The write state refused a record, a type or a blob: a mapping
    /// error, a schema conflict, a refused value, a full type, or a failed
    /// blob write.
    Write(write::Error),
    /// The blob stager could not stage a blob of the cycle.
    Stage {
        /// The blob.
        blob: Blob,
        /// The stager's error.
        source: io::Error,
    },
    /// The publisher could not publish a blob of the cycle.
    Publish {
        /// The blob.
        blob: Blob,
        /// The publisher's error.
        source: io::Error,
    },
    /// A published blob could not be read back by the integrity check.
    ReadBack {
        /// The blob.
        blob: Blob,
        /// What went wrong.
        source: Box<read::Error>,
    },
    /// The integrity check found a list, set or map with the same name but
    /// a different schema in the previous state and the new snapshot.
    IncompatibleCollection {
        /// The name of the collection whose schema changed.
        type_name: String,
    },
    /// The integrity check found that a delta or reverse delta does not
    /// lead to the state the snapshot holds (Java's
    /// `ChecksumValidationException`): a bug, in the write state or the
    /// read path. The cycle's blobs are withdrawn.
    IntegrityCheck {
        /// The delta or reverse delta.
        blob: Blob,
        /// The checksum of the state it leads to.
        applied: i32,
        /// The checksum of the state it should lead to.
        expected: i32,
    },
    /// A validator failed or could not run (Java's
    /// `ValidationStatusException`): the status holds every validator's
    /// result, the passed ones included.
    Validation(ValidationStatus),
    /// The announcer could not announce the version. The version's blobs
    /// stay published, since the announcement may have reached consumers.
    Announce {
        /// The version.
        version: i64,
        /// The announcer's error.
        source: io::Error,
    },
    /// A restore could not load the requested version from the blob store.
    Restore {
        /// The version requested.
        version: i64,
        /// What went wrong, as a consumer reports it.
        source: Box<consumer::Error>,
    },
    /// The blob store does not reach the version a restore asked for
    /// exactly; Java's producer restores the nearest version below it, which
    /// would silently fork the delta chain.
    RestoreVersion {
        /// The version requested.
        requested: i64,
        /// The nearest version the store reaches, if any.
        reached: Option<i64>,
    },
    /// A restore was asked of a producer whose data model is not
    /// initialized: without it, the producer cannot tell which of the
    /// restored types it still produces (Java's `IllegalStateException`).
    NoDataModel,
    /// [`restore_from_state`](super::Producer::restore_from_state) was given
    /// a state read with a [`TypeFilter`](crate::read::TypeFilter) that
    /// left out a type or a field of its snapshot, such as the state of a
    /// consumer configured with a filter: its next delta would corrupt
    /// every consumer that holds what was filtered out. Restore from a
    /// state read without a filter, or through the blob store with
    /// [`restore`](super::Producer::restore), which reads one (as Java's
    /// producer always does).
    FilteredState,
    /// The configuration is not valid, such as type resharding without the
    /// integrity check.
    Config(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Populate(_) => f.write_str("populating the cycle failed"),
            Error::Write(err) => fmt::Display::fmt(err, f),
            Error::Stage { blob, .. } => write!(f, "staging {blob} failed"),
            Error::Publish { blob, .. } => write!(f, "publishing {blob} failed"),
            Error::ReadBack { blob, .. } => {
                write!(f, "reading back {blob} for the integrity check failed")
            }
            Error::IncompatibleCollection { type_name } => write!(
                f,
                "integrity check failed: incompatible schemas for {type_name} across the delta chain"
            ),
            Error::IntegrityCheck {
                blob,
                applied,
                expected,
            } => write!(
                f,
                "integrity check failed: {blob} leads to a state with checksum {applied}, the snapshot's is {expected}"
            ),
            Error::Validation(status) => fmt::Display::fmt(status, f),
            Error::Announce { version, .. } => write!(f, "announcing version {version} failed"),
            Error::Restore { version, .. } => write!(f, "restoring version {version} failed"),
            Error::RestoreVersion {
                requested,
                reached: Some(reached),
            } => write!(
                f,
                "cannot restore version {requested}: the blob store reaches {reached} at most"
            ),
            Error::RestoreVersion { requested, .. } => write!(
                f,
                "cannot restore version {requested}: the blob store does not reach it"
            ),
            Error::NoDataModel => {
                f.write_str("initialize the producer's data model before restoring")
            }
            Error::FilteredState => f.write_str(
                "cannot restore from a state read with a type filter that left out types or \
                 fields: restore from an unfiltered state, or through the blob store",
            ),
            Error::Config(reason) => write!(f, "invalid producer configuration: {reason}"),
        }
    }
}

impl error::Error for Error {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Error::Populate(err) => Some(&**err),
            // Transparent: displayed as the write error, whose source is
            // this one's.
            Error::Write(err) => err.source(),
            Error::Stage { source, .. } | Error::Publish { source, .. } => Some(source),
            Error::ReadBack { source, .. } => Some(&**source),
            Error::Validation(status) => status.source(),
            Error::Announce { source, .. } => Some(source),
            Error::Restore { source, .. } => Some(&**source),
            _ => None,
        }
    }
}

impl From<write::Error> for Error {
    fn from(err: write::Error) -> Error {
        Error::Write(err)
    }
}
