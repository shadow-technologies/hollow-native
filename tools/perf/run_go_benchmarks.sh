#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
OUT_FILE="${1:-$ROOT_DIR/tools/perf/results/go_benchmarks.txt}"
mkdir -p "$(dirname "$OUT_FILE")"

cd "$ROOT_DIR/go"
BENCH_PATTERN="${GO_BENCH_PATTERN:-^Benchmark(BuildPrimaryKeyIndexJMHAligned|LookupPrimaryKeyIndexJMHAligned|BuildHashIndexJMHAligned|LookupHashIndexJMHAligned|RoundTripSnapshotMemoryJMHAligned)$}"
go test ./perf \
  -run '^$' \
  -bench "$BENCH_PATTERN" \
  -benchmem \
  -count "${GO_BENCH_COUNT:-1}" \
  -benchtime "${GO_BENCHTIME:-1s}" \
  > "$OUT_FILE"

echo "Wrote Go benchmarks to $OUT_FILE"
