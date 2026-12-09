#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
OUT_DIR="${1:-$ROOT_DIR/tools/perf/results}"
mkdir -p "$OUT_DIR"

GO_OUT="$OUT_DIR/go_benchmarks.txt"
JAVA_JSON_OUT="$OUT_DIR/java_jmh.json"
JAVA_LOG_OUT="$OUT_DIR/java_jmh.log"
TABLE_OUT="$OUT_DIR/java_go_comparison_table.md"
GO_DATASET_MEMORY_OUT="$OUT_DIR/go_dataset_memory.json"
JAVA_DATASET_MEMORY_OUT="$OUT_DIR/java_dataset_memory.json"
JAVA_DATASET_MEMORY_LOG_OUT="$OUT_DIR/java_dataset_memory.log"
MEMORY_TABLE_OUT="$OUT_DIR/java_go_dataset_memory_table.md"
REPORT_OUT="$OUT_DIR/java_go_comparison_report.md"

"$ROOT_DIR/tools/perf/run_go_benchmarks.sh" "$GO_OUT"
"$ROOT_DIR/tools/perf/run_java_benchmarks.sh" "$JAVA_JSON_OUT" "$JAVA_LOG_OUT"
python3 "$ROOT_DIR/tools/perf/compare_java_go.py" --go "$GO_OUT" --java "$JAVA_JSON_OUT" --out "$TABLE_OUT"
"$ROOT_DIR/tools/perf/run_go_dataset_memory.sh" "$GO_DATASET_MEMORY_OUT"
"$ROOT_DIR/tools/perf/run_java_dataset_memory.sh" "$JAVA_DATASET_MEMORY_OUT" "$JAVA_DATASET_MEMORY_LOG_OUT"
python3 "$ROOT_DIR/tools/perf/compare_dataset_memory.py" \
  --go "$GO_DATASET_MEMORY_OUT" \
  --java "$JAVA_DATASET_MEMORY_OUT" \
  --out "$MEMORY_TABLE_OUT"

{
  echo "# Hollow Java vs Go Benchmark Report"
  echo
  echo "- Generated (UTC): $(date -u '+%Y-%m-%d %H:%M:%S')"
  echo "- Host: $(uname -srm)"
  echo "- Go: $(cd "$ROOT_DIR/go" && go version)"
  echo "- Java: $(java -version 2>&1 | head -n 1)"
  echo "- Go benchmark command: \`go test ./perf -run '^$' -bench ... -benchmem -count ${GO_BENCH_COUNT:-1} -benchtime ${GO_BENCHTIME:-1s}\`"
  echo "- Java benchmark command: \`java -jar hollow-perf-*-jmh.jar -bm avgt -tu ns -f ${JAVA_FORKS:-1} -wi ${JAVA_WARMUP_ITERS:-2} -i ${JAVA_MEASURE_ITERS:-3}\`"
  echo "- Comparison note: when available, table values use Go benchmarks suffixed with \`JMHAligned\` to mirror Java dataset shape and lookup semantics."
  echo
  cat "$TABLE_OUT"
  echo
  cat "$MEMORY_TABLE_OUT"
  echo
  echo "## Raw Output Files"
  echo "- Go benchmark output: \`$GO_OUT\`"
  echo "- Java JMH JSON: \`$JAVA_JSON_OUT\`"
  echo "- Java benchmark log: \`$JAVA_LOG_OUT\`"
  echo "- Go dataset memory JSON: \`$GO_DATASET_MEMORY_OUT\`"
  echo "- Java dataset memory JSON: \`$JAVA_DATASET_MEMORY_OUT\`"
  echo "- Java dataset memory log: \`$JAVA_DATASET_MEMORY_LOG_OUT\`"
} > "$REPORT_OUT"

echo "Wrote comparison report to $REPORT_OUT"
