// SPDX-License-Identifier: Apache-2.0

// Package codegen generates the typed Go API of a Hollow data model, the
// counterpart of Java's HollowAPIGenerator. The hollow-codegen command
// (github.com/shadow-technologies/hollow-native/go/cmd/hollow-codegen) runs
// it on Hollow schema text or on Go struct types; [Generate] is the same
// generator as a function.
//
// # What is generated
//
// [Generate] writes one Go file for a set of schemas. Named after
// [Config].APIName (here "MovieAPI", for a data model with a Movie type), it
// holds:
//
//   - the API type, *MovieAPI, which reads one read state: NewMovieAPI
//     creates it over a [github.com/shadow-technologies/hollow-native/go/read.Engine],
//     and BindMovieAPI follows a consumer through an api.Binding, handing out
//     the API of each version reached;
//   - per type, a record handle (Movie) with a getter per field, list, set
//     and map handles with their elements, entries and hash-key lookups
//     (Find, FindEntry, FindKey, FindValue), and a type API (MovieTypeAPI)
//     to reach records by ordinal and iterate them;
//   - per type with a primary key, a typed primary-key index, and per
//     object type constructors of unique-key and hash indexes, which follow
//     the binding they are created over.
//
// Getters return the value and true, or the zero value and false for null.
// A reference to a type with a single scalar field (such as String { string
// value; }) also gets a shortcut that reads the field: TitleAsString().
// Sets and maps iterate in Hollow's bucket order, with [iter.Seq] values.
//
// The generated code reads through packages read and
// [github.com/shadow-technologies/hollow-native/go/api]; every type and
// field is resolved once per version, so a getter costs what the
// corresponding read.ObjectState method costs. A type or field the data does
// not hold (filtered out, or added to the data model later) reads as empty
// or null, as with Java's missing-type data access.
//
// # Names
//
// Generated identifiers are derived from schema names: characters that
// cannot appear in a Go identifier separate words, an upper-case letter after
// a lower-case letter or a digit starts a new word, and every word starts
// upper case ("movie_title" and "movieTitle" become "MovieTitle"). Go's
// common initialisms are written in capitals ("id" becomes "ID", "actorUrl"
// "ActorURL"). A name that would start with a digit is prefixed with "X".
// Getters have no "Get" prefix unless [Config].GetterPrefix sets one.
// Schema names also appear in the generated file as quoted strings and in
// comments; a name holding a non-printable character (a line break, say),
// which Hollow allows but which could end a comment, is an error, so that a
// schema read from an untrusted blob cannot inject code.
//
// Names that collide, with each other, with Go keywords or with the handles'
// own methods (Ordinal, API, TypeAPI), get a trailing underscore: the name
// claimed later, in the order [Names] documents. [NamesOf] reports every
// name Generate gives, so that tools can write code against a generated API.
// The output is deterministic: the same schemas and [Config] always give the
// same file. It starts with the "Code generated ... DO NOT EDIT." line Go
// tools recognise, preceded by an SPDX license line only when
// [Config].License asks for one.
//
// # Coming from Java
//
//	Java                                     Go
//	HollowAPIGenerator                       Generate, the hollow-codegen command
//	the generated <Name>API class            <Name>API, New<Name>API, Bind<Name>API
//	the class generated for a type           the record handle, a small value
//	getTitle(), getTitleBoxed()              Title() (string, bool)
//	<Type>TypeAPI                            <Type>TypeAPI
//	<Type>PrimaryKeyIndex, UniqueKeyIndex    <Type>PrimaryKeyIndex, New<Type>UniqueKeyIndex
//
// Java's generated objects are cached per ordinal and refer to the API
// they came from; Go's handles are values holding a type pointer and an
// ordinal, allocate nothing, and read the version of the API value they came
// from for as long as they are used.
package codegen
