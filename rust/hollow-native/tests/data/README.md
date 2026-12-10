# Test data written by Java Hollow

The integration tests in `tests/java_data.rs` read these files, which Java
Hollow 7.17.0 (the submodule `third_party/hollow-java`) wrote.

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

and copied from `$dir/snapshot-1`. `tests/spike_digest.rs` checks the
`read-all` digest (`parity/README.md`) of it and of
`edge-dedup-snapshot-1.blob` against the digests the Java and Go drivers'
`bench --workload read-all` report for the same files.
