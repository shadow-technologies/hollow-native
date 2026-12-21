# Reference baseline

The implementations in this repository use a specific Java Hollow commit as
their behavioural reference. This page records which one, where it lives in
the repository, and what changing it involves. After it you know which Java
version "parity" refers to.
{ .hn-lead }

## The pinned version

| | |
| --- | --- |
| Release | Java Hollow 7.17.1 |
| Submodule path | `third_party/hollow-java` |
| Remote | `https://github.com/Netflix/hollow.git` |
| Commit | [`b1410e64a0ff30031b4aa4961e31931cb852531e`](https://github.com/Netflix/hollow/commit/b1410e64a0ff30031b4aa4961e31931cb852531e) |

The release row identifies the most recent tag on the pinned commit's history.
Tests run against the exact commit, two commits after `v7.17.1`.

[Changes since 7.17.0](https://github.com/Netflix/hollow/compare/v7.17.0...b1410e64a0ff30031b4aa4961e31931cb852531e)
include the removal of Java version holds in 7.17.1. Go still supports
[`HoldVersion`](../go/consume.md#version-holds) and Rust callers can keep
[a bundle](../rust/consume.md#version-holds). The two later commits optimize
array copies and Java object hash codes. The schema digest written to blobs
is unchanged.

Initialize it with `git submodule update --init --recursive` before running
the parity suite or reading the Java sources the [Blob format](../reference/blob-format.md)
page cites.

## Changing it

The **Java reference** workflow compares the pin with Netflix's `master`
every Monday at 06:17 UTC and on manual runs. A mismatch fails that
workflow and links to the upstream diff. The workflow reads the remote
commit ID only. It never runs new upstream code or changes a branch.

1. Review the upstream diff before updating the submodule. Check the blob
   format, schema digests, consumer and producer behavior, and index semantics.
   Record the impact on each language, including any API kept for compatibility.
2. Update the submodule pin, this page, the Rust crate's README and crate docs,
   and both changelogs. Distinguish the exact commit from its nearest tag.
3. Run `tools/java-fixtures/generate.sh DIR` with an empty temporary
   directory as `DIR`, then `diff -qr go/testdata/java-fixtures DIR`.
   The generator fixes the two state identifiers so CI can compare every
   byte, including the links between snapshots and deltas. Investigate any
   change before replacing fixtures.
4. Run both strict parity suites, the Java self-check and the public data
   replay. CI runs 50 random models per language on a reference change.
   Verify a release tag separately before adding it to the release matrix.
5. Commit the implementation changes, then [record both performance runs](performance.md#recording-a-run)
   on a quiet machine. Include the reports and regenerated page in the same
   PR. CI checks the reference commit in both reports and the documentation.

## Scope

The compatibility target is the core Hollow data format and SDK:

1. schemas and binary schema encoding;
2. blob headers, snapshots, deltas and reverse deltas;
3. read state engine behaviour;
4. write state engine behaviour;
5. producer and consumer orchestration;
6. indexing, filtering, checksums and operational tooling.

Java's UI servers and Java-specific adapters are reference material, not API
commitments ([Not ported](not-ported.md)).
