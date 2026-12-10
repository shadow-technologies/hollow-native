// SPDX-License-Identifier: Apache-2.0

// Command hollow-parity is the Go driver of the cross-language parity suite,
// which runs this implementation and Java Hollow over the same scenarios and
// compares the results. It is a tool for developing this module, not for
// using it.
//
// It speaks the driver protocol described in parity/README.md, the one the
// Java reference driver implements:
//
//	hollow-parity produce        [--flag value ...] [args ...]
//	hollow-parity produce-mapped [--flag value ...] [args ...]
//	hollow-parity dump           [--flag value ...] [args ...]
//	hollow-parity query          [--flag value ...] [args ...]
//	hollow-parity bench          [--flag value ...] [args ...]
//
// Each subcommand takes --name value flags and positional arguments, as the
// protocol defines them. The suite itself runs under go test ./parity; this
// binary exists so that the Go implementation can be driven as a process of
// its own, which the performance comparison requires, and to reproduce a
// single step by hand. It prints errors to standard error and exits with
// status 1 when a step fails.
//
// Example, from the module directory:
//
//	go test ./parity -run TestParity
package main
