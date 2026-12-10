// SPDX-License-Identifier: Apache-2.0

// Package perf holds the module's benchmarks of a snapshot round trip,
// writing a state's snapshot and reading it back, aligned with the JMH
// benchmarks of Java Hollow. It has no API: run it with
//
//	go test ./perf -run '^$' -bench .
//
// Benchmarks of reading records, applying deltas, adding records and index
// lookups are next to the code they measure. The comparison of this
// implementation with Java Hollow on the same workloads is the parity
// suite's performance check (parity/README.md).
package perf
