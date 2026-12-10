// SPDX-License-Identifier: Apache-2.0

// Command hollow-query looks records up in the state a Hollow snapshot blob
// holds, without writing code: by field value, by unique or primary key, by
// a field of any type, or through a hash index with a select path (see
// package github.com/shadow-technologies/hollow-native/go/query).
//
// Usage:
//
//	hollow-query <snapshot> <type> <field-path> <value>
//	hollow-query field <snapshot> <type> <field-path> <value>
//	hollow-query unique <snapshot> <type> <key-paths-csv> <values-csv>
//	hollow-query primary <snapshot> <type> <primary-key-values-csv>
//	hollow-query match <snapshot> <field-name> <value>
//	hollow-query match-type <snapshot> <type> <field-name> <value>
//	hollow-query hash <snapshot> <type> <select-path> <query-paths-csv> <values-csv>
//
// The subcommands are:
//
//	field       records of type whose value at field-path equals value
//	            (query.FieldEquals); the form without a subcommand is the same
//	unique      the record of type whose key paths equal the values
//	            (query.Unique)
//	primary     the record of type with the given primary key values
//	            (query.PrimaryKey)
//	match       records of every type with a field named field-name equal to
//	            value (query.FieldMatchAll, Java's HollowFieldMatchQuery)
//	match-type  the same within one type (query.FieldMatchByType)
//	hash        what select-path reaches from the records of type whose query
//	            paths equal the values (query.HashSelect)
//
// Key paths, query paths and values are comma-separated lists; each value is
// parsed as the type of the field its path reaches. It takes no flags. Each
// record found is printed on a line as its type and ordinal; hash prints
// one selected ordinal or value per line. Nothing is printed when no record
// matches. It exits with status 2 for wrong usage and 1 when the blob
// cannot be read or the query fails.
//
// Examples:
//
//	hollow-query primary blobs/snapshot-20261209120000001 Movie 42
//	hollow-query unique blobs/snapshot-20261209120000001 Movie title,releaseYear "The Matrix,1999"
//	hollow-query hash blobs/snapshot-20261209120000001 Movie cast.element releaseYear 1999
package main
