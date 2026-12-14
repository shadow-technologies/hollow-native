# Tools

This page covers the Go tools for looking into a Hollow data set: printing
records, comparing states, following references, checksums, memory use, and
the command-line tools. After it you can inspect what a producer published
or a consumer holds, from Go code or from a shell.
{ .hn-lead }

Java Hollow ships a larger toolset, including web UIs. For each Java tool,
the table gives the Go counterpart, or what to use instead;
[Not ported](../compatibility/not-ported.md) lists the rest.

<div class="hn-mapping" markdown>

| Java tool | Go |
| --- | --- |
| `HollowMetricsCollector` | `producer.MetricsCollector` ([Produce](produce.md#metrics)), `consumer.MetricsCollector` ([Consume](consume.md#metrics)) |
| `HollowFilesystemBlobStorageCleaner` | Not ported; see [Cleaning the blob store](production.md#cleaning-the-blob-store) |
| Hollow Explorer UI | Not ported; see [Printing records](#printing-records) |
| History UI, `HollowHistory` | Not ported; see [Changes over time](#changes-over-time) |
| `HollowDiff`, diff UI | [Comparing two states](#comparing-two-states); no UI |
| Heap usage analysis | Indexes only; see [Memory use](#memory-use) |
| Usage tracking (`HollowSamplingDirector`) | Not ported |
| `TransitiveSetTraverser` | Partly: [`traverse.References`](#following-references) |
| `HollowFilterConfig`, `TypeFilter` | [Filtering](consume.md#filtering) |
| `HollowCombiner`, `HollowSplitter` | Not ported |
| `HollowStateDeltaPatcher` | Not ported |
| `HollowChecksum` | [Checksums](#checksums) |
| `HollowFieldMatchQuery`, index lookups | [`hollow-query`](#hollow-query), package [`query`][query] ([Scanning](index-and-query.md#scanning)) |

</div>

## Printing records

Java's Explorer UI is not ported. To look at records, print them:
[`stringifier.ObjectJSON`][stringifier.ObjectJSON] renders a record and
everything it references as JSON, and [`stringifier.Object`][stringifier.Object]
as text.

```go
func printRecord(w io.Writer, engine read.Engine, movie movieapi.Movie) error {
	text, err := stringifier.ObjectJSON(engine, "Movie", movie.Ordinal())
	if err != nil {
		return err
	}
	fmt.Fprintln(w, text)
	return nil
}
```

```text title="Output"
{"_ordinal":5,"_type":"Movie","actors":[{"_ordinal":1,"_type":"Actor","actorId":102,"actorName":"Laurence Fishburne"},{"_ordinal":4,"_type":"Actor","actorId":105,"actorName":"Sam Neill"}],"id":6,"releaseYear":1997,"title":"Event Horizon"}
```

Both formats are meant for people, not for parsing back, and differ from
the output of Java's `HollowRecordStringifier` and
`HollowRecordJsonStringifier`: the package documentation of
[`stringifier`][stringifier] describes them. A BYTES field is written as
Java writes it, as the signed values of its bytes (`[1, 2, -3]`, or the
JSON array `[1,2,-3]`).

`hollow-query` (see [below](#hollow-query)) finds records in a snapshot file
from the command line, with the lookups of
[Indexes and queries](../concepts/indexes.md).

## Changes over time

Java's history tool records the changes of every delta a consumer applies and
shows them in a UI. It is not ported. Two things in Go cover part of it:

* A consumer's [version holds](consume.md#version-holds)
  compute the records added and removed between two versions it went
  through, by type.
* Package [`history`][history] and the `hollow-history` command compare one
  type between two states, as described next.

## Comparing two states

Package [`diff`][diff] compares every object type of two states, and
[`history.DiffObjects`][history.DiffObjects] one type. As Java's `HollowDiff`,
they match the records of the two states by primary key, so they compare any
two states, of one delta chain or of two different ones: a key only the
before state has is *removed*, a key only the after state has is *added*,
and a key both have with different contents is *modified*, with the names
of the fields that differ.

The comparison uses the newer schema's primary key, or the older one's if
only it has one. Duplicate keys pair in ascending ordinal order. A null key
field matches another null in the same position. If a key path crosses a
null reference, fails to bind in either schema, or neither schema declares
a key, the entire type is matched by content. In that case a changed
record shows as removed and added. `MatchedBy` lists the key paths used.

Fields compare by name, with missing equivalent to null. References
compare by the contents of the records they point to. List order matters.
Set and map order do not. A key path ending in `!` explicitly uses a
referenced record's ordinal. The result gives removed ordinals in the
before state and added ordinals in the after state.

```go
func printDiff(w io.Writer, before, after read.Engine) {
	for _, change := range diff.Objects(before, after).TypeChanges {
		fmt.Fprintf(w, "%s: removed %v, added %v, modified %v\n",
			change.Type, change.Removed, change.Added, change.Modified)
	}
}
```

Between the two versions of the [Walkthrough](walkthrough.md#producing-a-delta),
where movie 3 was removed and movies 4 and 5 added:

```text title="Output"
Movie: removed [2], added [3 4], modified []
```

`Removed` and `Added` show that movie 3 (ordinal 2 of the first state) is
gone and movies 4 and 5 (ordinals 3 and 4 of the second) are new; no movie
kept its key with different contents, so `Modified` is empty. Collection
types are not listed: a changed collection shows as a modified field of the
records that reference it.

## Memory use

Java can report the approximate heap footprint of each type
(`getApproximateHeapFootprintInBytes`). The Go read states have no such
method. Indexes report theirs with `ApproxHeapFootprintInBytes`
([`index.UniqueKey.ApproxHeapFootprintInBytes`][index.UniqueKey.ApproxHeapFootprintInBytes]),
and the Go runtime's memory statistics (`runtime.ReadMemStats`, or the heap
profile of `net/http/pprof`) show what the data set costs a process.

## Following references

[`traverse.References`][traverse.References] visits a record and, as long as
the visit function returns true, every record it references, directly or
transitively, once each:

```go
func printReachable(w io.Writer, engine read.Engine, movie movieapi.Movie) {
	traverse.References(engine, "Movie", movie.Ordinal(), func(typeName string, ordinal int32) bool {
		fmt.Fprintln(w, typeName, ordinal)
		return true // and visit what this record references
	})
}
```

```text title="Output"
Movie 5
SetOfActor 1
Actor 1
Actor 4
```

This is the downward half of Java's `TransitiveSetTraverser`
(`addTransitiveMatches`). The upward half, finding the records that reference
a selection (`addReferencingOutsideClosure`), is not ported.

## Checksums

[`checksum.ForEngine`][checksum.ForEngine] computes the checksum of a state,
the value Java's `HollowChecksum` computes for the same data. The producer's
integrity check uses it to verify that each delta leads to the state the
snapshot holds. Comparing checksums is also a cheap way to confirm that two
consumers, or a Go and a Java consumer, hold the same data.

[`checksum.ForEngineWithCommonSchemas`][checksum.ForEngineWithCommonSchemas]
compares states whose data models differ, as Java's
`forStateEngineWithCommonSchemas` does: an object type is checksummed over
the fields both schemas have, a list, set or map type only when its schema is
the same in both. The producer's integrity check uses it when a cycle changes
the data model.

!!! differs "Differs from Java"
    Where Java throws, the checksum over common schemas leaves out what it
    cannot compare: a type of another kind in each state, a list, set or map
    type whose schema differs (element, key or value type, hash key), and an
    object field of the same name with another type (or a reference to
    another type).

## Command-line tools

The module has small command-line tools under `go/cmd`. Install them with
`go install`:

```bash
go install github.com/shadow-technologies/hollow-native/go/cmd/hollow-query@latest
```

The examples below run in the directory the [first-run demo](get-started.md)
program published to, whose last snapshot holds four movies, two of them
released in 2024.

### hollow-checksum

Prints the checksum of a snapshot:

```bash
hollow-checksum snapshot-20261209162546003
```

```text
-608266158
```

### hollow-query

Looks records up in a snapshot and prints the type and ordinal of each match.
Run it without arguments for the list of subcommands.

```bash
hollow-query primary snapshot-20261209162546003 Movie 4
```

```text
Movie 3
```

`primary` looks a record up by its primary key, `unique` by any key (field
paths and values separated by commas), `field` scans one type for a field
path's value, and `match` scans every type for a field name's value:

```bash
hollow-query unique snapshot-20261209162546003 Movie title,releaseYear "Sequel 3,2024"
hollow-query field snapshot-20261209162546003 Movie releaseYear 2024
hollow-query match snapshot-20261209162546003 title "Pulp Fiction"
```

```text
Movie 4
Movie 3
Movie 4
Movie 2
```

`hash` builds a hash index and prints what its select path reaches; here the
titles of the movies released in 2024:

```bash
hollow-query hash snapshot-20261209162546003 Movie title releaseYear 2024
```

```text
Sequel 2
Sequel 3
```

### hollow-diff and hollow-history

`hollow-diff` compares every object type of two snapshots, and
`hollow-history <type>` one type, as described in
[Comparing two states](#comparing-two-states). Both print JSON:

```bash
hollow-diff snapshot-20261209162545001 snapshot-20261209162546003
```

```text
{
  "TypeChanges": [
    {
      "Type": "Movie",
      "MatchedBy": [
        "id"
      ],
      "Added": [
        3,
        4
      ],
      "Removed": [
        2
      ],
      "Modified": null
    }
  ]
}
```

### hollow-codegen

Generates the typed API of a data model; see
[Generating the API](read-data.md#generating-the-api).
