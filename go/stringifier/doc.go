// SPDX-License-Identifier: Apache-2.0

// Package stringifier renders the records of a Hollow read state as text,
// for debugging, logging and inspection tools. [Object] renders a record
// with everything it references in a compact one-line form, and
// [ObjectJSON] as a JSON document.
//
// Both follow references, so a record is shown with the values of the
// records it points to rather than their ordinals. The states they read come
// from package [github.com/shadow-technologies/hollow-native/go/read].
//
// # Output
//
// The renderings are meant for people, not for parsing back, and differ
// from Java's HollowRecordStringifier and HollowRecordJsonStringifier: the
// text form is Type(ordinal){field:value, ...}, strings are quoted, and null
// is written null. Set elements and map entries are sorted by their
// rendering, so that the output does not depend on Hollow's bucket order.
// A BYTES value is written as Java writes it (Arrays.toString): the signed
// values of its bytes, [1, 2, -3] in [Object] and the JSON array [1,2,-3] in
// [ObjectJSON]. An element of a list, set or map whose type is not an
// object type (a list of lists, say) is written as Type(ordinal).
//
// # Concurrency
//
// The functions only read the engine they are given, and may run
// concurrently.
package stringifier
