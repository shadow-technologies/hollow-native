// SPDX-License-Identifier: Apache-2.0

// Package checksum computes Hollow's checksum of a read state: a 32-bit
// value derived from every record of every type, equal to the checksum Java
// Hollow computes for the same state.
//
// Two states with the same checksum hold, with overwhelming likelihood, the
// same records at the same ordinals. The producer uses checksums for its
// integrity check: it applies a cycle's delta to the previous state and
// compares the result with the state read from the cycle's snapshot. Tools
// use them to compare states produced or loaded in different ways, such as a
// state reached by deltas and the same version loaded from a snapshot, or a
// state written by Go and one written by Java. The hollow-checksum command
// (github.com/shadow-technologies/hollow-native/go/cmd/hollow-checksum) prints
// the checksum of a snapshot blob.
//
// [ForEngine] returns the checksum of a whole state, [ForType] that of one
// type, and [Checksum] is the accumulator both use, for checksums of other
// data. The checksum depends on ordinals, so states with the same records at
// different ordinals have different checksums.
//
// # Concurrency
//
// [ForEngine] and [ForType] only read the states they are given, and may run
// concurrently. A [Checksum] value is not safe for concurrent use.
//
// # Coming from Java
//
// [ForEngine] is HollowChecksum.forStateEngineWithCommonSchemas(engine,
// engine), [ForType] is HollowTypeReadState.getChecksum with the type's own
// schema, and [Checksum] is HollowChecksum.
package checksum
