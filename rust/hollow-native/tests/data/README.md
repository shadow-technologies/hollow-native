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
