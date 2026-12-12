<!-- SPDX-License-Identifier: Apache-2.0 -->

# Test data of the parity driver

`scenario.json` and `cycle-1.jsonl` ... `cycle-4.jsonl` are a scenario of
the parity protocol (`parity/README.md`, "produce") as the Go orchestrator
writes it, with each cycle's records in a line-delimited file. They test that
the Rust driver's JSON reader and scenario model read what Go writes
(`src/scenario/tests.rs`).

It is a growing data model (`GenerateEvolving`, `grow = true`) over the
`primitives` model: cycles 1 and 2 have no `bytes y` field, cycle 3 adds it
with a per-cycle `schema`. Edge values are frequent: `NaN`, `Infinity` and
`-Infinity` as strings, `-0.0`, `1e-45`, and `long` values beyond 2^53
(`9223372036854775807`).

The files are generated, not edited. They were made with a throwaway Go
program in a temporary module whose `replace` directive pointed at this
repository's `go/` directory, calling `scenario.Generate*` and `Save` from
`go/parity/scenario`:

```go
m := scenario.Models()["primitives"]
o := scenario.DefaultGenOptions(3)
o.Records, o.Cycles, o.EdgeRate, o.NaN = 12, 4, 0.4, true
s, _ := scenario.GenerateEvolving("generated-primitives", m, o, true)
s.Save(dir) // writes scenario.json and cycle-<version>.jsonl
```

run with `GOFLAGS=-mod=mod GOTOOLCHAIN=local GOPROXY=off`. The same seed and
options give the same files with this repository's generator at the time of
writing; they are a fixed sample, not something tests regenerate.
