#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# The Rust counterpart of check-api.sh: compares the public API of the
# published Rust crates (hollow-native and, once it exists,
# hollow-native-derive) in the working tree with their API at the previous
# release, and fails when the change is not allowed for the new version
# (RELEASING.md, "Versions and tags"):
#
#   * a breaking change needs a new major version, or, while the major
#     version is 0, a new minor version;
#   * additions are allowed in any release, patch releases included.
#
# The previous release is the highest rust/vX.Y.Z tag below the new
# version; with none, there is nothing to compare and the script succeeds.
# BASE_REF overrides it with any git revision, and BASE_VERSION gives that
# revision's version, for trying the script out locally; without
# BASE_VERSION, any breaking change fails.
#
# The comparison is cargo-semver-checks (https://github.com/obi1kenobi/cargo-semver-checks),
# which must be on PATH as a cargo subcommand: the release workflow
# downloads a pinned release and checks its checksum, and locally
#
#   cargo install cargo-semver-checks --locked --version 0.52.0
#
# installs the same version. It builds rustdoc's JSON output of both
# versions with the active toolchain, which must be one the installed
# cargo-semver-checks reads (the release workflow pins the pair).
#
# A crate published at the base and no longer published now is a breaking
# change; a crate that is new since the base has nothing to compare.
#
# Usage: tools/release/check-api-rust.sh X.Y.Z [BASE_REF [BASE_VERSION]]
set -euo pipefail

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
  # The highest final rust/v* tag below the new version.
  base="$(git -C "$root" tag --list 'rust/v*' | sed -n 's|^rust/v||p' | { grep -E "$semver_re" || true; } |
    { cat; echo "$new"; } | sort -t. -k1,1n -k2,2n -k3,3n -u |
    awk -v new="$new" '$0 == new { print prev; exit } { prev = $0 }')"
  if [[ -z "$base" ]]; then
    echo "No earlier rust/v* release: nothing to compare."
    exit 0
  fi
  base_ref="rust/v$base"
fi

if ! cargo semver-checks --version >/dev/null 2>&1; then
  echo "error: cargo-semver-checks is not installed; run: cargo install cargo-semver-checks --locked --version 0.52.0" >&2
  exit 2
fi

# Breaking changes are allowed in a new major version, and in a new minor
# version while the major version is 0; cargo-semver-checks calls such a
# release "major". Otherwise it is checked as "minor": additions allowed,
# nothing breaking.
release_type=minor
breaking_allowed=false
IFS=. read -r new_major new_minor _ <<<"$new"
if [[ -n "$base" ]]; then
  IFS=. read -r base_major base_minor _ <<<"$base"
  if [[ "$new_major" != "$base_major" || ("$new_major" == 0 && "$new_minor" != "$base_minor") ]]; then
    release_type=major
    breaking_allowed=true
  fi
fi

work="$(mktemp -d)"
cleanup() {
  git -C "$root" worktree remove --force "$work/base" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT

git -C "$root" worktree add --detach "$work/base" "$base_ref" >/dev/null

# The published crates of a workspace (publish = false is "publish": []).
published() {
  cargo metadata --no-deps --format-version 1 --manifest-path "$1" |
    jq -r '.packages[] | select(.publish == null or (.publish | length) > 0) | .name' | sort
}
published "$root/rust/Cargo.toml" >"$work/new.crates"
if [[ -f "$work/base/rust/Cargo.toml" ]]; then
  published "$work/base/rust/Cargo.toml" >"$work/base.crates"
else
  : >"$work/base.crates"
fi

status=0
while read -r gone; do
  if [[ "$breaking_allowed" == true ]]; then
    echo "Crate $gone, published at $base_ref, is no longer published (allowed in $new)."
  else
    echo "error: crate $gone, published at $base_ref, is no longer published: a breaking change, not allowed in $new" >&2
    status=1
  fi
done < <(comm -23 "$work/base.crates" "$work/new.crates")
while read -r added; do
  echo "Crate $added is new since $base_ref: nothing to compare."
done < <(comm -13 "$work/base.crates" "$work/new.crates")

packages=()
while read -r crate; do
  packages+=(--package "$crate")
done < <(comm -12 "$work/base.crates" "$work/new.crates")

if [[ ${#packages[@]} -gt 0 ]]; then
  echo "API changes from $base_ref to $new (checked as a $release_type release):"
  if ! cargo semver-checks \
    --manifest-path "$root/rust/Cargo.toml" \
    --baseline-root "$work/base/rust" \
    --release-type "$release_type" \
    "${packages[@]}"; then
    if [[ -n "$base" ]]; then
      echo "error: cargo-semver-checks failed (see its output above): breaking API changes from $base_ref, which $new may not have (release them in a new minor version (v0) or major version (v1 and later), see RELEASING.md), or it could not build the crates" >&2
    else
      echo "error: cargo-semver-checks failed (see its output above): breaking API changes from $base_ref (no BASE_VERSION given to apply the version policy to), or it could not build the crates" >&2
    fi
    status=1
  fi
fi
exit "$status"
