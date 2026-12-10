// SPDX-License-Identifier: Apache-2.0

// Command hollow-history compares the records of one object type between
// the states two Hollow snapshot blobs hold, and prints which were added,
// removed and modified (see package
// github.com/shadow-technologies/hollow-native/go/history). Records are
// matched by the type's primary key or, for a type without one, by content.
//
// Usage:
//
//	hollow-history <type> <before-snapshot> <after-snapshot>
//
// It takes no flags. The output is the JSON form of a history.TypeChange:
// the type (Type), the primary key records were matched by (MatchedBy), the
// ordinals of added records in the after state (Added), of removed records
// in the before state (Removed), and the modified records with their two
// ordinals and the names of the fields that changed (Modified). It exits
// with status 2 for wrong usage and 1 when a blob cannot be read or neither
// state has the type.
//
// Example:
//
//	hollow-history Movie blobs/snapshot-20261208120000001 blobs/snapshot-20261209120000001
package main
