#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Checks a release tag before anything is built, and prints the version
# without the prefix (X.Y.Z) on success. The tag is go/vX.Y.Z or
# rust/vX.Y.Z, a final semantic version (no pre-release or build suffix),
# and the implementation's changelog (go/CHANGELOG.md or rust/CHANGELOG.md)
# has a dated section with content and a link reference for exactly that
# version.
#
# For a Rust tag, the crates must also carry the version, because crates.io
# takes it from the manifests and not from the tag:
#
#   * the workspace version in rust/Cargo.toml ([workspace.package]) is X.Y.Z;
#   * every crate that is published (its manifest does not say
#     publish = false) is X.Y.Z, as cargo metadata reports it, and is one of
#     the crates RELEASING.md names, so that an unpublished crate that lost
#     its publish = false is caught before it reaches crates.io;
#   * a published crate that depends on another one (hollow-native on
#     hollow-native-derive) requires exactly "=X.Y.Z": the two are released
#     as a pair.
#
# The Rust checks need cargo and jq on PATH; the Go checks need neither.
#
# Usage: tools/release/check-tag.sh go/vX.Y.Z|rust/vX.Y.Z
# Run from anywhere inside the repository. See RELEASING.md.
set -euo pipefail

# The crates released from a rust/vX.Y.Z tag (RELEASING.md, "Versions and
# tags"). hollow-native is required; the others are checked when they exist.
RUST_PUBLISHED=(hollow-native hollow-native-derive)

if [[ $# -ne 1 ]]; then
  echo "usage: $0 go/vX.Y.Z|rust/vX.Y.Z" >&2
  exit 2
fi
tag="$1"
root="$(git rev-parse --show-toplevel)"

if [[ ! "$tag" =~ ^(go|rust)/v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]; then
  echo "error: tag $tag is not go/vX.Y.Z or rust/vX.Y.Z (a final semantic version without pre-release or build suffix)" >&2
  exit 1
fi
impl="${BASH_REMATCH[1]}"
version="${tag#"$impl"/v}"
changelog="$root/$impl/CHANGELOG.md"

# The section heading: "## [X.Y.Z] - YYYY-MM-DD".
escaped="${version//./\\.}"
heading="$(grep -E "^## \[$escaped\] - [0-9]{4}-[0-9]{2}-[0-9]{2}\$" "$changelog" || true)"
if [[ -z "$heading" ]]; then
  echo "error: $changelog has no section \"## [$version] - YYYY-MM-DD\"" >&2
  exit 1
fi
if [[ "$(printf '%s\n' "$heading" | wc -l)" -ne 1 ]]; then
  echo "error: $changelog has more than one section for $version" >&2
  exit 1
fi
if [[ -z "$("$root/tools/release/changelog-notes.sh" "$tag" | tr -d '[:space:]')" ]]; then
  echo "error: the $version section of $changelog is empty" >&2
  exit 1
fi
if ! grep -qE "^\[$escaped\]: " "$changelog"; then
  echo "error: $changelog has no link reference \"[$version]: ...\" at the bottom" >&2
  exit 1
fi

if [[ "$impl" == rust ]]; then
  manifest="$root/rust/Cargo.toml"

  # version = "..." in the [workspace.package] section.
  workspace_version="$(awk '
    /^[[:space:]]*\[/ { section = $0; gsub(/[[:space:]]/, "", section); next }
    section == "[workspace.package]" && /^[[:space:]]*version[[:space:]]*=/ {
      sub(/^[^=]*=[[:space:]]*"/, ""); sub(/".*$/, ""); print; exit
    }
  ' "$manifest")"
  if [[ "$workspace_version" != "$version" ]]; then
    echo "error: the workspace version in rust/Cargo.toml is \"$workspace_version\", not $version; set version = \"$version\" under [workspace.package]" >&2
    exit 1
  fi

  # The published crates as Cargo sees them: publish = false is "publish": [].
  metadata="$(cargo metadata --no-deps --format-version 1 --manifest-path "$manifest")"
  published="$(jq -r '.packages[] | select(.publish == null or (.publish | length) > 0) | "\(.name) \(.version)"' <<<"$metadata" | sort)"
  allowed=" ${RUST_PUBLISHED[*]} "
  found_library=false
  while read -r name crate_version; do
    [[ -n "$name" ]] || continue
    if [[ "$allowed" != *" $name "* ]]; then
      echo "error: rust/ has a crate $name that would be published; add publish = false to its manifest, or add it to RELEASING.md and to this script" >&2
      exit 1
    fi
    if [[ "$crate_version" != "$version" ]]; then
      echo "error: crate $name is version $crate_version, not $version; use version.workspace = true" >&2
      exit 1
    fi
    [[ "$name" == hollow-native ]] && found_library=true
  done <<<"$published"
  if [[ "$found_library" != true ]]; then
    echo "error: cargo metadata lists no published crate hollow-native under rust/" >&2
    exit 1
  fi

  # Dependencies between published crates (normal and build ones; a
  # dev-dependency is not part of the published crate) require the exact
  # version being released.
  bad="$(jq -r --arg want "=$version" '
    [.packages[] | select(.publish == null or (.publish | length) > 0)] as $pub
    | ($pub | map(.name)) as $names
    | $pub[] | .name as $from
    | .dependencies[]
    | select(.kind != "dev" and (.name as $n | $names | any(. == $n)) and .req != $want)
    | "\($from) -> \(.name) \(.req)"
  ' <<<"$metadata")"
  if [[ -n "$bad" ]]; then
    echo "error: a published crate depends on another one without the exact requirement \"=$version\":" >&2
    printf '  %s\n' "$bad" >&2
    exit 1
  fi
fi

echo "$version"
