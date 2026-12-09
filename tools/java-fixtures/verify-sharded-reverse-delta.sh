#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 3 ]]; then
  echo "usage: $0 <snapshot> <delta> <reverse-delta>" >&2
  exit 2
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
JAVA_ROOT="$ROOT/third_party/hollow-java"
CLASSES="$(mktemp -d)"
trap 'rm -rf "$CLASSES"' EXIT

javac \
  -sourcepath "$JAVA_ROOT/hollow/src/main/java:$ROOT/tools/java-fixtures/src/main/java" \
  -d "$CLASSES" \
  "$ROOT/tools/java-fixtures/src/main/java/com/shadow/hollow/fixtures/VerifyShardedReverseDelta.java"

java -cp "$CLASSES" com.shadow.hollow.fixtures.VerifyShardedReverseDelta "$1" "$2" "$3"
