# In-memory layout

A consumer keeps each type in a few large arrays rather than one object per
record, which is what makes a Hollow data set compact. This page describes
that layout for objects, lists, sets, maps and indexes. After it you can
predict how much memory a type takes and why a modeling choice changes it.
{ .hn-lead }

This is how Java Hollow and the Go and Rust implementations lay out a type
in memory; the Rust read state reads records in place in this layout, as
the blob carries it.
[Data model and schemas](../concepts/data-model.md#modeling-for-memory)
draws the modeling consequences, and
[Memory, sharding and double snapshots](../concepts/memory-and-sharding.md)
explains when a consumer holds more than one copy.

## Objects

Every record of an object type has the same number of bits, the sum of its
fields' widths, and all records are packed one after another into
one array of 64-bit words. A record's position is its ordinal times the
record width, so no per-record bookkeeping is needed. `int`, `long` and
reference fields are as wide as their largest value requires; integers are
zig-zag encoded, so small negative values stay narrow; references hold the
referenced record's ordinal. `float` and `double` fields take 32 and 64 bits.
`string` and `bytes` fields keep their bytes in one array per field, and the
record holds the offset where its value ends; the previous record's offset
gives the start. Null is the all-ones value of a field's width, a reserved
bit pattern for `float` and `double`, and a flag bit for `string` and
`bytes`.

For the three movies of the [indexing examples](../concepts/indexes.md) (The
Matrix, Event Horizon and John Wick, with ids 1, 6 and 7), each field of
`Movie` takes these widths:

=== "Go"

    A type state's shards expose the widths:

    ```go
    func printRecordLayout(w io.Writer, engine read.Engine) {
    	movies, ok := engine.Type("Movie")
    	if !ok {
    		return
    	}
    	shard := movies.Object.Shards[0]
    	for i, field := range movies.Schema.Fields {
    		fmt.Fprintf(w, "%s: %d bits\n", field.Name, shard.BitsPerField[i])
    	}
    	fmt.Fprintf(w, "record: %d bits\n", shard.BitsPerRecord)
    }
    ```

    ```text title="Output"
    id: 4 bits
    title: 7 bits
    releaseYear: 12 bits
    actors: 2 bits
    record: 25 bits
    ```

=== "Rust"

    The Rust read state keeps the widths private: its public API reads
    fields, not bits. The widths are those above, since they are the
    blob's: the read state does not re-encode what it loads. To see the
    memory a state takes, measure the process
    ([Tools](../rust/tools.md#memory-use)).

The ids (1, 6 and 7) need 4 bits once zig-zag encoded, the release years 12,
the title field holds the end offset of each title in the title bytes, and
`actors` references one of three sets. Each movie takes 25 bits, laid out one
after another:

```text
bit:      0                         25                        50
          | id | title | year | ac | id | title | year | ac | id | ...
ordinal:  0                         1                         2
```

## Lists

One array holds the element ordinals of all lists, list after list, each
element as wide as the highest element ordinal needs; a second array
holds, per record, the position where its elements end.

## Sets and maps

Each record is an open-addressed hash table of buckets, sized to a power of
two with a load factor of at most 70%, stored in one array
for the whole type. A set bucket holds an element ordinal; a map bucket holds
a key ordinal and a value ordinal; an empty bucket holds the all-ones value.
Elements are placed by the hash of their hash key, which is what lets a
lookup by hash key go straight to the right bucket. A second array holds each
record's size and the position where its buckets end.

## Indexes

Indexes follow the same idea: a primary key index is an open-addressed
table of record ordinals that stores no key values, and compares a key with
the fields of the record a bucket points to. The Go and Rust indexes also keep a
few bits of each key's hash in room Java's table leaves unused, so that a lookup
skips most non-matching records without reading them.
