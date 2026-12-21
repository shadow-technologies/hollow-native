# Reference baseline

The implementations in this repository take one release of Java Hollow as
their behavioural reference. This page records which one, where it lives in
the repository, and what changing it involves. After it you know which Java
version "parity" refers to.
{ .hn-lead }

## The pinned version

| | |
| --- | --- |
| Release | Java Hollow 7.17.0 |
| Submodule path | `third_party/hollow-java` |
| Remote | `https://github.com/Netflix/hollow.git` |
| Commit | `8cb5086a8cd41d0469a4d2ee475972749b725a17` (tag `v7.17.0`) |

Initialize it with `git submodule update --init --recursive` before running
the parity suite or reading the Java sources the [Blob format](../reference/blob-format.md)
page cites.

## Changing it

All compatibility fixtures and parity results are tied to this commit. When
the submodule is upgraded, regenerate the affected fixtures
(`tools/java-fixtures/generate.sh`), rerun the parity suite, and update the
[compatibility pages](index.md) in the same change.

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

<!-- Temporary branch protection check. -->
