#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Prints the body of one version's section of go/CHANGELOG.md (everything
# between its "## [X.Y.Z] - date" heading and the next "## " heading or the
# link references), for the release notes. Prints nothing when there is no
# such section.
#
# Usage: tools/release/changelog-notes.sh X.Y.Z
set -euo pipefail

if [[ $# -ne 1 ]]; then
  echo "usage: $0 X.Y.Z" >&2
  exit 2
fi
root="$(git rev-parse --show-toplevel)"

awk -v version="$1" '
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
' "$root/go/CHANGELOG.md"
