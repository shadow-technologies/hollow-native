#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
JAVA_ROOT="$ROOT/third_party/hollow-java"
OUT="${1:-$ROOT/go/testdata/java-fixtures}"
CLASSES="$(mktemp -d)"
trap 'rm -rf "$CLASSES"' EXIT

if [[ ! -d "$JAVA_ROOT/hollow" ]]; then
  echo "Java Hollow submodule is not initialized at $JAVA_ROOT" >&2
  exit 1
fi

mkdir -p "$CLASSES"

javac \
  -sourcepath "$JAVA_ROOT/hollow/src/main/java:$ROOT/tools/java-fixtures/src/main/java" \
  -d "$CLASSES" \
  "$ROOT/tools/java-fixtures/src/main/java/com/shadow/hollow/fixtures/HollowFixtureGenerator.java"

java -cp "$CLASSES" com.shadow.hollow.fixtures.HollowFixtureGenerator "$OUT"
