// SPDX-License-Identifier: Apache-2.0

// Package index finds records in a Hollow read state by the values of their
// fields. It provides the indexes of Java Hollow: a unique key index, which
// finds the one record with a key, and a hash index, which finds every
// record matching a key. Both are built over a
// [github.com/shadow-technologies/hollow-native/go/read.Engine] and can follow
// a consumer from version to version.
//
// # Starting points
//
//   - [NewPrimaryKey] indexes a type by the primary key its schema declares,
//     and [NewUniqueKey] by any field paths. [UniqueKey.Find] returns the
//     ordinal of the record with a key (Java's HollowPrimaryKeyIndex and
//     HollowUniqueKeyIndex).
//   - [NewHashIndex] indexes a type by match field paths and selects records
//     along a select path from each match; [HashIndex.FindMatches] returns
//     every selected ordinal (Java's HollowHashIndex).
//   - [UniqueKey.ListenForDeltaUpdates] and [HashIndex.ListenForDeltaUpdates]
//     keep an index current as a
//     [github.com/shadow-technologies/hollow-native/go/consumer.Consumer]
//     refreshes.
//   - [ResolveFieldPath] and [ResolveFieldPathAll] read the values a field
//     path reaches from a record, as the indexes do.
//
// The typed indexes of a generated API (package
// [github.com/shadow-technologies/hollow-native/go/api] and the code
// [github.com/shadow-technologies/hollow-native/go/codegen] generates) are
// built on these and return record handles instead of ordinals.
//
// # Hollow concepts
//
//   - An index holds ordinals: the positions of records within their type's
//     state. Read the record an ordinal names from the state the lookup was
//     answered in ([Match.State], [HashMatches.State]).
//   - A field path names a field relative to the indexed type: dots follow
//     references ("director.name"), and "element", "key" and "value" step
//     into lists, sets and maps ("cast.element.actorId").
//   - A primary key is the set of field paths that identifies a record of a
//     type, declared by its schema.
//
// # Design
//
// As in Java, an index holds ordinals, not values. A unique key index is an
// open-addressed table of record ordinals, bit-packed like Hollow's
// fixed-length data; a lookup hashes the key it is given and compares it
// with the fields of the records it probes, read in place from the type
// state. The table is sized from the memory Java's power-of-two table takes;
// the room Java leaves empty holds a few bits of each key's hash, so that a
// lookup skips most records without reading them. A hash index groups
// matches by key: a packed table of groups, each with a representative
// match to compare keys with, and a packed, ascending run of selected
// ordinals.
//
// Indexes read the type states of the engine they are built from, which
// are immutable: an index built on an engine keeps answering for that
// state, however the consumer it came from moves on, unless it follows the
// consumer with ListenForDeltaUpdates. Lookups do not allocate, except to
// encode a non-ASCII string key.
//
// # Semantics
//
// Field paths, nulls and equality follow Java; the tests check them against
// Java's indexes on the same data. Hollow's readers fold most nulls into
// values, and the indexes inherit that: a null INT or LONG field is keyed
// as math.MinInt32 or math.MinInt64, a null reference as ordinal -1, and a
// null FLOAT or DOUBLE as NaN. A unique key compares FLOAT and DOUBLE keys
// with ==, so NaN finds nothing; a hash index compares them by bits, so NaN
// finds NaN and null fields. A unique key finds a null BOOLEAN or STRING
// field with nil; a hash index never matches null BOOLEAN, STRING or BYTES
// fields.
//
// Where Java throws, this package does not: a lookup with a key Java could
// not hash (nil for most types) or with a value of another type finds
// nothing, an index Java cannot build is an error, and integer and float
// keys of any Go integer or float type are converted to the field's type.
// DuplicateKeys reports each duplicate key once, where Java's scan can
// report one twice.
//
// # Concurrency
//
// Lookups never lock, are safe for concurrent use with each other, and may
// run while a listening index updates: an update publishes a new version of
// the index atomically, so a lookup sees the index before or after it, never
// a mix. An update runs on the consumer's refreshing goroutine, as a
// refresh listener; [UniqueKey.LifecycleError] reports one that failed.
//
// # Coming from Java
//
//	Java                                       Go
//	HollowPrimaryKeyIndex                      PrimaryKey, UniqueKey
//	HollowUniqueKeyIndex                       UniqueKey
//	HollowHashIndex                            HashIndex
//	getMatchingOrdinal(...)                    UniqueKey.Find
//	findMatches(...).iterator()                HashIndex.FindMatches, HashMatches.All
//	listenForDeltaUpdates, detachFromDelta...  ListenForDeltaUpdates, DetachFromDeltaUpdates
//	getDuplicateKeys, containsDuplicates       UniqueKey.DuplicateKeys, ContainsDuplicates
//
// Where Java throws, this package returns an error or finds nothing, as the
// section Semantics describes.
package index
