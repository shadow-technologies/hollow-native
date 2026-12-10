#!/usr/bin/env bash
# Regenerates the checked-in Java fixtures under go/testdata/java-fixtures.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
exec "$ROOT/tools/java-fixtures/run.sh" HollowFixtureGenerator "${1:-$ROOT/go/testdata/java-fixtures}"
