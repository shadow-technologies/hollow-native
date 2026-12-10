// SPDX-License-Identifier: Apache-2.0

// Package movieapi is a generated Hollow API used to test the generator and
// the api runtime, and to benchmark generated reads against generic ones.
// Regenerate it with go generate after changing the generator.
package movieapi

//go:generate go run ../../../cmd/hollow-codegen --license Apache-2.0 --api-name MovieAPI -o movieapi.go movieapi movie.hollow
