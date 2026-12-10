// SPDX-License-Identifier: Apache-2.0

// Package read loads Hollow blobs and reads the records they hold. It is the
// consumer side of the Hollow format: [ReadSnapshot] loads a snapshot blob
// into an [Engine], [Engine.ApplyDelta] moves it to another version with a
// delta or reverse-delta blob, and the engine's type states read records in
// place, in Hollow's packed layout, without decoding them into Go values
// first. It corresponds to Java's HollowReadStateEngine, HollowBlobReader and
// the type read states.
//
// Most programs reach this package through package
// [github.com/shadow-technologies/hollow-native/go/consumer], which fetches
// blobs, plans refreshes and keeps an Engine current; its Engine method
// returns the engine of the current version. The type states of this
// package are Hollow's generic API (Java's GenericHollowObject and friends);
// the generated APIs of package
// [github.com/shadow-technologies/hollow-native/go/api] and the indexes of
// package [github.com/shadow-technologies/hollow-native/go/index] read
// through an Engine too. Blobs are written by package
// [github.com/shadow-technologies/hollow-native/go/write].
//
// # Hollow concepts
//
//   - A state is a data set at one version. A snapshot blob holds a whole
//     state; a delta blob turns one state into the next, and a reverse delta
//     turns it back.
//   - Each type of the data model has a type state holding its records. A
//     record is identified by its ordinal, a non-negative integer; an ordinal
//     is populated when it holds a record of the current state. Ordinals are
//     not dense: removed records leave holes.
//   - A reference field, and the elements of lists, sets and maps, hold the
//     ordinals of records of the referenced (element, key, value) type.
//   - A field is null when it has no value. Hollow marks null with reserved
//     values: the all-ones value of the field's width for INT, LONG,
//     BOOLEAN and REFERENCE fields, a flag for STRING and BYTES fields, and
//     [NullFloatBits] and [NullDoubleBits] for FLOAT and DOUBLE fields.
//   - A type's records are split into a power of two of shards; ordinal o
//     lives in shard o mod the shard count. Shards are invisible when reading
//     by ordinal.
//   - A set or map type may declare a hash key: field paths of its element
//     (key) type by which an element (key) is found. See [HashKey].
//
// # Reading records
//
// [Engine.Type] returns the [TypeState] of a type, which holds an
// [ObjectState], [ListState], [SetState] or [MapState] according to its
// kind. Each iterates its populated ordinals with Ordinals and reports
// whether an ordinal is populated with IsPopulated.
//
// [ObjectState] reads fields by name ([ObjectState.ReadString],
// [ObjectState.ReadInt], ...) or, faster, by the field's position
// ([ObjectState.FieldIndex], then [ObjectState.ReadStringByIndex], ...). The
// read methods return the value and true, or the zero value and false when
// the field is null, the ordinal is not populated, or the type has no such
// field. The by-name methods also return false for a field of another type.
// The by-position methods do not check the field's type: reading a field
// with the method of another type returns a meaningless value.
// [ObjectState.ReadOrdinal]
// reads a reference field as the ordinal of the referenced record, to be
// read from the referenced type's state.
//
// [ListState] reads the element ordinals of a list in order; [SetState] and
// [MapState] read elements and entries in Hollow's bucket order, as Java
// iterates them. Values, Elements, AppendElements, All and Entries differ
// only in how they return the ordinals.
//
// # Hash-key lookups
//
// A set or map type that declares a hash key (Set<Award> @HashKey(year,
// category)) places each element (or map key) in the bucket its key fields
// hash to, so a key is found by probing from that bucket:
// [SetState.FindElement], [MapState.FindEntry], [MapState.FindKey] and
// [MapState.FindValue], Java's findElement, findEntry, findKey and
// findValue. The lookups take the key's values in key field order and match
// them as Java does (see the Match methods of [HashKey]). They find nothing,
// and never panic, when the type declares no hash key, when the key cannot
// be bound to this read state (a type on a key field path is filtered out or
// absent; Java then has no key deriver), when the values are the wrong
// number or of the wrong type, when a value is nil (Java throws), and when
// the ordinal holds no record.
//
// Values convert as follows: INT and REFERENCE fields take any Go integer in
// int32 range, LONG fields any Go integer, FLOAT and DOUBLE fields float32 or
// float64, BOOLEAN fields bool, STRING fields string and BYTES fields a
// non-nil []byte.
//
// The lookups do not allocate. [SetState.FindElementInt64],
// [SetState.FindElementString] and their map counterparts are shortcuts for
// keys of one field. For keys of other shapes, [SetState.FindElementFunc]
// and [MapState.FindEntryFunc] probe with a hash built with [KeyHash] and a
// match function built with the typed Match methods of [HashKey].
//
// # Filtering
//
// [ReadSnapshotWithFilter] keeps only the types and fields a [Filter]
// selects, to save memory when a consumer needs part of a data set. Build a
// filter with [NewTypeFilter] (Java's TypeFilter), [IncludeTypes] or
// [IncludeFields]. Deltas applied to the engine later stay filtered.
//
// # Errors
//
// Blobs are validated as they are read: a corrupt blob is an error wrapping
// [ErrCorrupt] and a truncated one an error wrapping [io.ErrUnexpectedEOF],
// never a panic. A delta computed from a state other than the engine's
// current one is refused with an error wrapping [ErrDeltaMismatch]. A delta
// is read and validated in full before the engine changes, so a delta that
// fails leaves the engine as it was.
//
// # Concurrency
//
// Type states are immutable. [Engine.ApplyDelta] builds a new state for each
// type a delta changes and shares the states of the others, so an Engine
// value or a [TypeState] taken earlier keeps reading the version it was taken
// from, from any number of goroutines, without locks. Only ApplyDelta
// changes an Engine, and it must not run concurrently with other uses of the
// same Engine value; copy the Engine value (a small struct) to keep reading a
// version while another goroutine applies deltas to the original.
//
// # Coming from Java
//
//	Java                                   Go
//	HollowReadStateEngine                  Engine
//	HollowBlobReader.readSnapshot          ReadSnapshot, ReadSnapshotWithFilter
//	HollowBlobReader.applyDelta            Engine.ApplyDelta
//	HollowObjectTypeReadState              ObjectState
//	HollowList/Set/MapTypeReadState        ListState, SetState, MapState
//	getPopulatedOrdinals()                 Ordinals, Populated, OrdinalSet
//	findElement, findKey, findValue, ...   SetState.FindElement, MapState.FindKey, ...
//	HollowPrimaryKeyValueDeriver           HashKey
//	TypeFilter, TypeFilter.Builder         Filter, NewTypeFilter
//
// Java's read states are updated in place by a delta, so records read
// across a refresh may come from different versions; in Go a state never
// changes once built. Java's readInt and
// friends return a null sentinel (Integer.MIN_VALUE, NaN, null); the Go read
// methods return a second result instead.
package read
