// SPDX-License-Identifier: Apache-2.0

// Package history compares the records of one object type between two
// Hollow states and reports which were added, removed and modified, and
// which fields of a modified record changed. It is the per-type part of
// Java's HollowDiff (HollowTypeDiff), and the building block of package
// [github.com/shadow-technologies/hollow-native/go/diff], which compares
// every type at once.
//
// [DiffObjects] returns a [TypeChange]. Records are matched by primary key,
// so the two states may come from anywhere: two versions of one delta chain
// (two version holds of a consumer, say), two different delta chains, or a
// state written by Go and one written by Java. A record that moves to
// another ordinal with the same contents is unchanged. A key path ending
// in ! explicitly uses the ordinal of the referenced record as its value.
//
// # Hollow concepts
//
//   - A primary key names the fields that identify a record of a type; the
//     record with a given key in one state is the same record, possibly
//     changed, as the record with that key in another.
//   - Field values are compared deeply: a reference field is equal when the
//     records it references are equal, whatever their ordinals, and sets and
//     maps are compared regardless of order. An absent field and a null
//     field compare equal.
//
// # Concurrency
//
// [DiffObjects] only reads the states it is given; any number of
// comparisons may run at once.
package history
