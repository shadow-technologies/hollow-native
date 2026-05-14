# AGENTS.md

## Cursor Cloud specific instructions

### Overview

This is a library monorepo (`hollow-native`) providing native Go and Rust implementations of the Netflix Hollow data format. There are no services to run — this is a pure library/SDK repo.

### Languages and Toolchain

- **Go** module at `go/` requires Go 1.25.4 (installed at `/usr/local/go/bin/go`)
- **Rust** side is planned but not scaffolded yet (no `Cargo.toml`)
- Reference Java implementation at `third_party/hollow-java` (git submodule)

### Key Commands

| Task | Command | Working Dir |
|------|---------|-------------|
| Build Go | `go build ./...` | `go/` |
| Test Go | `go test ./...` | `go/` |
| Vet Go | `go vet ./...` | `go/` |
| Lint Go | `golangci-lint run ./...` | `go/` |
| Init submodule | `git submodule update --init --recursive` | repo root |

### Important Notes

- The Go module currently has no source files (single-commit scaffold). `go build ./...`, `go test ./...`, and `go vet ./...` will warn "no packages" — this is expected until code is added.
- `golangci-lint` will exit with code 5 ("no go files to analyze") when no `.go` files exist in the module. This is normal for the current scaffold state.
- Go binary path: ensure `/usr/local/go/bin` and `$HOME/go/bin` are in `PATH`.
- The git submodule must be initialized before referencing the Java implementation (`git submodule update --init --recursive`).
