// SPDX-License-Identifier: Apache-2.0

// Package traverse walks the records a Hollow record references. Starting
// from one record of a read state, [References] visits it and every record
// reachable from it: the records its reference fields point to, the elements
// of lists and sets, and the keys and values of maps, transitively.
//
// It is useful to find everything a record brings with it: the records a
// flat record would carry, or what removing the record could leave
// unreferenced. The states it walks come from package
// [github.com/shadow-technologies/hollow-native/go/read]; it reads them and
// changes nothing.
//
// # Hollow concepts
//
//   - A record is identified by its type and its ordinal within the type.
//   - A reference field holds the ordinal of a record of its referenced
//     type; lists, sets and maps hold ordinals of their element, key and
//     value types. Hollow data has no reference cycles, but many records may
//     share one referenced record.
//
// # Concurrency
//
// [References] only reads the engine it is given, so any number of walks may
// run at once on the same engine.
package traverse
