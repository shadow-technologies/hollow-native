// SPDX-License-Identifier: Apache-2.0

// Package doccheck holds a test that keeps the documentation of the module's
// public packages from rotting: every exported identifier has a doc comment
// that starts with its name, every public package has a package comment of
// reasonable length and at least one runnable example with checked output,
// and every doc link ([Name], [pkg.Name], [Type.Method]) resolves to an
// identifier that exists.
//
// The public packages are every package of the module except those under
// internal/, parity/ and perf/. Commands (package main under cmd/) need a
// package comment but no example. Every example must have an // Output:
// comment, so that go test runs it. A link to another package of the module
// resolves only when that package is imported by the documented one or
// written with its full import path, as on pkg.go.dev. A plain-text mention
// of an identifier of a public package of the module (read.Engine, say)
// must name one that exists, which catches comments left stale by a rename.
//
// TestGuardFindsProblems checks the guard itself against testdata/bad, a
// package with one of each problem.
//
// Run it with:
//
//	go test ./internal/doccheck
package doccheck
