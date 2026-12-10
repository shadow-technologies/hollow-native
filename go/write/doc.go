// SPDX-License-Identifier: Apache-2.0

// Package write builds Hollow data states and writes them as blobs: the
// snapshots, deltas, reverse deltas and headers that consumers load. It is
// the producer side of the Hollow format, Java's HollowWriteStateEngine and
// HollowBlobWriter.
//
// Most programs do not use this package's engine directly: package
// [github.com/shadow-technologies/hollow-native/go/producer] runs cycles over
// an [Engine], validates, publishes and announces each state. They use this
// package for the struct mapping ([StructSchemas]), for building records by
// hand ([ObjectRecord], [FlatRecordWriter]) and for the types those take
// ([Ref], [MapEntry], [RecordKey]).
//
// # Hollow concepts
//
//   - A state is the complete data set at one version: for each type of the
//     data model, the records it holds.
//   - A cycle produces the next state. Every record of the new state is
//     added; records that are not added again are removed from it.
//   - An ordinal identifies a record within its type. Identical records
//     share one ordinal, and a record keeps its ordinal from state to state
//     for as long as it is added in each.
//   - A snapshot blob holds a whole state. A delta blob turns the previous
//     state into the next one; a reverse delta turns the next state back
//     into the previous one. A header blob holds a state's header (its tags
//     and schemas) without records.
//   - Header tags are string pairs written into the header of every blob of
//     a state. The randomized tag of a state identifies it: a delta records
//     the tags of the states it leads from and to, so that a consumer only
//     applies it to the state it was computed from.
//   - A type's records are split into shards, a power of two of them, so that
//     no shard grows too large; see [Engine.SetTargetMaxTypeShardSize].
//   - A flat record is a record together with every record it references,
//     the unit of change of an incremental cycle.
//
// # Starting points
//
// [New] creates an empty [Engine], and [RestoreFromRead] one that continues
// from a state read by package
// [github.com/shadow-technologies/hollow-native/go/read]. Types are
// registered from schemas ([Engine.AddType], with schemas from package
// [schema]) or from Go struct types ([RegisterStructTypes]). Records are
// added in one of three ways:
//
//   - as Go structs, with [AddStruct], which adds a struct and everything it
//     references (Java's HollowObjectMapper); [StructSchemas] documents the
//     mapping;
//   - as an [ObjectRecord] filled field by field and added with
//     [Engine.AddObject], with lists, sets and maps added as ordinals with
//     [Engine.AddList], [Engine.AddSet] and [Engine.AddMap]: the fastest
//     way, which allocates nothing per record;
//   - as a [Record], a map from field name to value, with [Engine.Add]: the
//     most convenient, for tests and tools.
//
// A cycle then writes its blobs with [Engine.WriteSnapshot],
// [Engine.WriteDelta], [Engine.WriteReverseDelta] and [Engine.WriteHeader],
// and ends with [Engine.PrepareForNextCycle]. Writing the first blob of a
// cycle closes it to new records: adds then fail with
// [ErrNotAcceptingRecords] until the next cycle starts.
//
// An incremental cycle changes the previous state instead of adding a whole
// one: [Mutations] collect [FlatRecord] values to add or modify and
// [RecordKey] values to delete, by primary key, and [Engine.ApplyMutations]
// applies them. A [Compactor] moves records into the holes removed records
// leave, so that a long-lived state stays dense.
//
// # Concurrency
//
// Adding records to an [Engine] is safe from any number of goroutines; every
// cycle-level operation (writing blobs, starting the next cycle, restoring,
// compacting) must run alone. The [Engine] documentation lists which is
// which. An add that overlaps the start of a write or the end of a cycle is
// refused with [ErrNotAcceptingRecords] rather than racing with it, and the
// cycle's writes then return [ErrAddDuringWrite]. A type holds at most 2^29
// records (Hollow's 29-bit ordinals); adding a new record to a full type is
// an error and stores nothing. [ObjectRecord] and [FlatRecordWriter] values
// are not safe for concurrent use: give each goroutine its own. [FlatRecord]
// values are immutable and [Mutations] are safe for concurrent use.
//
// # Coming from Java
//
//	Java                                    Go
//	HollowWriteStateEngine                  Engine
//	HollowBlobWriter.writeSnapshot, ...     Engine.WriteSnapshot, ...
//	HollowObjectWriteRecord                 ObjectRecord
//	HollowList/Set/MapWriteRecord           Engine.AddList, AddSet, AddMap with Ref values
//	HollowObjectMapper.add                  AddStruct
//	HollowObjectMapper.initializeTypeState  RegisterStructTypes
//	FlatRecordWriter, FlatRecord            FlatRecordWriter, FlatRecord
//	RecordPrimaryKey                        RecordKey
//	HollowCompactor                         Compactor
//
// There is no separate blob writer: the engine writes its own blobs. Go
// structs map to schemas the way Java classes do, with differences in how a
// few values are stored (NaN, the minimum short, byte and char values, and
// values Hollow reads as null), which [StructSchemas] lists. The file
// docs/compatibility/status.md of this repository lists every known
// difference from Java Hollow.
package write
