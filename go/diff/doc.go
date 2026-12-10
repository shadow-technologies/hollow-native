// SPDX-License-Identifier: Apache-2.0

// Package diff compares two Hollow states, every object type at once, and
// reports the records each type added, removed and modified, as Java's
// HollowDiff does. Records are matched by primary key, so the states may be
// two versions of one delta chain, of two different chains, or written by
// two implementations. Package
// [github.com/shadow-technologies/hollow-native/go/history] compares one
// type and defines the [history.TypeChange] values [Objects] returns.
//
// The hollow-diff command
// (github.com/shadow-technologies/hollow-native/go/cmd/hollow-diff) runs it
// on two snapshot blobs.
//
// # Concurrency
//
// [Objects] only reads the states it is given; any number of comparisons may
// run at once.
//
// # Coming from Java
//
// [Objects] is HollowDiff over all types, with [Result].TypeChanges for its
// type diffs. Java's diff UI, which renders the changes as HTML, has no
// counterpart.
package diff
