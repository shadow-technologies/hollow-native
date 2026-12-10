## What and why

<!-- What this pull request changes, and why. Link the issue it addresses. -->

## How it was tested

<!-- The tests added or changed. For a change on a hot path (reading records,
applying deltas, adding records, index lookups), before and after benchmark
numbers compared with benchstat. -->

## Checklist

- [ ] `go build ./...`, `go vet ./...` and `gofmt -l .` (prints nothing), from `go/`
- [ ] `go test ./...` with a JDK on `PATH` and `HOLLOW_PARITY_REQUIRE_JAVA=1`
- [ ] The parity suite in strict mode and the self-check, if the change touches what Hollow reads, writes or does: `go test ./parity -run TestParity -parity.strict -count=1` and `-parity.impl=java`
- [ ] `parity/known-gaps/` only shrinks (no entry added without agreement; entries that now pass deleted)
- [ ] Public API or behaviour changes are in the package documentation, the pages under `docs/` that describe them, and `go/CHANGELOG.md` under `Unreleased`
- [ ] New source files start with the SPDX license line

By submitting this pull request, I agree that my contribution is licensed under the Apache License, Version 2.0, as described in CONTRIBUTING.md.
