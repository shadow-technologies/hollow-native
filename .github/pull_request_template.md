## What and why

<!-- What this pull request changes, and why. Link the issue it addresses. -->

## How it was tested

<!-- The tests added or changed. For a change on a hot path (reading records,
applying deltas, adding records, index lookups), before and after benchmark
numbers compared with benchstat. -->

## Checklist for the affected implementations

- [ ] `go build ./...`, `go vet ./...` and `gofmt -l .` (prints nothing), from `go/`
- [ ] `go test ./...` with a JDK on `PATH` and `HOLLOW_PARITY_REQUIRE_JAVA=1`
- [ ] From `rust/`, run `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`
- [ ] For changes to Hollow behaviour, run strict parity for each affected driver and the Java self-check following `CONTRIBUTING.md`
- [ ] `parity/known-gaps/` only shrinks (no entry added without agreement; entries that now pass deleted)
- [ ] Public API or behaviour changes are in the package documentation, the pages under `docs/` that describe them, and `go/CHANGELOG.md` or `rust/CHANGELOG.md` under `Unreleased`
- [ ] New source files start with the SPDX license line

By submitting this pull request, I agree that my contribution is licensed under the Apache License, Version 2.0, as described in CONTRIBUTING.md.
