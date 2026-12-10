// SPDX-License-Identifier: Apache-2.0

// Package query looks records up in a Hollow read state without keeping an
// index, for tools, tests and one-off questions. Each function answers one
// lookup and returns the ordinals of the records found, in the state given.
//
//   - [FieldEquals], [FieldMatchByType] and [FieldMatchAll] scan every
//     record of a type (or of every type) for a field value. FieldMatchAll is
//     Java's HollowFieldMatchQuery.
//   - [PrimaryKey], [Unique] and [HashSelect] build an index of package
//     [github.com/shadow-technologies/hollow-native/go/index] for the one
//     lookup, and drop it.
//
// Every call costs time proportional to the type's size. For repeated
// lookups, build an index of package index once and keep it; it can follow
// a consumer's refreshes. The hollow-query command
// (github.com/shadow-technologies/hollow-native/go/cmd/hollow-query) runs
// these queries on a snapshot from the command line.
//
// # Concurrency
//
// The functions only read the engine they are given, and may run
// concurrently.
package query
