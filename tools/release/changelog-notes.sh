#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Prints the body of one version's section of an implementation's changelog
# (everything between its "## [X.Y.Z] - date" heading and the next "## "
# heading or the link references), for the release notes. The tag names the
# implementation and the version: go/vX.Y.Z reads go/CHANGELOG.md,
# rust/vX.Y.Z reads rust/CHANGELOG.md. Prints nothing when there is no such
# section.
#
# Usage: tools/release/changelog-notes.sh go/vX.Y.Z|rust/vX.Y.Z
set -euo pipefail

if [[ $# -ne 1 || ! "$1" =~ ^(go|rust)/v([^/]+)$ ]]; then
  echo "usage: $0 go/vX.Y.Z|rust/vX.Y.Z" >&2
  exit 2
fi
impl="${BASH_REMATCH[1]}"
version="${BASH_REMATCH[2]}"
root="$(git rev-parse --show-toplevel)"

awk -v version="$version" '
  BEGIN { prefix = "## [" version "]" }
  /^## / {
    if (in_section) exit
    if (index($0, prefix) == 1) { in_section = 1; next }
  }
  /^\[[^]]+\]: / { if (in_section) exit }
  in_section { lines[++n] = $0 }
  END {
    # Without the blank lines at either end.
    first = 1
    while (first <= n && lines[first] ~ /^[[:space:]]*$/) first++
    last = n
    while (last >= first && lines[last] ~ /^[[:space:]]*$/) last--
    for (i = first; i <= last; i++) print lines[i]
  }
' "$root/$impl/CHANGELOG.md"
