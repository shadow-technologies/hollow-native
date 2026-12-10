// SPDX-License-Identifier: Apache-2.0

// Package schema describes the types of a Hollow data model. A [Schema] names
// a type and says what its records hold: the fields of an object type, the
// element type of a list or set, the key and value types of a map, and the
// primary key and hash keys that identify records. The package parses and
// renders Hollow's schema language (the text of .hollow files), reads and
// writes the binary form schemas take at the start of every blob, and merges
// two versions of an object schema.
//
// # Hollow concepts
//
//   - A data model is a set of types. Every type has a name, unique in the
//     data model, and is of one [Kind]: object, list, set or map.
//   - A record is one value of a type. Within a state, a record is identified
//     by its ordinal, a small non-negative integer.
//   - An object type has named fields. A field is a scalar ([Int], [Long],
//     [Float], [Double], [Boolean], [String], [Bytes]) or a [Reference] to a
//     record of another type, its referenced type.
//   - A list, set or map type holds ordinals of records of its element type
//     (for a map, of its key and value types). Lists keep their order; sets
//     and maps are hash tables.
//   - A primary key lists the field paths that identify a record of an
//     object type, such as "id" or "actor.actorId". A field path follows
//     references with dots.
//   - A hash key lists the field paths, from the element type, by which the
//     elements of a set or the keys of a map are looked up.
//
// # Starting points
//
// A [Schema] holds every kind of schema; its Kind field says which of its
// fields apply. Build one with [Object], [List], [Set] or [Map], which
// validate it, or parse schema text with [Parse] (one schema) or [ParseAll]
// (a document). [Schema.String] renders a schema back to text.
//
// The schema language is Java Hollow's:
//
//	Movie @PrimaryKey(id) {
//	    long id;
//	    string title;      // a string stored in the record
//	    String director;   // a reference to the type String
//	    CastList cast;
//	}
//	CastList List<Actor>;
//	ActorSet Set<Actor> @HashKey(actorId);
//	AwardsByYear Map<Year, Award> @HashKey(value);
//
// Only the lower-case keywords int, long, float, double, boolean, string and
// bytes declare scalar fields; any other field type, "String" included, is a
// reference to the type of that name. Comments in // and /* */ form are
// ignored.
//
// # Related packages
//
// Schemas are where a data model starts. The write engine of package
// [github.com/shadow-technologies/hollow-native/go/write] is given one schema
// per type (its function StructSchemas derives them from Go struct types
// instead), and writes them into every blob it produces. The read engine of
// package [github.com/shadow-technologies/hollow-native/go/read] reads them
// back and exposes each type's schema in its type state. Package
// [github.com/shadow-technologies/hollow-native/go/codegen] generates a typed
// API from schemas.
//
// # Concurrency
//
// A [Schema] is a plain value with no hidden state. Reading one from several
// goroutines is safe; its slices must not be modified while others read them.
// The functions of the package have no shared state.
//
// # Coming from Java
//
// [Schema] stands for HollowSchema and its subclasses HollowObjectSchema,
// HollowListSchema, HollowSetSchema and HollowMapSchema, in one struct.
// [FieldType] is HollowObjectSchema.FieldType, with the same names. [Parse]
// and [ParseAll] are HollowSchemaParser, [Schema.String] is
// HollowSchema.toString, [ReadBinary] and [WriteBinary] are
// HollowSchema.readFrom and writeTo, and [CommonObject] and [UnionObject] are
// HollowObjectSchema.findCommonSchema and findUnionSchema.
package schema
