#!/usr/bin/env bash
# Builds the Java reference parity driver (Hollow core + driver, no external dependencies)
# into parity/build/hollow-parity-java.jar and prints the jar path. The build is skipped when
# the driver sources and the Hollow submodule commit are unchanged.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
HOLLOW_SRC="$ROOT/third_party/hollow-java/hollow/src/main/java"
DRIVER_SRC="$ROOT/parity/java/src"
BUILD="$ROOT/parity/build"
JAR="$BUILD/hollow-parity-java.jar"
STAMP="$BUILD/hollow-parity-java.stamp"

if [[ ! -d "$HOLLOW_SRC" ]]; then
  echo "Hollow Java submodule is not initialized (run: git submodule update --init --recursive)" >&2
  exit 1
fi

fingerprint="$(
  {
    git -C "$ROOT/third_party/hollow-java" rev-parse HEAD
    javac -version 2>&1
    find "$DRIVER_SRC" -name '*.java' -print0 | sort -z | xargs -0 sha256sum
  } | sha256sum | cut -d' ' -f1
)"

if [[ -f "$JAR" && -f "$STAMP" && "$(cat "$STAMP")" == "$fingerprint" ]]; then
  echo "$JAR"
  exit 0
fi

CLASSES="$(mktemp -d)"
trap 'rm -rf "$CLASSES"' EXIT
mkdir -p "$BUILD"
find "$HOLLOW_SRC" "$DRIVER_SRC" -name '*.java' > "$CLASSES/sources.txt"
# Hollow's own sources emit unavoidable sun.misc.Unsafe warnings; only show output on failure.
if ! javac -nowarn -Xlint:none -encoding UTF-8 -d "$CLASSES/out" @"$CLASSES/sources.txt" > "$CLASSES/javac.log" 2>&1; then
  cat "$CLASSES/javac.log" >&2
  exit 1
fi
jar --create --file "$JAR.tmp" --main-class com.shadow.hollow.parity.Main -C "$CLASSES/out" . >&2
mv "$JAR.tmp" "$JAR"
echo "$fingerprint" > "$STAMP"
echo "$JAR"
