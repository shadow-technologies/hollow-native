# hollow-native

Native implementations of [Hollow](https://hollow.how), Netflix's format for
disseminating in-memory data sets from a single producer to many consumers:
Go, released, and Rust, complete and not yet released. Both read and write
the same blobs as Java Hollow, so that producers and consumers written in
either language can be mixed with Java ones; the parity suite establishes
that each one does.

Current status:

- The Go implementation under [`go/`](go/README.md) matches Java Hollow on
  every check of the parity suite (consuming Java's data, producing data Java
  consumes, and handing a delta chain back and forth), and is at or below
  Java on every memory, CPU, disk and latency metric the suite measures. See
  [Status by area](docs/compatibility/status.md),
  [Deliberate differences](docs/compatibility/differences.md) and
  [Not ported](docs/compatibility/not-ported.md).
- The Rust implementation under [`rust/`](rust/hollow-native/README.md) is
  complete and not yet released: the crates `hollow-native` and
  `hollow-native-derive`, which will be published on crates.io from tags
  `rust/vX.Y.Z`. It runs through the same parity suite as Go, with its own
  driver, and matches Java Hollow on every check: its known-gaps file,
  [`parity/known-gaps/rust.txt`](parity/known-gaps/rust.txt), lists none.
  [`rust/CHANGELOG.md`](rust/CHANGELOG.md) describes what its first release
  contains.
- The upstream Java implementation is included as the reference under
  `third_party/hollow-java`.

How far to trust it: this is new code at version 0. It has not yet run in a
production service. It was written with AI assistance (Anthropic's Claude),
and no person has reviewed it line by line. What stands behind it is the
parity suite, which compares each implementation with Java Hollow on every
change, and code reviews by separate AI agents whose findings were fixed
with tests. Try it against your own data before you depend on it: a consumer
running next to a Java one, compared by checksum, is a cheap way to do that.

The Go module is `github.com/shadow-technologies/hollow-native/go`, released
with tags `go/vX.Y.Z`; it is at version 0, where the API may still change in
a minor release. Install it with:

```bash
go get github.com/shadow-technologies/hollow-native/go@latest
```

[`go/README.md`](go/README.md) has an example and the package list, and
[`go/CHANGELOG.md`](go/CHANGELOG.md) what each release contains.
[RELEASING.md](RELEASING.md) describes versioning, the supported Go and Rust
versions and how releases are made.

Compatibility is defined by the parity suite in [`parity/`](parity/README.md),
which runs an implementation and Java Hollow over the same scenarios and
compares what each produces and reads.

The documentation is a [Zensical](https://zensical.org) site in [`docs/`](docs/index.md), shared by all
implementations: language-neutral [concepts](docs/concepts/index.md) and
[compatibility](docs/compatibility/index.md) pages, and one section per
language with the same page set (the [Go section](docs/go/index.md) and the
[Rust section](docs/rust/index.md)). Start with Install and first run
([Go](docs/go/get-started.md), [Rust](docs/rust/get-started.md)), or
Migrate from Java ([Go](docs/go/from-java.md), [Rust](docs/rust/from-java.md))
if you know Java Hollow.
[About these docs](docs/project/about-these-docs.md) explains how to build
it, and the [documentation blueprint](docs/project/blueprint.md) the
structure a new language section follows.

## Version compatibility

<!-- versions:matrix:begin -->
<!-- Generated from docs/compatibility/versions.json by go test ./internal/docsite -run TestDocsVersionMatrix -update; edit that file, not this section. -->

| Java Hollow | Go | Rust |
| --- | --- | --- |
| 7.17.0 | v0.1.0 | not released yet |

<!-- versions:matrix:end -->

Each cell lists the releases of an implementation that passed the parity
suite in strict mode against that release of Java Hollow. Other Java Hollow
releases are untested. [Version compatibility](docs/compatibility/versions.md)
lists every release and says what the pairing promises.

## Contributing

Contributions are welcome: [CONTRIBUTING.md](CONTRIBUTING.md) explains how to
build and test, how the parity suite decides what is correct, and what a pull
request needs. Everyone taking part follows the
[Code of Conduct](CODE_OF_CONDUCT.md). Report vulnerabilities privately, as
described in [SECURITY.md](SECURITY.md).

## License and attribution

hollow-native is licensed under the [Apache License, Version 2.0](LICENSE).

It is a derivative work of [Netflix Hollow](https://github.com/Netflix/hollow)
(Copyright Netflix, Inc., Apache License 2.0): the implementations here were
ported from Hollow's Java source, and follow its data format, algorithms and
behaviour. The [NOTICE](NOTICE) file carries the attribution, including the
notices carried forward from Hollow. This project is not affiliated with or
endorsed by Netflix. Contributions are accepted under the same license
(see [CONTRIBUTING.md](CONTRIBUTING.md#license-of-contributions)).
