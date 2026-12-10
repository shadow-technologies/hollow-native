// SPDX-License-Identifier: Apache-2.0

// Command hollow-diff compares the states two Hollow snapshot blobs hold and
// prints, for each object type that differs, the records added, removed and
// modified, as Java's HollowDiff reports them (see package
// github.com/shadow-technologies/hollow-native/go/diff). Records are matched
// by primary key, so the snapshots may come from different delta chains or
// from different implementations.
//
// Usage:
//
//	hollow-diff <before-snapshot> <after-snapshot>
//
// It takes no flags. The output is a JSON object with one entry per changed
// type in TypeChanges: its name (Type), the primary key records were matched
// by (MatchedBy), the ordinals of added records in the after state (Added),
// of removed records in the before state (Removed), and the modified records
// with their two ordinals and the names of the fields that changed
// (Modified). It exits with status 2 for wrong usage and 1 when a blob
// cannot be read.
//
// Example:
//
//	hollow-diff blobs/snapshot-20261208120000001 blobs/snapshot-20261209120000001
package main
