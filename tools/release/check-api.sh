#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Compares the exported API of the Go module at the working tree with the
# API at the previous release, and fails when the change is not allowed for
# the new version (RELEASING.md, "Versions and tags"):
#
#   * an incompatible change (something removed or changed) needs a new major
#     version, or, while the major version is 0, a new minor version;
#   * compatible changes (additions) are allowed in any release.
#
# The previous release is the highest go/vX.Y.Z tag below the new version;
# with none, there is nothing to compare and the script succeeds. BASE_REF
# overrides it with any git revision, and BASE_VERSION gives that
# revision's version, for trying the script out locally.
#
# The comparison uses apidiff from golang.org/x/exp at a pinned version, run
# with "go run", so that the module itself stays free of dependencies.
# (gorelease, from the same module, does not check compatibility at all
# while the base version is v0, which is why it is not used here.)
#
# Usage: tools/release/check-api.sh X.Y.Z [BASE_REF [BASE_VERSION]]
set -euo pipefail

APIDIFF="golang.org/x/exp/cmd/apidiff@v0.0.0-20261206190424-7640f1e0f9bf"
MODULE="github.com/shadow-technologies/hollow-native/go"

if [[ $# -lt 1 || $# -gt 3 ]]; then
  echo "usage: $0 X.Y.Z [BASE_REF [BASE_VERSION]]" >&2
  exit 2
fi
new="$1"
root="$(git rev-parse --show-toplevel)"

semver_re='^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$'
if [[ ! "$new" =~ $semver_re ]]; then
  echo "error: $new is not X.Y.Z" >&2
  exit 2
fi

if [[ $# -ge 2 ]]; then
  base_ref="$2"
  base="${3:-}"
  if [[ -n "$base" && ! "$base" =~ $semver_re ]]; then
    echo "error: $base is not X.Y.Z" >&2
    exit 2
  fi
else
  # The highest final go/v* tag below the new version.
  base="$(git -C "$root" tag --list 'go/v*' | sed -n 's|^go/v||p' | { grep -E "$semver_re" || true; } |
    { cat; echo "$new"; } | sort -t. -k1,1n -k2,2n -k3,3n -u |
    awk -v new="$new" '$0 == new { print prev; exit } { prev = $0 }')"
  if [[ -z "$base" ]]; then
    echo "No earlier go/v* release: nothing to compare."
    exit 0
  fi
  base_ref="go/v$base"
fi

work="$(mktemp -d)"
cleanup() {
  git -C "$root" worktree remove --force "$work/base" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT

git -C "$root" worktree add --detach "$work/base" "$base_ref" >/dev/null
(cd "$work/base/go" && go run "$APIDIFF" -m -w "$work/base.export" "$MODULE")
(cd "$root/go" && go run "$APIDIFF" -m -w "$work/new.export" "$MODULE")
(cd "$root/go" && go run "$APIDIFF" -m "$work/base.export" "$work/new.export" 2>/dev/null) >"$work/report.txt"
(cd "$root/go" && go run "$APIDIFF" -m -incompatible "$work/base.export" "$work/new.export" 2>/dev/null) >"$work/incompatible.txt"

echo "API changes from $base_ref to $new:"
if [[ -s "$work/report.txt" ]]; then cat "$work/report.txt"; else echo "(none)"; fi

if [[ ! -s "$work/incompatible.txt" ]]; then
  exit 0
fi

IFS=. read -r new_major new_minor _ <<<"$new"
if [[ -n "$base" ]]; then
  IFS=. read -r base_major base_minor _ <<<"$base"
  if [[ "$new_major" != "$base_major" ]]; then
    exit 0
  fi
  if [[ "$new_major" == 0 && "$new_minor" != "$base_minor" ]]; then
    exit 0
  fi
  echo "error: $new has incompatible API changes from $base_ref; release them in a new minor version (v0) or major version (v1 and later), see RELEASING.md" >&2
  exit 1
fi
echo "error: incompatible API changes from $base_ref (no BASE_VERSION given to apply the version policy to)" >&2
exit 1

# Temporary branch protection check.
