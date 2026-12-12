# Test data written by Java Hollow

The integration tests in `tests/java_data.rs`, the unit tests of the `read`
module (`src/read/tests.rs`) and the parity driver's tests read these
files, which Java Hollow 7.17.0 (the submodule `third_party/hollow-java`)
wrote.

## Blobs of the `edge-dedup` scenario

`edge-dedup-snapshot-1.blob`, `edge-dedup-delta-1-2.blob` and
`edge-dedup-reversedelta-2-1.blob` are the snapshot of version 1, the delta
from version 1 to 2 and the reverse delta from 2 to 1 that the Java parity
driver publishes for `parity/scenarios/edge-dedup.json`. They were produced
from the repository root with:

```sh
jar="$(parity/java/build.sh)"
java -jar "$jar" produce --scenario parity/scenarios/edge-dedup.json --out "$dir"
```

and copied from `$dir/snapshot-1`, `$dir/delta-1-2` and
`$dir/reversedelta-2-1`. Their header tags include the time of the
producer's cycle, so a new run gives different bytes with the same
structure; the tests check only what does not change between runs.

## Schemas

`schemas/*.schema.bin` are single schemas in their binary form, written by
Java's `HollowSchema.writeTo`. They are copies of
`go/testdata/java-fixtures/schemas`, which `tools/java-fixtures/generate.sh`
regenerates.

## The `spike-mixed` snapshot

`spike-mixed-snapshot-1.blob` is the snapshot the Java parity driver
publishes for the scenario `spike-mixed.json` in this directory: one
object type with a field of every type, nulls, non-ASCII text (accents,
CJK, a character outside the BMP), and a list, a set and a map type, with
the shard counts pinned to 4 and 2. It was produced from the repository
root with:

```sh
jar="$(parity/java/build.sh)"
java -jar "$jar" produce --scenario rust/hollow-native/tests/data/spike-mixed.json --out "$dir"
```

and copied from `$dir/snapshot-1`. The driver's `digest.rs` checks the
`read-all` digest (`parity/README.md`) of it and of
`edge-dedup-snapshot-1.blob` against the digests the Java and Go drivers'
`bench --workload read-all` report for the same files.

## The `collections` snapshot

`collections-snapshot-1.blob` is the snapshot the Java parity driver
publishes for the scenario `collections.json` in this directory: sets and
maps with and without a hash key (one keyed by a non-ASCII string), a list
of sets, empty and null collections, and two shards for `Book` and
`SetOfBook`. It was produced, like the others, with

```sh
java -jar "$jar" produce --scenario rust/hollow-native/tests/data/collections.json --out "$dir"
```

and copied from `$dir/snapshot-1`.

## Delta chains

The unit tests of delta application (`src/read/delta/tests.rs`) walk three
chains that the Java parity driver publishes for the scenarios
`delta-collections.json`, `delta-reshard.json` and `delta-model.json` in this
directory, which `go/parity/scenario` generated:

| Chain | What its deltas exercise | Versions |
| --- | --- | --- |
| `delta-collections` | lists, sets and maps (with and without hash keys) over 1 to 8 shards; records added, removed and replaced, ordinals reused, widths growing | 1 to 4 |
| `delta-reshard` | the producer reshards types as they grow and shrink (`typeResharding`): `String` goes from 4 to 8 to 16 shards and back to 4 | 1 to 6 |
| `delta-model` | the data model grows at version 3: `Movie` gains the field `released` | 1 to 4 |

For each, `<chain>-delta-<v>-<v+1>.blob` and `<chain>-reversedelta-<v+1>-<v>.blob`
are every delta and reverse delta, and `<chain>-snapshot-1.blob` the first
snapshot (and `delta-model-snapshot-4.blob` the last one of the grown model).
The other snapshots are left out: Java writes 2 KB of populated-ordinal bits
per type into each, which would make the directory ten times larger; the
tests check instead that every state the chain reaches has Java's checksum of
that version's snapshot, as the Java driver's checksum dump reports it:

| Chain | Java checksums of versions 1, 2, ... |
| --- | --- |
| `delta-collections` | -276998546, -1624315415, -229555310, 1185284743 |
| `delta-reshard` | 360638574, -898467193, 1701092157, -1215985357, 1372366127, -1090950741 |
| `delta-model` | -263817159, -863482892, -1338913120, 2010509172 |

They were produced from the repository root with

```sh
jar="$(parity/java/build.sh)"
java -jar "$jar" produce --scenario rust/hollow-native/tests/data/delta-collections.json --out "$dir"
java -jar "$jar" produce --scenario rust/hollow-native/tests/data/delta-reshard.json --out "$dir"
# A producer has one data model: the chain is produced in two stretches, the
# second restoring the state the first published.
java -jar "$jar" produce --scenario rust/hollow-native/tests/data/delta-model.json --out "$dir" --from-cycle 0 --to-cycle 2
java -jar "$jar" produce --scenario rust/hollow-native/tests/data/delta-model.json --out "$dir" --from-cycle 2 --to-cycle 4 --restore-version 2
```

(each into its own `$dir`), and the checksums with
`java -jar "$jar" dump --blobs "$dir" --out OUT snapshot:1 snapshot:2 ...`.
A new run gives other randomized tags and header tags, and the same records.

## Checksums

The tests compare `ReadState::checksum` with what Java's `HollowChecksum`
computes for the same files, as the Java driver's checksum dump reports it
(`java -jar "$jar" dump --blobs DIR --out OUT snapshot:1`, with the file
copied to `DIR/snapshot-1`, and `--filter FILE` for a filtered state):

| Snapshot | Filter | Checksum |
| --- | --- | --- |
| `edge-dedup-snapshot-1.blob` | none | -1941499162 |
| `spike-mixed-snapshot-1.blob` | none | -3291364 |
| `collections-snapshot-1.blob` | none | 1168523904 |
| `collections-snapshot-1.blob` | `{"rules":[{"op":"exclude","type":"Book"},{"op":"include","type":"Book","field":"n"},{"op":"excludeRecursive","type":"SetOfTag"}]}` | -902660182 |

## The index edge fixture

`index-edge-snapshot.blob` is the edge fixture of the Go index tests
(`go/index/edge_fixture_test.go`): a snapshot covering every field type,
nulls, the values Hollow reads nulls as, NaN and -0, duplicate keys,
references that expand, and lists, sets and maps. `index-edge-probe.txt` is
the query script `go/index/probe_java_test.go` writes for it, and
`index-edge-probe.golden` is a copy of `go/index/testdata/java-edge-probe.golden`:
the answers Java's `HollowPrimaryKeyIndex` and `HollowHashIndex` give to that
script on that snapshot. The unit test `index::golden` answers the script
with the Rust indexes and compares with Java's answers, allowing only the
deliberate differences Go's test allows. The snapshot and the script were
written, from `go/`, with:

```sh
INDEX_PROBE_DIR="$dir" go test ./index -run TestWriteJavaProbeInputs
```

and copied from `$dir/snapshot.bin` and `$dir/queries.txt`. The Go writer is
deterministic, so the ordinals the script names are those of this snapshot.
