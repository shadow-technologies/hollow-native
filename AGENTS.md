# AGENTS.md

## Cursor Cloud specific instructions

### Overview

This is a library monorepo (`hollow-native`) providing native Go and Rust implementations of the Netflix Hollow data format. There are no services to run — this is a pure library/SDK repo.

### Languages and Toolchain

- **Go** module at `go/`: its `go` directive (`go 1.23.0`) is the minimum Go version, the oldest the code needs (range-over-function iterators), and CI tests it, the previous stable release and the latest stable one (policy in `RELEASING.md`, "Supported Go versions"). The `go` at `/usr/local/go/bin/go` (1.23.4) satisfies the directive and is used as is. To test another version, set it explicitly, for example `GOTOOLCHAIN=go1.27.5 go test ./...` (downloaded the first time, which needs network access); `GOTOOLCHAIN=local` keeps 1.23.4
- **Rust** Cargo workspace at `rust/` (complete, at parity with Java, not yet released): the library `hollow-native`, the proc-macro crate `hollow-native-derive` (`#[derive(Hollow)]`, behind the library's `derive` feature), both published from `rust/vX.Y.Z` tags, the parity driver `hollow-parity` and the documentation site's tested samples `hollow-docsite` (both `publish = false`). Edition 2024; `rust-version = "1.85"` in `rust/Cargo.toml` is the minimum, the oldest Rust the code needs, and CI tests it and the latest stable (policy in `RELEASING.md`, "Supported Rust versions"). The default `stable` toolchain is installed, and `1.85.0` for the minimum: `cargo +1.85.0 check --workspace --all-targets`
- Reference Java implementation at `third_party/hollow-java` (git submodule)

### Key Commands

| Task | Command | Working Dir |
|------|---------|-------------|
| Build Go | `go build ./...` | `go/` |
| Test Go | `go test ./...` | `go/` |
| Vet Go | `go vet ./...` | `go/` |
| Lint Go | `golangci-lint run ./...` | `go/` |
| Format check | `gofmt -l .` (prints nothing) | `go/` |
| Race detector (core packages) | `go test -race ./write/... ./read/... ./producer/... ./consumer/... ./index/... ./api/...` | `go/` |
| Parity vs Java (functional) | `go test ./parity -run TestParity` (add `-parity.strict` to fail on listed gaps; `-parity.impl=java` is the self-check) | `go/` |
| Parity vs Java (performance) | `go test ./parity -run TestPerformance -parity.perf` | `go/` |
| Build the docs site | `pip install -r docs/requirements.txt` in a virtualenv (Python 3.11+), then `zensical build` (strict by configuration; see `docs/project/about-these-docs.md`) | repo root |
| Init submodule | `git submodule update --init --recursive` | repo root |
| API compatibility with the previous release | `tools/release/check-api.sh X.Y.Z` | repo root |
| Build Rust | `cargo build --workspace --all-targets` | `rust/` |
| Test Rust (doctests included) | `cargo test --workspace` (one module while iterating: `cargo test -p hollow-native read::`) | `rust/` |
| Format check Rust | `cargo fmt --all --check` | `rust/` |
| Lint Rust | `cargo clippy --workspace --all-targets -- -D warnings` | `rust/` |
| Rust docs (warnings are errors) | `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` | `rust/` |
| Rust samples of the documentation site | `cargo test -p hollow-docsite` (`DOCSITE_UPDATE=1` rewrites the recorded outputs); the pages are checked against them by `go test ./internal/docsite` (from `go/`, `-update` regenerates the API link files) | `rust/` |
| Rust on the minimum version | `cargo +1.85.0 check --workspace --all-targets` | `rust/` |
| What a crate's package holds | `cargo package -p hollow-native --list` (add `--allow-dirty` with uncommitted changes) | `rust/` |
| Build the Rust parity driver | `cargo build --release -p hollow-parity` | `rust/` |
| Parity, Rust vs Java (functional) | `go test ./parity -run TestParity -parity.impl "rust=$PWD/../rust/target/release/hollow-parity"` (add `-parity.strict`, `-parity.random 30 -parity.seed 7`) | `go/` |
| Parity, Rust vs Java and vs Go (performance) | `go test ./parity -run TestPerformance -parity.perf -parity.impl "rust=$PWD/../rust/target/release/hollow-parity" -parity.impl.toolchain "$(rustc --version)" -parity.perf.baseline go -parity.perf.records 40000 -parity.perf.java "-Xmx1500m"` | `go/` |
| Rust vs Java on the public fake-data chain | `tools/java-fixtures/download-fakedata.sh DIR`, then `HOLLOW_FAKEDATA_DIR=DIR go test ./parity -run TestPublicFakeData -parity.impl "rust=$PWD/../rust/target/release/hollow-parity"` | `go/` |
| Rust API compatibility with the previous release | `tools/release/check-api-rust.sh X.Y.Z` (needs `cargo-semver-checks` 0.52.0 and Rust 1.100.1, see `RELEASING.md`; the release workflow runs it) | repo root |

### Important Notes

- Compatibility with Java Hollow is defined by the parity suite (`parity/README.md`). It needs a JDK and the submodule; without them it skips, unless `HOLLOW_PARITY_REQUIRE_JAVA=1` is set (as CI does), which makes it fail. A check that differs from Java must be fixed or listed with its root cause in `parity/known-gaps/go.txt` (`parity/known-gaps/rust.txt` for Rust), and an entry whose checks all pass must be deleted. Never weaken a check to make an implementation pass.
- The performance comparison is opt-in and memory hungry: keep `-parity.perf.records` at or below about 40000 on an 8 GB machine, cap the JVM with `-parity.perf.java "-Xmx1500m"`, and do not run it alongside other tests.
- Go binary path: ensure `/usr/local/go/bin` and `$HOME/go/bin` are in `PATH`.
- The git submodule must be initialized before referencing the Java implementation (`git submodule update --init --recursive`).
- Releases, versioning and the release checklist are in `RELEASING.md`; contribution rules in `CONTRIBUTING.md`. Every change to public API or behaviour goes in `go/CHANGELOG.md` (Go) or `rust/CHANGELOG.md` (Rust) under `Unreleased`.
- Never create or push `go/v*` tags by hand outside the release procedure: a pushed tag is permanent for the Go module proxy.
- Never create or push `rust/v*` tags by hand either, and never run `cargo publish` (nor `cargo yank` or `cargo owner`): the crates are published to crates.io only by the release workflow (`.github/workflows/release-rust.yml`), and a published version can never be deleted or replaced. `cargo publish --dry-run` and `cargo package` publish nothing.
- Rust code rules: no dependencies in the library (the standard library only; the derive crate may use `syn`, `quote` and `proc-macro2`), no dev-dependencies; `#![deny(unsafe_code)]` at each crate root, and `unsafe` only by the maintainers' decision, in a small named module, after safe alternatives were tried and an interleaved benchmark on a parity workload showed a gain of at least 10% (with `SAFETY:` comments, and Miri in CI); every public item documented; every `.rs` file starts with `// SPDX-License-Identifier: Apache-2.0` and a blank line, every `Cargo.toml` with `# SPDX-License-Identifier: Apache-2.0` (`go test ./internal/licensecheck` checks both, and that each published crate carries copies of the root `LICENSE` and `NOTICE`).
- Rust builds and the test suite are heavy on a small machine: run one at a time, with `nice -n 10`, and do not edit Rust sources while a parity run is in progress (one of its checks builds from the live tree).
