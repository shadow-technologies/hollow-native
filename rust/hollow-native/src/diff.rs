// SPDX-License-Identifier: Apache-2.0

//! Object-level differences across two states, including independent snapshots.
//!
//! See [`crate::history`] for the matching rules and for retaining versions.

use crate::history::{Comparison, Error, TypeChange};
use crate::read::ReadState;

/// Compare every object type. Return only changed types, in the order of
/// `before`, followed by new types in the order of `after`. Collection
/// changes are visible through fields referencing them.
///
/// This shares comparisons of referenced records across all types. As with
/// [`crate::history::diff_objects`], an unresolved reference or a cycle
/// encountered during comparison is an error.
pub fn objects(before: &ReadState, after: &ReadState) -> Result<Vec<TypeChange>, Error> {
    let mut comparison = Comparison::new(before, after);
    let mut changes = Vec::new();
    let new = after
        .types()
        .iter()
        .filter(|t| before.object_type(t.name()).is_none());
    for ty in before.types().iter().chain(new) {
        if ty.as_object().is_some() {
            let change = comparison.compare(ty.name())?;
            if change.changed() {
                changes.push(change);
            }
        }
    }
    Ok(changes)
}
