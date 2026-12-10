#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Says which parts of continuous integration a change needs, so that a pull
# request that only edits documentation or project files does not run the
# test suites. Prints one name=true|false line per area, in the form
# $GITHUB_OUTPUT takes:
#
#   code      the Go module, the parity suite, the Java reference or the
#             license files changed: the Go jobs, the parity self-check, the
#             performance comparison and the public fake-data chain run.
#   docs      documentation changed (any Markdown file, docs/, mkdocs.yml,
#             overrides/): the site is built and the documentation tests run.
#   fixtures  the Java fixture tools or the Java reference changed: the
#             generator runs (and code is set too).
#   workflows a workflow file changed: the workflow files are linted.
#
# A file that falls in no area (the release scripts, issue and pull request
# templates, .gitignore) needs none of them. A change to
# the CI workflow or to this script needs all of them, and so does a change
# whose base is unknown: when in doubt, everything runs.
#
# Usage: tools/ci/changed-areas.sh BASE [HEAD]
# BASE and HEAD are git revisions; HEAD defaults to HEAD.
set -euo pipefail

base="${1:-}"
head="${2:-HEAD}"

code=false
docs=false
fixtures=false
workflows=false

if [[ -z "$base" || "$base" =~ ^0+$ ]] || ! git cat-file -e "$base^{commit}" 2>/dev/null; then
  code=true docs=true fixtures=true workflows=true
else
  while IFS= read -r -d '' file; do
    case "$file" in
      .github/workflows/ci.yml | tools/ci/*)
        code=true docs=true fixtures=true workflows=true
        ;;
      .github/workflows/*)
        workflows=true
        ;;
      # Before the directories below: go/README.md and go/CHANGELOG.md are
      # documentation, checked by the documentation tests.
      *.md | docs/* | mkdocs.yml | overrides/*)
        docs=true
        ;;
      # tools/java-fixtures also holds the download script of the public
      # fake-data job.
      third_party/* | .gitmodules | tools/java-fixtures/*)
        code=true fixtures=true
        ;;
      go/* | parity/* | LICENSE | NOTICE)
        code=true
        ;;
    esac
  done < <(git diff --name-only -z "$base" "$head")
fi

echo "code=$code"
echo "docs=$docs"
echo "fixtures=$fixtures"
echo "workflows=$workflows"
