// SPDX-License-Identifier: Apache-2.0

// Package docsite holds every Go code sample of the documentation site under
// docs/ at the repository root, as code that go test compiles and runs.
//
// The rules, which sync_test.go enforces on every Markdown file under docs/:
//
//   - every ```go block appears verbatim (ignoring indentation and blank
//     lines) in a .go file of this package or of the quickstart program
//     (package main in quickstart/, the demo of docs/go/get-started.md);
//   - every block titled "Output" appears verbatim in a file under
//     testdata/output, which the test that prints it compares itself with;
//   - every block titled "<name>.hollow" appears verbatim in that file of this
//     package;
//   - every API reference link ([`read.Engine`][read.Engine]) is defined in
//     docs/.includes/api-links.md and names an exported identifier of the
//     package it points to.
//
// layout_test.go enforces the site's structure (docs/project/blueprint.md):
//
//   - a shared page holds a language's blocks and API links only in a tab or
//     an admonition of that language ("Go", "go"; "Rust", "rust"), and as
//     many tabs for each language;
//   - docs/go/ and docs/rust/ have exactly the pages of the blueprint, listed
//     in mkdocs.yml in the blueprint's order, each linking to the shared
//     pages it requires.
//   - every page is in the navigation of mkdocs.yml, every page the
//     navigation lists exists, and every redirect leads to a page (the site's
//     build tool, Zensical, checks links and anchors but not these).
//
// The same checks apply to the Rust samples, the crate rust/hollow-docsite
// (the languages list of layout_test.go names each language's samples):
// every ```rust block appears verbatim in a .rs file of that crate, every
// block titled "Output" shown for Rust in a file under its output/
// directory (which cargo test -p hollow-docsite compares with what the
// samples print), and every Rust API link
// ([`ReadState`][hollow_native::read::ReadState]) is defined in
// api-links.md with the docs.rs address of the kind of item the crate's
// sources declare; rust/hollow-docsite/src/api_links.rs, which names every
// linked item for the compiler and rustdoc, must be what the links
// generate (-update rewrites it).
//
// performance_test.go generates the measurements on
// docs/compatibility/performance.md from each implementation's recorded run
// (docs/compatibility/performance/go.json, rust.json) and fails when the
// page differs.
//
// Update the files the tests compare with after changing an example:
//
//	go test ./internal/docsite -update
//	DOCSITE_UPDATE=1 go test ./internal/docsite/quickstart
//
// movieapi is the API hollow-codegen generates for movie.hollow, the schema of
// the Movie and Actor structs in model.go; TestGeneratedAPIIsCurrent checks
// both. Regenerate it with go generate.
package docsite

//go:generate go run ../../cmd/hollow-codegen --api-name MovieAPI -o movieapi/api_gen.go movieapi movie.hollow
