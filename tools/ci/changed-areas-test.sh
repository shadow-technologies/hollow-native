#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Checks tools/ci/changed-areas.sh against the table below: for each change
# (one or more paths), the areas of continuous integration it must run, and
# so the jobs it must not. The table is the specification: a job that a
# change does not need must not run for it.
#
# Usage: tools/ci/changed-areas-test.sh
set -euo pipefail

script="$(cd "$(dirname "$0")" && pwd)/changed-areas.sh"
failures=0

# check PATHS EXPECTED: PATHS are space separated; EXPECTED lists the areas
# that must be true, space separated, in the order code rust docs fixtures
# workflows (or "none").
check() {
  local paths="$1" expected="$2" got
  got="$(tr ' ' '\n' <<<"$paths" | "$script" --files |
    sed -n 's/^\(.*\)=true$/\1/p' | tr '\n' ' ' | sed 's/ $//')"
  [[ -n "$got" ]] || got=none
  if [[ "$got" != "$expected" ]]; then
    echo "FAIL: $paths: runs [$got], want [$expected]" >&2
    failures=$((failures + 1))
  fi
}

# One implementation only.
check "go/read/object.go"                         "code"
check "go/cmd/hollow-codegen/main.go"             "code"
check "go/parity/godriver/dump.go"                "code"
check "go/cmd/hollow-parity/main.go"              "code"
check "parity/known-gaps/go.txt"                  "code"
check "parity/known-gaps/go-perf.txt"             "code"
check "rust/hollow-native/src/read/mod.rs"        "rust"
check "rust/hollow-parity/src/dump.rs"            "rust"
check "rust/Cargo.lock"                           "rust"
check "parity/known-gaps/rust.txt"                "rust"
check "parity/known-gaps/rust-perf.txt"           "rust"

# Shared by both implementations.
check "go/parity/checks.go"                       "code rust"
check "go/parity/scenario/gen.go"                 "code rust"
check "parity/java/src/com/shadow/hollow/parity/Main.java" "code rust"
check "parity/scenarios/edge-dedup.json"          "code rust"
check "LICENSE"                                   "code rust"
check "NOTICE"                                    "code rust"
check "third_party/hollow-java"                   "code rust fixtures"
check ".gitmodules"                               "code rust fixtures"
check "tools/java-fixtures/generate.sh"           "code fixtures"
check "go/testdata/java-fixtures/blobs/delta-1-2.bin" "code fixtures"
check "go/testdata/java-fixtures/hashes.txt"      "code fixtures"

# Documentation, wherever it is.
check "docs/rust/consume.md"                      "docs"
check "docs/compatibility/performance/rust.json"  "docs"
check "README.md"                                 "docs"
check "go/CHANGELOG.md"                           "docs"
check "rust/CHANGELOG.md"                         "docs"
check "rust/hollow-native/README.md"              "docs"
check "parity/README.md"                          "docs"
check "mkdocs.yml"                                "docs"

# Workflows and release scripts.
check ".github/workflows/release.yml"             "workflows"
check ".github/workflows/release-rust.yml"        "workflows"
check ".github/workflows/java-reference.yml"      "workflows"
check "tools/release/check-tag.sh"                "workflows"
check ".github/workflows/ci.yml"                  "code rust docs fixtures workflows"
check "tools/ci/changed-areas.sh"                 "code rust docs fixtures workflows"

# Nothing to run.
check ".gitignore"                                "none"
check ".github/pull_request_template.md"          "none"
check ".github/ISSUE_TEMPLATE/bug_report.yml"     "none"

# Several files: the union.
check "rust/hollow-native/src/lib.rs docs/rust/index.md" "rust docs"
check "go/read/object.go rust/hollow-native/src/lib.rs"   "code rust"
check "parity/known-gaps/go.txt parity/known-gaps/rust.txt" "code rust"

# Exercise the Git path too. The same bytes moving between areas must
# trigger both sets of checks, regardless of Git's rename detection.
repo="$(mktemp -d)"
trap 'rm -rf "$repo"' EXIT
(
  cd "$repo"
  git init -q
  git config diff.renames true
  mkdir go rust
  echo example > go/example.go
  git add go
  before="$(git write-tree)"
  git mv go/example.go rust/example.rs
  after="$(git write-tree)"
  got="$("$script" "$before" "$after")"
  expected="$(printf '%s\n' go/example.go rust/example.rs | "$script" --files)"
  if [[ "$got" != "$expected" ]]; then
    echo "FAIL: a cross-area move produced [$got], want [$expected]" >&2
    exit 1
  fi
  if "$script" "$before" missing-revision >/dev/null 2>&1; then
    echo "FAIL: accepted an invalid diff as a successful comparison" >&2
    exit 1
  fi
)

if ((failures > 0)); then
  echo "$failures case(s) failed" >&2
  exit 1
fi
echo "changed-areas: all cases pass"
