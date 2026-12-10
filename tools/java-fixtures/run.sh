#!/usr/bin/env bash
# Runs one fixture program (com.shadow.hollow.fixtures.<Class>) against the
# Hollow Java reference. Hollow itself comes prebuilt from the parity driver
# jar, so only the small fixture class is compiled per invocation.
set -euo pipefail

if [[ $# -lt 1 ]]; then
  echo "usage: $0 <FixtureClass> [args...]" >&2
  exit 2
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SRC="$ROOT/tools/java-fixtures/src/main/java"
CLASS="$1"
shift

JAR="$("$ROOT/parity/java/build.sh")"
CLASSES="$(mktemp -d)"
trap 'rm -rf "$CLASSES"' EXIT

javac -nowarn -cp "$JAR" -sourcepath "$SRC" -d "$CLASSES" "$SRC/com/shadow/hollow/fixtures/$CLASS.java"
java -cp "$JAR:$CLASSES" "com.shadow.hollow.fixtures.$CLASS" "$@"
