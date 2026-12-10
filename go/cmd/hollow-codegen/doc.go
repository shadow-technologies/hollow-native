// SPDX-License-Identifier: Apache-2.0

// Command hollow-codegen generates the typed Go API of a Hollow data model:
// one Go file with an API type, a record handle per type with a getter per
// field, and typed indexes (see package
// github.com/shadow-technologies/hollow-native/go/codegen for what the file
// holds). It is the command-line form of Java's HollowAPIGenerator.
//
// The data model comes from Hollow schema text (a .hollow file) or from Go
// struct types. Go structs are mapped as write.StructSchemas maps them, by
// the same implementation reading the types from source rather than through
// reflection, so the generated API reads exactly what a producer adding
// those structs writes. The file's package is type-checked, and the methods
// that configure the mapping (HollowTypeName, HollowPrimaryKey,
// HollowNumShards) must be declared in that package and return constants.
//
// Usage:
//
//	hollow-codegen [flags] <package> <schema-file>
//	hollow-codegen [flags] --go-source <go-file> [--go-type T1,T2] <package>
//
// <package> is the package name of the generated file. Flags come before the
// positional arguments:
//
//	--api-name name     the API type's name (default HollowAPI)
//	--getter-prefix p   start every getter with p, such as Get for GetTitle()
//	--boolean-is-prefix name boolean getters Is<Field>() when no getter
//	                    prefix is set
//	--go-source file    derive the schemas from the structs of a Go file
//	--go-type T1,T2     the structs to map (default: every struct of the file)
//	--license expr      start the file with "// SPDX-License-Identifier: expr"
//	                    (none by default: the generated code's license is
//	                    yours to choose)
//	-o file             write the generated file here instead of to standard
//	                    output
//
// The command exits with status 2 for wrong usage and 1 when the schemas
// cannot be read or the API cannot be generated.
//
// Examples:
//
//	hollow-codegen --api-name MovieAPI -o movieapi/api_gen.go movieapi movie.hollow
//	hollow-codegen --go-source ./models/movie.go --go-type Movie --api-name MovieAPI -o movieapi/api_gen.go movieapi
//
// or, from a Go file, with go generate:
//
//	//go:generate go run github.com/shadow-technologies/hollow-native/go/cmd/hollow-codegen --api-name MovieAPI -o movieapi/api_gen.go movieapi movie.hollow
package main
