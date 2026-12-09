#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
OUT_JSON="${1:-$ROOT_DIR/tools/perf/results/java_jmh.json}"
OUT_LOG="${2:-$ROOT_DIR/tools/perf/results/java_jmh.log}"
mkdir -p "$(dirname "$OUT_JSON")"
mkdir -p "$(dirname "$OUT_LOG")"

cd "$ROOT_DIR/third_party/hollow-java"
# The upstream Hollow build requests a Java 8 toolchain; on Cursor Cloud images
# we may only have a newer JDK. For benchmark execution we force the local JDK
# toolchain version so the JMH jar can still be built reproducibly.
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

java -jar "$JMH_JAR" \
  -bm avgt \
  -tu ns \
  -f "${JAVA_FORKS:-1}" \
  -wi "${JAVA_WARMUP_ITERS:-2}" \
  -w "${JAVA_WARMUP_TIME:-1s}" \
  -i "${JAVA_MEASURE_ITERS:-3}" \
  -r "${JAVA_MEASURE_TIME:-1s}" \
  -rf json \
  -rff "$OUT_JSON" \
  "com.netflix.hollow.core.index.key.HollowPrimaryKeyIndexBenchmark.*" \
  "com.netflix.hollow.core.index.HollowHashIndexBenchmark.*" \
  "com.netflix.hollow.core.read.ReadWriteStateEngineTest.roundtripMemory" \
  >> "$OUT_LOG" 2>&1

echo "Wrote Java JMH JSON to $OUT_JSON"
echo "Wrote Java benchmark log to $OUT_LOG"
