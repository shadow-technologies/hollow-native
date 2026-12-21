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
#   rust      the Rust workspace (rust/), the parity suite (parity/ and its
#             orchestrator go/parity/), the Java reference or the license
#             files changed: the Rust jobs and the Rust parity run run.
#
#             What belongs to one implementation only sets its own area: a
#             change under rust/, or to parity/known-gaps/rust*.txt, does
#             not run the Go jobs; a change under go/ outside the shared
#             orchestrator (which includes the Go driver, go/parity/godriver/
#             and go/cmd/hollow-parity/), or to parity/known-gaps/go*.txt,
#             does not run the Rust jobs.
#   docs      documentation changed (any Markdown file, docs/, mkdocs.yml,
#             overrides/): the site is built and the documentation tests run.
#   fixtures  the Java fixture tools, checked-in fixtures or Java reference
#             changed: regenerate and compare fixtures (code is set too).
#   workflows a workflow file or a release script (tools/release/) changed:
#             the workflow files are linted and the scripts they run are
#             checked with ShellCheck. The release workflows (release.yml,
#             release-rust.yml) and their scripts run only for a tag or a
#             rehearsal: nothing in continuous integration runs them, so a
#             change to them is rehearsed before the next tag
#             (RELEASING.md).
#
# A file that falls in no area (issue and pull request templates,
# .gitignore) needs none of them. A change to
# the CI workflow or to this script needs all of them, and so does a change
# whose base is unknown: when in doubt, everything runs. Markdown files are
# documentation wherever they are (go/README.md, rust/CHANGELOG.md,
# parity/README.md): they set docs only.
#
# Usage: tools/ci/changed-areas.sh BASE [HEAD]
#        tools/ci/changed-areas.sh --files < list-of-paths
# BASE and HEAD are git revisions; HEAD defaults to HEAD. With --files the
# changed files are read from standard input, one path per line, instead of
# from git: tools/ci/changed-areas-test.sh checks the rules that way.
set -euo pipefail

from_stdin=false
if [[ "${1:-}" == --files ]]; then
  from_stdin=true
  shift
fi
base="${1:-}"
head="${2:-HEAD}"

code=false
rust=false
docs=false
fixtures=false
workflows=false

if ! $from_stdin && { [[ -z "$base" || "$base" =~ ^0+$ ]] || ! git cat-file -e "$base^{tree}" 2>/dev/null; }; then
  code=true rust=true docs=true fixtures=true workflows=true
else
  # Finish the comparison before reporting any areas. A failed command in
  # process substitution would otherwise look like an empty diff.
  paths="$(mktemp)"
  trap 'rm -f "$paths"' EXIT
  if $from_stdin; then
    tr '\n' '\0' > "$paths"
  else
    # A move affects both the deleted path and the added path.
    git diff --no-renames --name-only -z "$base" "$head" -- > "$paths"
  fi
  while IFS= read -r -d '' file; do
    case "$file" in
      .github/workflows/ci.yml | tools/ci/*)
        code=true rust=true docs=true fixtures=true workflows=true
        ;;
      .github/workflows/* | tools/release/*)
        workflows=true
        ;;
      # GitHub's own templates: no job checks them, although they are
      # Markdown.
      .github/pull_request_template.md | .github/ISSUE_TEMPLATE/*)
        ;;
      # Before the directories below: go/README.md, go/CHANGELOG.md and
      # rust/CHANGELOG.md are documentation, checked by the documentation
      # tests.
      *.md | docs/* | mkdocs.yml | overrides/*)
        docs=true
        ;;
      # The Java reference: both implementations are compared with it.
      third_party/* | .gitmodules)
        code=true rust=true fixtures=true
        ;;
      # tools/java-fixtures also holds the download script of the public
      # fake-data job, which runs the Go driver.
      tools/java-fixtures/* | go/testdata/java-fixtures/*)
        code=true fixtures=true
        ;;
      # What the parity suite holds for one implementation only: its list
      # of acknowledged gaps, and the Go driver (the Rust driver is under
      # rust/). Before the shared parity directories below.
      parity/known-gaps/go*.txt | go/parity/godriver/* | go/cmd/hollow-parity/*)
        code=true
        ;;
      parity/known-gaps/rust*.txt)
        rust=true
        ;;
      # The rest of the parity suite is shared: its orchestrator lives in
      # the Go module, but it runs the Rust driver too. The license files
      # are copied into both the Go module and the Rust crates.
      parity/* | go/parity/* | LICENSE | NOTICE)
        code=true rust=true
        ;;
      go/*)
        code=true
        ;;
      rust/*)
        rust=true
        ;;
    esac
  done < "$paths"
fi

echo "code=$code"
echo "rust=$rust"
echo "docs=$docs"
echo "fixtures=$fixtures"
echo "workflows=$workflows"
