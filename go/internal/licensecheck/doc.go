// SPDX-License-Identifier: Apache-2.0

// Package licensecheck holds a test that keeps the repository's license
// markings in place: every Go source file of the module, and every Java
// source file of the parity driver (parity/java) and of the fixture tools
// (tools/java-fixtures), starts with the line
//
//	// SPDX-License-Identifier: Apache-2.0
//
// followed by a blank line, which keeps the line out of the doc comment
// that follows it, and the module's copies of LICENSE and NOTICE equal the repository's, so
// that the module, which is distributed on its own, carries them.
//
// The one exception is internal/docsite/movieapi/api_gen.go: it is the
// documentation's sample of what hollow-codegen generates for a user, and
// the generator adds a license line only when asked to (codegen.Config's
// License field).
package licensecheck
