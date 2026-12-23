# hollow-native

[![CI](https://github.com/shadow-technologies/hollow-native/actions/workflows/ci.yml/badge.svg?branch=main&event=push)](https://github.com/shadow-technologies/hollow-native/actions/workflows/ci.yml)
[![Documentation](https://img.shields.io/badge/docs-GitHub%20Pages-4051b5)](https://shadow-technologies.github.io/hollow-native/)
[![Go Reference](https://pkg.go.dev/badge/github.com/shadow-technologies/hollow-native/go.svg)](https://pkg.go.dev/github.com/shadow-technologies/hollow-native/go)
[![crates.io](https://img.shields.io/crates/v/hollow-native.svg)](https://crates.io/crates/hollow-native)
[![Rust API documentation](https://docs.rs/hollow-native/badge.svg)](https://docs.rs/hollow-native)

[Hollow](https://hollow.how) distributes an in-memory data set from one
producer to many consumers. These native Go and Rust libraries read and
write Java Hollow snapshots, deltas and reverse deltas. A Java producer can
serve Go and Rust consumers, and a Go or Rust producer can serve Java ones.

- [Get started with Go](https://shadow-technologies.github.io/hollow-native/go/get-started/) (Go 1.23 or later).
- [Get started with Rust](https://shadow-technologies.github.io/hollow-native/rust/get-started/) (Rust 1.85 or later). Enable
  the optional `derive` feature for a typed API generated from your structs.

This is new, version 0 software. It was written with AI assistance, has not
yet had a human code review and has not run in production. Before relying
on it, run a consumer alongside Java Hollow and compare checksums at the
same versions of your data.

Both implementations pass the [parity suite](parity/README.md) against
the [pinned Java Hollow commit](docs/compatibility/reference-baseline.md). See [coverage by area](docs/compatibility/status.md),
[deliberate differences](docs/compatibility/differences.md),
[features outside the port](docs/compatibility/not-ported.md) and
[performance measurements](docs/compatibility/performance.md).

The Go module is `github.com/shadow-technologies/hollow-native/go`, released
with tags `go/vX.Y.Z`; it is at version 0, where the API may still change in
a minor release. Install it with:

```bash
go get github.com/shadow-technologies/hollow-native/go@latest
```

[`go/README.md`](go/README.md) has an example and the package list, and
[`go/CHANGELOG.md`](go/CHANGELOG.md) what each release contains.

Install the [Rust crate](https://crates.io/crates/hollow-native) with
the optional `#[derive(Hollow)]` macro from your project directory.

```bash
cargo add hollow-native@0.1 --features derive
```

To test a local change, follow the
[local checkout instructions](docs/rust/get-started.md#add-the-crate).
See the [Rust example](rust/hollow-native/README.md#example),
[API documentation](https://docs.rs/hollow-native) and
[Rust changelog](rust/CHANGELOG.md). The library and its derive macro
share a single version and tag (`rust/vX.Y.Z`).

[RELEASING.md](RELEASING.md) describes versioning, the supported Go and Rust
versions and how releases are made.

## Documentation

The [documentation site](https://shadow-technologies.github.io/hollow-native/)
covers [Hollow concepts](https://shadow-technologies.github.io/hollow-native/concepts/),
compatibility and examples in both languages. If you already use Java
Hollow, start with the migration guide for
[Go](https://shadow-technologies.github.io/hollow-native/go/from-java/) or
[Rust](https://shadow-technologies.github.io/hollow-native/rust/from-java/).

[About these docs](docs/project/about-these-docs.md) explains how to build
it, and the [documentation blueprint](docs/project/blueprint.md) the
structure a new language section follows.

## Version compatibility

<!-- versions:matrix:begin -->
<!-- Generated from docs/compatibility/versions.json by go test ./internal/docsite -run TestDocsVersionMatrix -update; edit that file, not this section. -->

| Java Hollow | Go | Rust |
| --- | --- | --- |
| 7.17.1 | v0.1.2 to v0.1.3 | v0.1.0 to v0.1.1 |
| 7.17.0 | v0.1.0 to v0.1.1 | none |

<!-- versions:matrix:end -->

Each cell lists versions that passed strict parity against that Java Hollow
release. Other Java Hollow releases are untested. The matrix updates during
release preparation, so a version can appear here before publication.
See [published releases](https://github.com/shadow-technologies/hollow-native/releases)
and [what compatibility covers](docs/compatibility/versions.md).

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
