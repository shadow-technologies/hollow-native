# Contributing to hollow-native

Thank you for helping. hollow-native holds native Go and Rust
implementations of Netflix's [Hollow](https://hollow.how) data format.
Its purpose is to be compatible with Java Hollow, so most of what follows is
about keeping that true.

Everyone taking part follows the [Code of Conduct](CODE_OF_CONDUCT.md).
Vulnerabilities are reported privately, as [SECURITY.md](SECURITY.md)
describes, not in issues.

## Before you start

For a bug, open an issue with what you did, what you expected and what
happened. A small program that writes a synthetic blob makes a useful
reproduction. Keep production snapshots, deltas, credentials and personal
data out of issues, pull requests and test fixtures.

For a new feature or a change of behaviour or API, open an issue to discuss
it before writing much code. Explain any departure from Java Hollow's design.

If you don't have write access, fork the repository and open a pull request
from a branch in your fork against `main`. A maintainer may need to approve
the workflow run before you see test results.

## Building and testing

The Go module is in `go/`. It needs the Go version named by the `go`
directive of `go/go.mod` or later (Go 1.23, the oldest the code needs; see
[RELEASING.md](RELEASING.md#supported-go-versions)) and has no dependencies
outside the standard library. Code and tests must build with that version.
From `go/`:

```bash
go build ./...
go vet ./...
gofmt -l .        # must print nothing
go test ./...
go test -race ./write/... ./read/... ./producer/... ./consumer/... ./index/... ./api/...
```

`go test ./...` includes the parity suite, which needs a JDK (11 or later) on
`PATH` and the Java reference in the `third_party/hollow-java` submodule:

```bash
git submodule update --init --recursive   # from the repository root
```

Without a JDK the parity suite skips. Set `HOLLOW_PARITY_REQUIRE_JAVA=1`, as
continuous integration does, to make that a failure instead.

The Rust implementation is a Cargo workspace in `rust/`: the library
`hollow-native`, the derive crate `hollow-native-derive` (`#[derive(Hollow)]`,
behind the library's `derive` feature), the parity driver `hollow-parity`,
and the documentation site's samples `hollow-docsite`. It needs Rust 1.85 or later (`rust-version` in
`rust/Cargo.toml`, the oldest the code needs; see
[RELEASING.md](RELEASING.md#supported-rust-versions)), and code and tests
must build with that version. From `rust/`:

```bash
cargo build --workspace --all-targets
cargo test --workspace                     # doctests included
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
cargo +1.85 check --workspace --all-targets   # the minimum
```

`cargo test --workspace` runs the library's tests against blobs Java wrote
(`rust/hollow-native/tests/data`); the comparison with Java itself is the
parity suite, run from `go/` with the Rust driver (below).

## Compatibility is defined by the parity suite

"Compatible with Java Hollow" means one thing here: the
[parity suite](parity/README.md) finds no difference. It runs the
implementation and Java Hollow (the version pinned in the submodule, recorded
in [Reference baseline](docs/compatibility/reference-baseline.md)) over the
same scenarios and compares what each produces, consumes and sees, and
compares their performance. From `go/`:

```bash
go test ./parity -run TestParity -parity.strict -count=1          # Go against Java
go test ./parity -run TestParity -parity.impl=java -count=1       # the self-check: Java against Java
go test ./parity -run 'TestParity/collections/consume/delta-chain' # one scenario and check
```

For Rust, build the driver from `rust/` with
`cargo build --release -p hollow-parity`, then, from `go/`:

```bash
go test ./parity -run TestParity -parity.impl "rust=$PWD/../rust/target/release/hollow-parity" -count=1
go test ./parity -run TestParity -parity.impl "rust=$PWD/../rust/target/release/hollow-parity" -parity.strict -count=1
```

A pull request must keep both green. If you believe a check is wrong rather
than the implementation, say so in the pull request with the evidence (what
Java does, in its sources): the suite is changed deliberately, never to make
an implementation pass.

### The known-gaps ratchet

`parity/known-gaps/<implementation>.txt` lists each acknowledged difference
from Java with its root cause. It only shrinks:

- a check that differs from Java must be fixed, or listed with its root
  cause (only when fixing it is out of reach of the change, and with the
  maintainers' agreement);
- an entry whose checks all pass must be deleted, and the suite fails until
  it is;
- `-parity.strict` fails on listed gaps too, and releases are made in strict
  mode, so a release has no known gap. Both files, `go.txt` and
  `rust.txt`, are empty today; keep them that way.

### Adding a scenario or a check

- **A generated scenario** (a data model and the cycles that change it) goes
  in `go/parity/cases.go`; **a hand-written edge case** goes in
  `parity/scenarios/` as JSON, in the format of the files there. Both run
  through every check.
- **A check** goes in `go/parity/checks.go`, with what it compares in
  `compare.go`. A check that needs something new from the implementations
  extends the driver protocol ([parity/README.md](parity/README.md#driver-protocol)),
  in the Java driver (`parity/java`) and in every implementation's driver
  (`go/parity/godriver`, `rust/hollow-parity`).
- Run the self-check (`-parity.impl=java`): Java against Java must be a
  clean sweep, or the new check or scenario is wrong.
- List the new check in the table of [parity/README.md](parity/README.md#functional-checks),
  and update [Status by area](docs/compatibility/status.md) when it covers a
  new area.

Performance is part of compatibility: an implementation must use no more
memory, CPU or disk than Java and answer no slower. A change on a hot path
(reading records, applying deltas, adding records, index lookups) comes with
before and after numbers from the benchmarks of the packages it touches (see
`go/perf` and the `Benchmark` functions next to the code), compared with
`benchstat`; in Rust, from release builds of the parity driver compared over
several interleaved runs. The performance comparison against Java
(`go test ./parity -run TestPerformance -parity.perf`, see
[parity/README.md](parity/README.md#performance-checks)) is memory hungry:
keep `-parity.perf.records` at or below about 40000 on an 8 GB machine.

## Documentation

Every change to public API or behaviour updates, in the same pull request:

1. **the package documentation**: every exported identifier has a doc
   comment that starts with its name, every public package has a package
   comment and at least one runnable example with checked output, and every
   doc link resolves. `go test ./internal/doccheck` enforces this (see
   `go/internal/doccheck`); it is the package-documentation guard and runs
   with the other tests;
2. **the documentation site** under `docs/`, on the pages that describe the
   changed behaviour. Every Go code block on the site is copied verbatim from
   tested code in `go/internal/docsite`, every Rust code block from the
   crate `rust/hollow-docsite` (whose recorded outputs
   `cargo test -p hollow-docsite` checks; `DOCSITE_UPDATE=1` rewrites
   them), and API links must name items that exist; `go test
   ./internal/docsite` checks the pages against both, and a Rust API link
   is also checked by compiling `rust/hollow-docsite` and documenting it
   with rustdoc warnings as errors (`go test ./internal/docsite -run
   TestDocsAPILinks -update` regenerates the link files after adding one).
   The same check covers the Rust blocks of the crates' READMEs. Build the site
   strictly, as continuous integration does, with
   [Zensical](docs/project/about-these-docs.md#building-the-site):

   ```bash
   python3 -m venv /tmp/hollow-docs && . /tmp/hollow-docs/bin/activate
   pip install -r docs/requirements.txt
   zensical build --strict
   ```

   The structure and rules of the site are in
   [Documentation blueprint](docs/project/blueprint.md) and
   [About these docs](docs/project/about-these-docs.md);
3. **the changelog**, `go/CHANGELOG.md` or `rust/CHANGELOG.md`, under
   `Unreleased`, written for users: what changed and, for a breaking change, what to do instead. Before
   v1 a breaking change is allowed, but only in a minor release, and it is
   listed under "Changed" or "Removed" ([RELEASING.md](RELEASING.md#breaking-changes)).

In Rust, the package documentation is rustdoc: every public item is
documented (`missing_docs` warns, and rustdoc warnings are errors in
continuous integration), each module's documentation explains the Hollow
concept and names its Java counterpart, and the examples worth teaching are
doctests, which `cargo test` runs.

Every source file starts with the line `// SPDX-License-Identifier:
Apache-2.0` followed by a blank line (Java and Rust files too), and every
`Cargo.toml` with `# SPDX-License-Identifier: Apache-2.0`;
`go test ./internal/licensecheck` checks them, and that each published
crate carries copies of the repository's `LICENSE` and `NOTICE`.

## Code

- Idiomatic Go, formatted with `gofmt`, clean under `go vet`.
- Idiomatic Rust, formatted with `rustfmt`, clean under `clippy` with
  warnings denied: code a Rust engineer would be glad to maintain, not a
  port of the Go or Java files.
- Errors carry context (`fmt.Errorf("read snapshot: %w", err)` in Go; error
  enums that implement `std::error::Error` in Rust); bad input, including a
  malformed blob, is an error, never a panic.
- No new dependencies: the Go module uses only the standard library, and so
  does the Rust library; the Rust derive crate uses `syn`, `quote` and
  `proc-macro2` and nothing else, and no crate has dev-dependencies. Tools
  are run with `go run module@version`, or installed, instead of being added
  to `go.mod` or a `Cargo.toml`.
- Safe Rust: each crate root says `#![deny(unsafe_code)]`. `unsafe` is
  allowed only by the maintainers' decision, in a small module of its own,
  after safe alternatives were tried and an interleaved benchmark on a
  parity workload showed a gain of at least 10%, with a `SAFETY:` comment on
  each block and Miri in continuous integration.
- Tests come with the change: a fix with a test that fails without it, a
  feature with tests of its behaviour and, where it touches Java's behaviour,
  parity coverage.

## Dependency updates

[Renovate](.github/renovate.json) can propose updates to the Rust macro
dependencies, Zensical and pinned GitHub Actions. Routine PRs open on
Mondays between 00:00 and 06:00 UTC, with a seven-day release age and at
most two open at once. Renovate cannot auto-merge under this configuration.
Keep the two Rust crates versioned together through the release procedure.
The [Java reference](docs/compatibility/reference-baseline.md) has its own
weekly comparison and review process.

For an Action update, verify the upstream release and commit before a
repository administrator adds the new exact SHA to the Actions allowlist.
Keep the old pin until the change lands. Re-run blocked checks after the
new pin is allowed. After merging, remove pins no workflow uses. If a
release workflow changed, follow the rehearsal steps in [RELEASING.md](RELEASING.md)
before the next tag.

## Commits and pull requests

- Keep a pull request to one change, and say in its description what it
  changes, why, and how it was tested (including the parity suite and, for a
  hot path, the benchmark numbers).
- Write commit messages that start with the area and say what changed, for
  example `read: refuse a delta whose origin tag differs`; explain why in the
  body when it is not obvious.
- Continuous integration (`.github/workflows/ci.yml`) must pass: build, vet,
  `gofmt`, the tests on the minimum, a middle and the latest Go version, the
  race detector, the parity suite with a JDK required, the self-check, the
  documentation build and the license checks; for Rust, the build and tests
  on the minimum and the latest stable Rust, `rustfmt`, `clippy`, rustdoc,
  `cargo package` of the published crates, and the parity suite with the
  Rust driver. Each job runs only when what
  it checks changed (`tools/ci/changed-areas.sh`): a change to documentation
  alone builds the site and runs the documentation tests, not the test
  suites, and a change to one implementation alone (its sources, its parity
  driver, its list of known gaps) does not run the other's jobs. The rules
  are a table of cases in `tools/ci/changed-areas-test.sh`: add a case when
  you add a directory. A change to a workflow file is checked with
  `actionlint`, and one to a release script with ShellCheck. An action used by a workflow is
  pinned to a commit, with its version in a comment (`uses: owner/action@<commit> # v1.2.3`),
  not to a tag, which can be moved.
- A maintainer reviews and merges. Releases are made by maintainers,
  following [RELEASING.md](RELEASING.md).

## License of contributions

hollow-native is licensed under the [Apache License, Version 2.0](LICENSE);
see also [NOTICE](NOTICE). By submitting a contribution you agree that it is
licensed under the same license, as section 5 of the Apache License provides
("inbound = outbound"). There is no contributor license agreement to sign.
Only submit work that you have the right to license this way, and keep the
attribution of code adapted from elsewhere (Java Hollow, for instance)
intact.
