// SPDX-License-Identifier: Apache-2.0

// Package api is the runtime of generated Hollow APIs. The code the
// hollow-codegen command (package
// [github.com/shadow-technologies/hollow-native/go/codegen]) generates calls
// into it, and applications use it to keep a generated API current with a
// consumer and to build typed indexes over it.
//
// A generated API gives each type of a data model a Go type with a method
// per field, so that application code reads movie.Title() instead of
// state.ReadString(ordinal, "title"). See the codegen package for what is
// generated; this package holds the parts generated code shares.
//
// # Starting points
//
//   - [Bind] binds a generated API to a [consumer.Consumer] and returns a
//     [Binding]; generated packages wrap it as Bind<APIName>.
//     [Binding.Current] returns the API of the consumer's current version.
//   - [Static] binds an API to one read state that no consumer drives, for
//     tools and tests.
//   - [NewPrimaryKeyIndex], [NewUniqueKeyIndex], [NewHashIndex] and
//     [NewHashIndexSelect] build typed indexes over a binding, which return
//     generated record handles. Generated packages wrap them as
//     New<Type>PrimaryKeyIndex, New<Type>UniqueKeyIndex and
//     New<Type>HashIndex.
//
// [Binder], [BindFields], [Field] and [IndexOutOfRange] are used by
// generated code and are not needed by applications.
//
// # Versions
//
// A generated API value reads exactly one version of a data set. It
// resolves every type state and field position once, when it is created, so
// a record handle is a type pointer and an ordinal, and reading a field costs
// what the ReadXByIndex methods of [read.ObjectState] cost. A [Binding]
// follows a consumer: it builds the API of every version the consumer
// reaches and hands out the current one, and it keeps the typed indexes
// created over it on the same versions, so that a record an index returns
// belongs to the API version the key was found in.
//
// # Concurrency
//
// A [Binding] and the indexes over it are safe for concurrent use, and
// [Binding.Current] and lookups never lock. An API value, and every handle
// read from it, may be used from any number of goroutines and stays valid
// for as long as it is referenced, however the consumer moves on. Take
// [Binding.Current] once per request to read one consistent version.
//
// # Coming from Java
//
//	Java                                           Go
//	HollowAPI, the generated <Name>API             the generated <Name>API, implementing API
//	consumer.getAPI() with withGeneratedAPIClass   Binding.Current after Bind<Name>API
//	HollowObjectTypeAPI / missing-type access      Binder (empty states for missing types)
//	UniqueKeyIndex, <Type>PrimaryKeyIndex          UniqueKeyIndex, New<Type>PrimaryKeyIndex
//	HashIndex, HashIndexSelect                     HashIndex, NewHashIndexSelect
//
// The hash-key lookups of generated sets and maps are those of package read
// ([read.HashKey]).
package api

// Temporary branch protection check.
