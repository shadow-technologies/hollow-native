#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
OUT_FILE="${1:-$ROOT_DIR/tools/perf/results/go_dataset_memory.json}"
mkdir -p "$(dirname "$OUT_FILE")"

cd "$ROOT_DIR/go"
go run ./cmd/hollow-perf-memory \
  --records "${DATASET_MEMORY_RECORD_COUNT:-1000000}" \
  > "$OUT_FILE"

echo "Wrote Go dataset memory output to $OUT_FILE"
