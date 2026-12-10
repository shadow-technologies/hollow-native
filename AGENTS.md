# AGENTS.md

## Cursor Cloud specific instructions

### Overview

This is a library monorepo (`hollow-native`) providing native Go and Rust implementations of the Netflix Hollow data format. There are no services to run — this is a pure library/SDK repo.

### Languages and Toolchain

- **Go** module at `go/`: its `go` directive (`go 1.23.0`) is the minimum Go version, the oldest the code needs (range-over-function iterators), and CI tests it, the previous stable release and the latest stable one (policy in `RELEASING.md`, "Supported Go versions"). The `go` at `/usr/local/go/bin/go` (1.23.4) satisfies the directive and is used as is. To test another version, set it explicitly, for example `GOTOOLCHAIN=go1.27.5 go test ./...` (downloaded the first time, which needs network access); `GOTOOLCHAIN=local` keeps 1.23.4
- **Rust** side is planned but not scaffolded yet (no `Cargo.toml`)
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

### Important Notes

- Compatibility with Java Hollow is defined by the parity suite (`parity/README.md`). It needs a JDK and the submodule; without them it skips, unless `HOLLOW_PARITY_REQUIRE_JAVA=1` is set (as CI does), which makes it fail. A check that differs from Java must be fixed or listed with its root cause in `parity/known-gaps/go.txt`, and an entry whose checks all pass must be deleted.
- The performance comparison is opt-in and memory hungry: keep `-parity.perf.records` at or below about 40000 on an 8 GB machine, cap the JVM with `-parity.perf.java "-Xmx1500m"`, and do not run it alongside other tests.
- Go binary path: ensure `/usr/local/go/bin` and `$HOME/go/bin` are in `PATH`.
- The git submodule must be initialized before referencing the Java implementation (`git submodule update --init --recursive`).
- Releases, versioning and the release checklist are in `RELEASING.md`; contribution rules in `CONTRIBUTING.md`. Every change to public API or behaviour goes in `go/CHANGELOG.md` under `Unreleased`.
- Never create or push `go/v*` tags by hand outside the release procedure: a pushed tag is permanent for the Go module proxy.
