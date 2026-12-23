# Version compatibility

Each release of an implementation is verified against one release of Java
Hollow. This page shows which, for every release so far. After it you know
which version of an implementation to pair with the Java Hollow you run, and
what the pairing does and does not promise.
{ .hn-lead }

## The matrix

<!-- versions:matrix:begin -->
<!-- Generated from docs/compatibility/versions.json by go test ./internal/docsite -run TestDocsVersionMatrix -update; edit that file, not this section. -->

| Java Hollow | Go | Rust |
| --- | --- | --- |
| 7.17.1 | v0.1.2 to v0.1.3 | v0.1.0 to v0.1.1 |
| 7.17.0 | v0.1.0 to v0.1.1 | none |

<!-- versions:matrix:end -->

A row is a release of Java Hollow that this project used as its reference. A
cell lists the releases of one implementation that passed the
[parity suite](index.md) in strict mode against that reference: they consume
what that Java release produces, produce what it consumes, and continue a
delta chain it started, with no known difference.

Releases in the same row were each checked against the same Java release.
They are not checked against each other directly: they exchange data because
they read and write the same blobs as Java.

Between releases, the `main` branch is verified against the exact commit on
[Reference baseline](reference-baseline.md).

## Other versions of Java Hollow

"Verified against" is the only claim this page makes. A Java Hollow release
that is not in the matrix has not been tested: it may exchange data with
these implementations without trouble, and this project has no evidence
either way.

To find out for a version you depend on, point the reference at it and run
the suite: [Reference baseline](reference-baseline.md#changing-it) describes
how. A difference shows up as a failing check that names the scenario and
the value that differs.

## Releases

The dates below come from the changelogs. A version enters the matrix
when its release PR lands. Check [GitHub Releases](https://github.com/shadow-technologies/hollow-native/releases)
for publication status. A link below may be pending while publication runs.

<!-- versions:releases:begin -->
<!-- Generated from docs/compatibility/versions.json by go test ./internal/docsite -run TestDocsVersionMatrix -update; edit that file, not this section. -->

| Release | Date | Verified against |
| --- | --- | --- |
| [Go v0.1.3](https://github.com/shadow-technologies/hollow-native/releases/tag/go/v0.1.3) | 2026-12-23 | Java Hollow 7.17.1 |
| [Rust v0.1.1](https://github.com/shadow-technologies/hollow-native/releases/tag/rust/v0.1.1) | 2026-12-23 | Java Hollow 7.17.1 |
| [Go v0.1.2](https://github.com/shadow-technologies/hollow-native/releases/tag/go/v0.1.2) | 2026-12-21 | Java Hollow 7.17.1 |
| [Rust v0.1.0](https://github.com/shadow-technologies/hollow-native/releases/tag/rust/v0.1.0) | 2026-12-21 | Java Hollow 7.17.1 |
| [Go v0.1.1](https://github.com/shadow-technologies/hollow-native/releases/tag/go/v0.1.1) | 2026-12-14 | Java Hollow 7.17.0 |
| [Go v0.1.0](https://github.com/shadow-technologies/hollow-native/releases/tag/go/v0.1.0) | 2026-12-10 | Java Hollow 7.17.0 |

<!-- versions:releases:end -->

## How a release gets its row

The matrix and the list above are generated from
`docs/compatibility/versions.json`. A release adds one entry to that file,
in the pull request that prepares it. A test fails when a released version
in an implementation's changelog has no entry, when an entry names a version
the changelog does not have, or when the changelog section of a release does
not name the Java Hollow version the entry gives.
