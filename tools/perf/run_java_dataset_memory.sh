#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
OUT_JSON="${1:-$ROOT_DIR/tools/perf/results/java_dataset_memory.json}"
OUT_LOG="${2:-$ROOT_DIR/tools/perf/results/java_dataset_memory.log}"
mkdir -p "$(dirname "$OUT_JSON")"
mkdir -p "$(dirname "$OUT_LOG")"

cd "$ROOT_DIR/third_party/hollow-java"
INIT_SCRIPT="$(mktemp)"
trap 'rm -f "$INIT_SCRIPT"' EXIT
cat > "$INIT_SCRIPT" <<'EOF'
allprojects {
  plugins.withId("java") {
    java {
      toolchain {
        languageVersion = JavaLanguageVersion.of(JavaVersion.current().majorVersion.toInteger())
      }
    }
  }
}
EOF

./gradlew -I "$INIT_SCRIPT" :hollow-perf:jmhJar --no-daemon > "$OUT_LOG" 2>&1

JMH_JAR="$(ls hollow-perf/build/libs/hollow-perf-*-jmh.jar | head -n1)"
COMPILE_DIR="$(mktemp -d)"
trap 'rm -f "$INIT_SCRIPT"; rm -rf "$COMPILE_DIR"' EXIT
javac -cp "$JMH_JAR" -d "$COMPILE_DIR" "$ROOT_DIR/tools/perf/java/DatasetMemoryFootprint.java" >> "$OUT_LOG" 2>&1
java -cp "$COMPILE_DIR:$JMH_JAR" DatasetMemoryFootprint \
  --records "${DATASET_MEMORY_RECORD_COUNT:-1000000}" \
  > "$OUT_JSON" \
  2>> "$OUT_LOG"

echo "Wrote Java dataset memory JSON to $OUT_JSON"
echo "Wrote Java dataset memory log to $OUT_LOG"
