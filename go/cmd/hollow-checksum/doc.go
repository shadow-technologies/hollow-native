// SPDX-License-Identifier: Apache-2.0

// Command hollow-checksum prints the checksum of the state a Hollow snapshot
// blob holds: the value Java Hollow's
// HollowChecksum.forStateEngineWithCommonSchemas computes for the same state
// (see package github.com/shadow-technologies/hollow-native/go/checksum).
// Two snapshots with the same checksum hold the same records at the same
// ordinals, so it compares a snapshot written by Go with one written by Java,
// or a state reached by deltas with the snapshot of its version.
//
// Usage:
//
//	hollow-checksum <snapshot>
//
// It takes no flags. It prints the checksum, a signed 32-bit decimal number,
// on one line. It exits with status 2 for wrong usage and 1 when the blob
// cannot be read.
//
// Example:
//
//	hollow-checksum /var/lib/hollow/blobs/snapshot-20261209120000001
package main
