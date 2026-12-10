// SPDX-License-Identifier: Apache-2.0

use std::sync::Arc;
use std::{error, fmt, io};

use super::Blob;
use crate::read;

/// Why a refresh failed, or why a bundle has no value for an attachment.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// Neither the requested version nor any version below it can be
    /// reached from the blob store (and, for a consumer that holds a
    /// state, from it). The consumer stays where it was.
    NoUpdatePlan {
        /// The version the refresh was heading for
        /// ([`LATEST_VERSION`](super::LATEST_VERSION) for the newest).
        requested: i64,
    },
    /// The plan includes a transition that failed before, while double
    /// snapshots are allowed (Java's "Update plan contains known failing
    /// transition"). [`Consumer::clear_failed_transitions`](super::Consumer::clear_failed_transitions)
    /// lets it be tried again; the next refresh plans a snapshot instead.
    KnownFailedTransition {
        /// The transition that failed before.
        blob: Blob,
    },
    /// The announcement watcher failed.
    Watcher(io::Error),
    /// A lookup of the blob retriever failed.
    Retriever(io::Error),
    /// The blob retriever could not open a blob of the plan.
    Open {
        /// The blob.
        blob: Blob,
        /// The retriever's error.
        source: io::Error,
    },
    /// A blob of the plan could not be read or applied: it is truncated or
    /// corrupt, or does not apply to the state (see [`read::Error`]), or
    /// its reader or decompressor failed.
    Read {
        /// The blob.
        blob: Blob,
        /// What went wrong.
        source: read::Error,
    },
    /// The refresh was cancelled through its [`CancelToken`](super::CancelToken);
    /// nothing was published.
    Cancelled,
    /// Building the attachment's value for the bundle's version failed
    /// ([`Bundle::get`](super::Bundle::get)); the version was published
    /// without it.
    AttachmentFailed {
        /// The bundle's version.
        version: Option<i64>,
        /// The builder's error, shared by every reader of the bundle.
        source: Arc<dyn error::Error + Send + Sync>,
    },
    /// The bundle carries no value for the attachment
    /// ([`Bundle::get`](super::Bundle::get)): it was published before the
    /// attachment was registered, by another consumer, or before the
    /// consumer loaded any version.
    NotAttached,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NoUpdatePlan { requested } => write!(
                f,
                "no update plan: version {requested} or any qualifying previous version could not be retrieved"
            ),
            Error::KnownFailedTransition { blob } => {
                write!(
                    f,
                    "update plan contains a transition that failed before: {blob}"
                )
            }
            Error::Watcher(err) => write!(f, "reading the announcement: {err}"),
            Error::Retriever(err) => write!(f, "querying the blob store: {err}"),
            Error::Open { blob, source } => write!(f, "opening {blob}: {source}"),
            Error::Read { blob, source } => write!(f, "loading {blob}: {source}"),
            Error::Cancelled => f.write_str("refresh cancelled"),
            Error::AttachmentFailed { version, source } => match version {
                Some(version) => write!(f, "attachment for version {version} failed: {source}"),
                None => write!(f, "attachment failed: {source}"),
            },
            Error::NotAttached => f.write_str("the bundle carries no value for this attachment"),
        }
    }
}

impl error::Error for Error {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Error::Watcher(err) | Error::Retriever(err) => Some(err),
            Error::Open { source, .. } => Some(source),
            Error::Read { source, .. } => Some(source),
            Error::AttachmentFailed { source, .. } => Some(&**source),
            _ => None,
        }
    }
}
