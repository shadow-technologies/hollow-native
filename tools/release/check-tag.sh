#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Checks a Go release tag before anything is built: the tag is go/vX.Y.Z (a
# final semantic version, no pre-release or build suffix), and
# go/CHANGELOG.md has a dated section for exactly that version, with content.
# Prints the version without the prefix (X.Y.Z) on success.
#
# Usage: tools/release/check-tag.sh go/vX.Y.Z
# Run from anywhere inside the repository. See RELEASING.md.
set -euo pipefail

if [[ $# -ne 1 ]]; then
  echo "usage: $0 go/vX.Y.Z" >&2
  exit 2
fi
tag="$1"
root="$(git rev-parse --show-toplevel)"
changelog="$root/go/CHANGELOG.md"

if [[ ! "$tag" =~ ^go/v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]; then
  echo "error: tag $tag is not go/vX.Y.Z (a final semantic version without pre-release or build suffix)" >&2
  exit 1
fi
version="${tag#go/v}"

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
if [[ -z "$("$root/tools/release/changelog-notes.sh" "$version" | tr -d '[:space:]')" ]]; then
  echo "error: the $version section of $changelog is empty" >&2
  exit 1
fi
if ! grep -qE "^\[$escaped\]: " "$changelog"; then
  echo "error: $changelog has no link reference \"[$version]: ...\" at the bottom" >&2
  exit 1
fi

echo "$version"
