# Releasing

This document is the release policy of hollow-native and the procedure a
maintainer follows to publish a release. It applies to every implementation
in the repository; where the languages differ, it says so.

## Versions and tags

Each implementation is versioned on its own, with
[semantic versions](https://semver.org) and git tags prefixed by its
directory:

| Implementation | Tag | Published as |
| --- | --- | --- |
| Go | `go/vX.Y.Z` | the Go module `github.com/shadow-technologies/hollow-native/go`, served by the Go module proxy from the tag |
| Rust | `rust/vX.Y.Z` | the crates `hollow-native` and `hollow-native-derive` on crates.io, published from the tag by the release workflow |

The Go tag carries the `go/` prefix because the module lives in the `go/`
directory: this is how the Go toolchain finds the versions of a module that
is not at the root of its repository. The Rust tag carries `rust/` to match,
and because one repository cannot have two `vX.Y.Z` tags. A Go release and a
Rust release are independent, and their version numbers need not match.

Each implementation has its own changelog (`go/CHANGELOG.md`,
`rust/CHANGELOG.md`) in [Keep a Changelog](https://keepachangelog.com) form.
Changes land under `Unreleased` with the pull request that makes them; a
release turns that section into the released version's.

### The Rust crates are released as a pair

Two crates are published from each `rust/vX.Y.Z` tag, with the same version
number: `hollow-native`, the library, and `hollow-native-derive`, the
procedural macro behind `#[derive(Hollow)]`, which the library re-exports.
The other crates of the Cargo workspace under `rust/` (the parity driver
`hollow-parity`, and any later one) say `publish = false` and are never
published; the release workflow refuses a tag at which another crate would
be.

- Both crates take their version from the workspace: `version.workspace =
  true` in their manifests, and `version = "X.Y.Z"` under
  `[workspace.package]` in `rust/Cargo.toml`, the one place a release
  changes it.
- `hollow-native` depends on `hollow-native-derive` with an exact
  requirement, `version = "=X.Y.Z"`. The code the derive generates calls the
  library's runtime API, which a minor release may change before v1: the
  generated code and the runtime are released as a pair, and an exact
  requirement keeps Cargo from combining a library with a derive of another
  release. Applications depend on `hollow-native` alone and get the derive
  through it.

### Version 0: the API may change

Releases start at `v0.1.0`. While the major version is 0:

* **The API may change in a minor release** (`v0.1.x` to `v0.2.0`): a
  type, function or behaviour may be renamed, removed or changed when the
  change makes the library better. Every such change is listed under
  "Changed" or "Removed" in the changelog, with what to do instead.
* **Patch releases** (`v0.1.0` to `v0.1.1`) **never break the API**: they
  fix bugs and may add API. The release workflow refuses a patch tag whose
  API is incompatible with the previous release (see
  [What the release workflows check](#what-the-release-workflows-check)).
* **The data format never changes**: every release reads and writes the
  blobs Java Hollow reads and writes. That is the purpose of the project and
  does not wait for v1.

Pin a version (`go get github.com/shadow-technologies/hollow-native/go@v0.1.0`)
and read the changelog before upgrading across a minor version. With Cargo,
the usual requirement `hollow-native = "0.1"` already does this: it takes the
patch releases of 0.1, and not 0.2.

### Version 1 and later

Version 1.0.0 will be released when the API has been used in production and
the maintainers are ready to keep it. From then on:

* a minor or patch release is backward compatible: code that compiles and
  works against `v1.x.y` compiles and works against every later `v1`
  release, under the [Go 1 compatibility](https://go.dev/doc/go1compat)
  conventions for Go (adding a field, a method to a concrete type or a
  function is compatible; changing a signature is not) and Cargo's
  [SemVer compatibility](https://doc.rust-lang.org/cargo/reference/semver.html)
  rules for Rust;
* a breaking change needs a new major version, which for Go is a new module
  path (`.../go/v2`) and for Rust a new major version of both crates
  (`2.0.0`), announced in the changelog with a migration guide;
* deprecated API is marked (a `Deprecated:` doc comment in Go, the
  `#[deprecated]` attribute in Rust) for at least one minor release before a
  major version removes it.

### Breaking changes

A breaking change is any change after which code that compiled against the
previous release no longer compiles, or behaves differently in a way its
documentation did not allow. Before v1 it is allowed in a minor release only,
and it must:

1. be listed in the changelog under "Changed" or "Removed", saying what to
   use instead;
2. update the package documentation and the documentation site in the same
   pull request;
3. keep the parity suite green.

### Retracting a bad release

A published version is never deleted or re-tagged: the Go module proxy and
checksum database keep the first content they saw for a tag, so a moved tag
would break every user who already fetched it. A release with a serious
defect (it corrupts data, it does not build, it was published by mistake) is
retracted instead:

1. Add a `retract` directive to `go/go.mod` with the reason, for example
   `go mod edit -retract=v0.3.1` and a comment
   `retract v0.3.1 // Writes deltas Java cannot apply; use v0.3.2.`
2. Fix the defect, add both to the changelog, and release the next patch
   version, which carries the directive. `go get` and `go list -m -u` then
   steer users away from the retracted version, and pkg.go.dev marks it.

A retraction is a last resort: for an ordinary bug, release a fix.

crates.io keeps every published crate version forever too: a version can
never be deleted, and its number can never be published again with other
content. The Rust counterpart of a retraction is **yanking**:

1. An owner of the crates (see the
   [Rust procedure](#release-procedure-rust)) yanks the version of both
   crates, from their own machine, with a crates.io API token that has the
   `yank` scope:

       cargo yank --version 0.3.1 hollow-native
       cargo yank --version 0.3.1 hollow-native-derive

   (`cargo yank --undo --version 0.3.1 <crate>` takes it back.)
2. Fix the defect, add both to the changelog (the yanked version, with the
   reason), and release the next patch version.

A yanked version is not chosen when Cargo resolves dependencies afresh: a
new project, or `cargo update`, gets another version. It is **not** removed:
a project whose `Cargo.lock` already names it keeps building with it, it can
still be downloaded and depended on with an exact requirement, and docs.rs
keeps its documentation (marked as yanked). Users are not notified, so the
changelog and the GitHub release of the fix say why.

## Compatibility with Java Hollow

"Compatible with Java Hollow" means, for a release, that the release passed
the [parity suite](parity/README.md) in strict mode against the Java Hollow
version pinned in `third_party/hollow-java`. That version, and the commit of
the submodule, are recorded in
[Reference baseline](docs/compatibility/reference-baseline.md); the release
notes name it. Strict mode fails on any difference from Java, including one
listed in `parity/known-gaps/<implementation>.txt`, so a release has no known
gap. Upgrading the reference version is an ordinary change (see the
baseline page) that lands, with its changelog entry, before a release.

The suite checks that the implementation consumes everything Java produces,
produces what Java consumes, and hands a delta chain back and forth with
Java, over generated and hand-written scenarios. It also checks the Java
driver against itself (the self-check), so that a defect in a check cannot
pass silently, and replays Netflix's public fake-data chain through both
implementations. What the suite does not cover is not claimed: see
[Status by area](docs/compatibility/status.md).

## Supported Go versions

The Go module supports every Go release from a minimum to the latest. The
minimum is the oldest Go version the code needs, and the `go` directive in
`go/go.mod` names it: `go 1.23.0`, because the public API uses
range-over-function iterators (`iter.Seq`), which Go 1.23 introduced. The
tests need nothing newer than the library does.

The minimum does not follow the Go team's support window: it is raised only
when the code needs a newer language or standard library feature, and only
in a release that notes it in the changelog under "Changed". (Applications
should still be built with a Go release that receives security fixes.) A
`toolchain` directive is never added: it would force a toolchain download on
users whose Go already satisfies the `go` directive.

Continuous integration tests the minimum, the latest stable release, and at
least one version in between (the previous stable release, `oldstable` in
`actions/setup-go`); `gofmt` and the race detector run on the latest. A
change that needs a newer API than the minimum fails the minimum's job, and
`go vet` with a newer Go reports it too (its `stdversion` check).

One difference between versions is known: with Go 1.23, a `for range` loop
over the generated API's iterators allocates its loop body on the heap,
where Go 1.24 and later allocate nothing; `TestHandlesDoNotAllocate` in
`go/codegen/internal/movieapi` skips with that message on Go 1.23.

The module has no dependencies outside the standard library. Development
tools (`apidiff`, `gorelease`, `benchstat`) are run with `go run
module@version` at a pinned version and are not added to `go.mod`. They may
need a newer Go than the minimum (the pinned versions need Go 1.26): with
the default `GOTOOLCHAIN=auto` the `go` command downloads it, and the
release workflow runs them on the latest stable release.

## Supported Rust versions

The Rust crates support every Rust release from a minimum to the latest
stable. The rule is Go's: the minimum is the oldest Rust the code needs, and
`rust-version` under `[workspace.package]` in `rust/Cargo.toml` names it:
`1.85`, because the crates use the 2024 edition, which Rust 1.85
introduced. Cargo refuses to build the crates with an older Rust, with a
message that names the minimum.

The minimum does not follow the Rust project's support window (which
supports the latest stable release only): it is raised only when the code
needs a newer language, standard library or Cargo feature, and only in a
release that notes it in the changelog under "Changed". It is raised without
hesitation when a newer feature gives a measured gain; the changelog entry
gives the number. The repository has no `rust-toolchain.toml`: like Go's
`toolchain` directive, it would make every contributor's Cargo switch
toolchains.

Continuous integration tests the minimum and the latest stable release:
build, tests and doctests on both; on stable, the formatting check
(`cargo fmt --check`), `clippy` and `rustdoc` with warnings denied, and
`cargo package` of the published crates. A change that needs a newer Rust than the
minimum fails the minimum's job. (A lint added to a newer `clippy` can fail
a pull request that changed nothing it lints: fix the code, as for any
other warning.)

`rust/Cargo.lock` is committed, because the workspace builds a binary (the
parity driver), whose builds must be repeatable; continuous integration and
the release workflow build with `--locked`, so a pull request that changes a
dependency updates the lock file too. It means nothing for users of the
crates: Cargo uses the lock file of the project being built only, and
ignores the lock files of its dependencies.

The library depends on nothing outside the standard library but its own
derive crate; the derive crate depends on `syn`, `quote` and `proc-macro2`,
which a procedural macro needs, and on nothing else. Neither has dev-dependencies. Development tools
(`cargo-semver-checks`) are installed binaries at a pinned version, never
dependencies.

## Before making the repository public

- [ ] Review the history reachable from branches, tags and pull requests,
      including commit email addresses. Check issue and review text,
      release assets, Actions artifacts and [workflow logs](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/managing-repository-settings/setting-repository-visibility).
      Resolve any exposure before changing visibility.
- [ ] Check repository access, branch and tag rules, and the runners
      available to pull requests. Use GitHub-hosted runners for public
      contributions. Review workflow changes and the code they run before
      [approving a fork run](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/approve-runs-from-forks).
- [ ] As soon as the repository is public, enable private vulnerability
      reporting and verify the link in [SECURITY.md](SECURITY.md). Check
      fork approval settings, secret scanning and push protection. Confirm
      that branch and tag protections still apply.
- [ ] Verify a public Go install from a clean module without private
      credentials. Complete the [Rust setup](#before-the-first-rust-release-only)
      before pushing a Rust release tag.

## Release procedure (Go)

A maintainer with write access to the repository follows these steps. The
[Rust procedure](#release-procedure-rust) has the same shape and comes after
it.

### Before the first release only

- [ ] The repository is public: the Go module proxy and pkg.go.dev fetch
      public repositories only.
- [ ] Private vulnerability reporting is enabled in the repository's
      security settings, as [SECURITY.md](SECURITY.md) tells reporters to use
      it.
- [ ] The default branch is protected: changes land through pull requests
      whose `all-checks` check passed (the last job of the `ci` workflow,
      which always runs; the other jobs are skipped when what they check did
      not change, so they cannot be required one by one).
- [ ] Tags matching `go/v*` are protected (a tag ruleset), so that only
      maintainers can create them and nobody can move or delete one.

### 1. Choose the version

- [ ] Read `go/CHANGELOG.md` under `Unreleased`. Breaking changes (before
      v1) need a new minor version; new features or API, a minor version;
      only fixes, a patch version.
- [ ] Check the API difference against the previous release, from the
      repository root:

      tools/release/check-api.sh 0.2.0

      It lists the incompatible and compatible changes of the exported API
      since the previous `go/v*` tag (with `apidiff` from `golang.org/x/exp`)
      and fails when the version you chose does not allow them. The release
      workflow runs the same script. It sees the API only: also read the
      changelog for changes of behaviour.
- [ ] Optionally, from `go/`, run `gorelease` for its other checks (module
      path, `go.mod`, a version that already exists):

      go run golang.org/x/exp/cmd/gorelease@v0.0.0-20261206190424-7640f1e0f9bf -version=v0.2.0

      `gorelease` does not report incompatible changes while the previous
      version is v0, which is why the script above is the check that counts.

### 2. Prepare the release pull request

- [ ] Branch from `main` (for example `release/go-v0.2.0`).
- [ ] In `go/CHANGELOG.md`, rename `## [Unreleased]` to
      `## [0.2.0] - YYYY-MM-DD` (today's date, UTC), add a new empty
      `## [Unreleased]` section above it, and update the link references at
      the bottom of the file:

      [Unreleased]: https://github.com/shadow-technologies/hollow-native/compare/go/v0.2.0...HEAD
      [0.2.0]: https://github.com/shadow-technologies/hollow-native/compare/go/v0.1.0...go/v0.2.0

      (for the first release, `[0.1.0]:` links to
      `https://github.com/shadow-technologies/hollow-native/releases/tag/go/v0.1.0`).
      Check the result with `tools/release/check-tag.sh go/v0.2.0`, which
      the release workflow runs first.
- [ ] Check that the release section is complete and written for users:
      every change of the public API or of behaviour, with what to do for
      breaking changes, and the Java Hollow version the release was verified
      against.
- [ ] Check that `docs/compatibility/reference-baseline.md` names the Java
      Hollow version the submodule points to.
- [ ] Add the release to `docs/compatibility/versions.json` (its version,
      the date of the changelog section, and the Java Hollow version it was
      verified against), then regenerate the version compatibility tables
      of the documentation and the README, from `go/`:

      go test ./internal/docsite -run TestDocsVersionMatrix -update

      The same test fails in continuous integration while the changelog has
      a released version the file does not list.
- [ ] If the `go` directive should change (see
      [Supported Go versions](#supported-go-versions)), change it in this pull
      request and note it in the changelog.
- [ ] Refresh the recorded performance data, on the release machine, with
      nothing else running (see "Recorded runs" in
      [parity/README.md](parity/README.md#recorded-runs)). From `go/`:

      go test ./parity -run TestPerformance -parity.perf -parity.perf.records=40000 -parity.perf.runs=3 -parity.perf.iterations=5 -parity.perf.java="-Xmx1500m" -parity.perf.record -count=1 -timeout 15m
      go test ./internal/docsite -run TestDocsPerformancePage -update

      Commit `docs/compatibility/performance/go.json` and
      `docs/compatibility/performance.md` together in the release pull
      request. If a metric is now worse than Java's, stop: that is a
      regression to fix before releasing.
- [ ] Run locally, from `go/`, with a JDK on the path and
      `HOLLOW_PARITY_REQUIRE_JAVA=1` set (so that a missing JDK fails
      instead of skipping):

      gofmt -l .                     # prints nothing
      go vet ./...
      go test ./...
      go test -race ./write/... ./read/... ./producer/... ./consumer/... ./index/... ./api/...
      go test ./parity -run TestParity -parity.strict -parity.random=50 -count=1
      go test ./parity -run TestParity -parity.impl=java -parity.random=20 -count=1

- [ ] If `.github/workflows/release.yml` or a script under `tools/release/`
      changed since the last release, rehearse the release workflow on the
      release branch: it runs every check for the version and publishes
      nothing.

      gh workflow run release.yml --ref release/go-v0.2.0 -f tag=go/v0.2.0

- [ ] Open the pull request; merge it when continuous integration is green
      and it has been reviewed.

### 3. Tag the release

- [ ] Update your clone and tag the merge commit on `main` with an annotated
      tag:

      git fetch origin
      git checkout origin/main
      git tag -a go/v0.2.0 -m "Go v0.2.0"
      git push origin go/v0.2.0

The tag starts the release workflow (`.github/workflows/release.yml`).

### 4. Watch the release workflow

- [ ] The workflow verifies the tag (see below), runs the whole verification,
      and creates the GitHub release with the notes of the changelog section
      and the parity reports attached. If a step fails,
      nothing is published by the workflow; see
      [When the workflow fails](#when-the-workflow-fails).

### 5. After the release

- [ ] Ask the module proxy for the version, so that pkg.go.dev shows it
      without waiting for a user to fetch it:

      GOPROXY=https://proxy.golang.org go list -m github.com/shadow-technologies/hollow-native/go@v0.2.0

- [ ] Check https://pkg.go.dev/github.com/shadow-technologies/hollow-native/go@v0.2.0:
      the license is detected, the README and every package's documentation
      render, and the version is listed.
- [ ] Check that `go get github.com/shadow-technologies/hollow-native/go@v0.2.0`
      works in an empty module.

### When the workflow fails

A pushed tag is never deleted or moved, even when the workflow failed: the
Go module proxy may already have fetched the module at that tag, and it
keeps what it fetched forever. Instead:

- [ ] Fix the cause on `main` through a pull request.
- [ ] If the tagged code itself is defective (a test or parity failure,
      rather than, say, a mistyped changelog date), add a `retract`
      directive for the failed version in that pull request (see
      [Retracting a bad release](#retracting-a-bad-release)).
- [ ] Release the next patch version, with a changelog section that says the
      failed version was not released.

A failure of the workflow's infrastructure (a runner, a download) is not a
defect: re-run the failed jobs from the workflow's page.

## Release procedure (Rust)

A maintainer with write access to the repository, and an owner of both
crates on crates.io, follows these steps. They release both crates together,
with one version, from one `rust/vX.Y.Z` tag. The repository-wide items of
the Go procedure's [first-release list](#before-the-first-release-only)
(a public repository, private vulnerability reporting, a protected default
branch) apply here too.

### Before the first Rust release only

- [ ] Each maintainer who will own the crates has a crates.io account
      (crates.io signs in with GitHub) with a verified email address.
- [ ] Check both crate names again before tagging. If a name has been
      claimed, verify ownership before continuing. The workflow skips
      versions already in the registry during recovery, so a version
      lookup alone cannot establish that the package is ours.
- [ ] Tags matching `rust/v*` are protected (a tag ruleset), as `go/v*`
      tags are, so that only maintainers can create them and nobody can
      move or delete one.
- [ ] The repository has an environment named `crates-io` (Settings,
      Environments), which the workflow's publish job runs in: its
      deployments are limited to tags matching `rust/v*`, and it requires a
      maintainer's review, so that a person approves each upload, which
      cannot be taken back. The first release relies on that pause.
- [ ] Release `rust/v0.1.0` with the steps below, up to the publish job.
      crates.io's Trusted Publishing, which the workflow publishes with, can
      be configured only for a crate that already exists, so the first
      version of each crate is published by hand, while the publish job
      waits for its review:
  1. Wait until every other job of the workflow has passed and the publish
     job waits for review. Do not approve it yet.
  2. Create a crates.io API token (Account Settings, API Tokens) with the
     scope `publish-new`, limited to the crates `hollow-native` and
     `hollow-native-derive`, expiring the next day.
  3. The crate owner runs the following in Bash from a clean clone. Check
     that the printed commit matches the waiting workflow run before
     entering the token. The subshell stops on the first failure and
     discards its token on exit. The library needs the derive crate first.

         (
           set +x
           set -e
           git fetch origin --tags
           git switch --detach rust/v0.1.0
           git rev-parse HEAD
           cd rust
           read -rsp 'crates.io token: ' token
           echo
           test -n "$token"
           CARGO_REGISTRY_TOKEN="$token" cargo publish --locked -p hollow-native-derive
           CARGO_REGISTRY_TOKEN="$token" cargo publish --locked -p hollow-native
         )

  4. Revoke the token on crates.io even if either command failed. If only
     the derive crate was uploaded, resolve the failure and repeat the
     process for the library alone. Confirm both versions are present
     before proceeding.
  5. Configure Trusted Publishing for each crate (the crate's Settings on
     crates.io, Trusted Publishing, add a GitHub publisher): repository
     owner `shadow-technologies`, repository `hollow-native`, workflow
     `release-rust.yml`, environment `crates-io`.
  6. Approve the publish job. It obtains a token through Trusted Publishing,
     finds both versions on crates.io and skips them, and the workflow
     creates the GitHub release.

  If the publish job starts without waiting for review, check the
  environment rules and publication status before proceeding. Fix the
  approval rule and re-run the failed job so it pauses for review.
  A new crate added in a later release needs the same initial setup.
- [ ] Add a second owner to each crate, so that losing one account does not
      orphan them: `cargo owner --add <github-login> hollow-native` (and
      `hollow-native-derive`), which the invitee accepts on crates.io; or a
      GitHub team, `cargo owner --add github:shadow-technologies:<team>`,
      whose members can publish and yank but not change owners.
- [ ] Once the publish job has obtained its token through Trusted
      Publishing (step 6 above), enable "Trusted Publishing only" in each
      crate's settings on crates.io: from then on, no API token can publish
      a version of the crate, only this workflow.

### 1. Choose the version

- [ ] Read `rust/CHANGELOG.md` under `Unreleased`. Breaking changes (before
      v1) need a new minor version; new features or API, a minor version;
      only fixes, a patch version.
- [ ] Check the API difference against the previous release, from the
      repository root:

      cargo install cargo-semver-checks --locked --version 0.52.0
      RUSTUP_TOOLCHAIN=1.100.1 tools/release/check-api-rust.sh 0.2.0

      It compares the public API of the published crates with the previous
      `rust/v*` tag (with `cargo-semver-checks`) and fails when the version
      you chose does not allow the changes: a breaking change in a patch
      release, or, from v1, in a minor release. `cargo-semver-checks` reads
      the documentation output of a Rust release published before it, so
      the release workflow pins the two together and this command uses the
      same Rust. The workflow runs the same script. It sees the API only:
      also read the changelog for changes of behaviour.

### 2. Prepare the release pull request

- [ ] Branch from `main` (for example `release/rust-v0.2.0`).
- [ ] In `rust/CHANGELOG.md`, rename `## [Unreleased]` to
      `## [0.2.0] - YYYY-MM-DD` (today's date, UTC), add a new empty
      `## [Unreleased]` section above it, and update the link references at
      the bottom of the file:

      [Unreleased]: https://github.com/shadow-technologies/hollow-native/compare/rust/v0.2.0...HEAD
      [0.2.0]: https://github.com/shadow-technologies/hollow-native/compare/rust/v0.1.0...rust/v0.2.0

      (the first release adds the link references, and its `[0.1.0]:` links
      to
      `https://github.com/shadow-technologies/hollow-native/releases/tag/rust/v0.1.0`).
- [ ] Set the version: `version = "0.2.0"` under `[workspace.package]` in
      `rust/Cargo.toml`, and the derive's exact requirement in
      `rust/hollow-native/Cargo.toml`
      (`hollow-native-derive = { version = "=0.2.0", path = "../hollow-native-derive" }`).
      Then, from `rust/`, update the lock file's entries for the
      workspace's own crates, and nothing else:

      cargo update --workspace

      Check the result with `tools/release/check-tag.sh rust/v0.2.0`, which
      the release workflow runs first: it checks the changelog, the
      workspace version, the version of each published crate and the exact
      requirement.
- [ ] Check that the release section is complete and written for users:
      every change of the public API or of behaviour, with what to do for
      breaking changes, and the Java Hollow version the release was verified
      against.
- [ ] Check that `rust/hollow-native/README.md`, which crates.io shows as
      the crate's page, describes the release: its status, the minimum Rust,
      and an example that compiles against it.
- [ ] Check that `docs/compatibility/reference-baseline.md` names the Java
      Hollow version the submodule points to.
- [ ] Add the release to `docs/compatibility/versions.json` (implementation
      `rust`, its version, the date of the changelog section, and the Java
      Hollow version it was verified against), then regenerate the version
      compatibility tables of the documentation and the README, from `go/`:

      go test ./internal/docsite -run TestDocsVersionMatrix -update

      The same test fails in continuous integration while
      `rust/CHANGELOG.md` has a released version the file does not list.
- [ ] If the minimum Rust should change (see
      [Supported Rust versions](#supported-rust-versions)), change
      `rust-version` in this pull request and note it in the changelog.
- [ ] Refresh the recorded performance data of the Rust implementation, on
      the release machine, with nothing else running (see "Recorded runs"
      in [parity/README.md](parity/README.md#recorded-runs)). From `rust/`,
      then from `go/`:

      cargo build --release --locked -p hollow-parity
      go test ./parity -run TestPerformance -parity.perf -parity.impl "rust=$PWD/../rust/target/release/hollow-parity" -parity.impl.toolchain "$(rustc --version)" -parity.perf.baseline go -parity.perf.records=40000 -parity.perf.runs=3 -parity.perf.iterations=5 -parity.perf.java="-Xmx1500m" -parity.perf.record -count=1 -timeout 30m
      go test ./internal/docsite -run TestDocsPerformancePage -update

      Commit `docs/compatibility/performance/rust.json` and
      `docs/compatibility/performance.md` together in the release pull
      request. (The first time, add the `rust` entry and the page's
      `perf:rust` markers as "Recorded runs" describes.) If a metric is now
      worse than Java's, stop: that is a regression to fix before releasing.
      The Go baseline in the same run is informational, but a metric worse
      than Go's beyond noise is looked into before releasing too.
- [ ] Run locally, from `rust/`:

      cargo fmt --all --check
      cargo clippy --workspace --all-targets --locked -- -D warnings
      cargo test --workspace --locked
      RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
      cargo +1.85 test --workspace --locked     # the minimum, rust-version
      cargo package --locked -p hollow-native-derive -p hollow-native
      cargo build --release --locked -p hollow-parity

      then from `go/`, with a JDK on the path and
      `HOLLOW_PARITY_REQUIRE_JAVA=1` set (so that a missing JDK fails
      instead of skipping):

      go test ./parity -run TestParity -parity.impl "rust=$PWD/../rust/target/release/hollow-parity" -parity.strict -parity.random=50 -count=1
      go test ./parity -run TestParity -parity.impl=java -parity.random=20 -count=1

- [ ] For the first release, and whenever
      `.github/workflows/release-rust.yml` or a script under `tools/release/`
      changed since the last Rust release, rehearse the release workflow on
      the release branch: it runs every check for the version and publishes
      nothing.

      gh workflow run release-rust.yml --ref release/rust-v0.2.0 -f tag=rust/v0.2.0

- [ ] Open the pull request; merge it when continuous integration is green
      and it has been reviewed.

### 3. Tag the Rust release

- [ ] Update your clone and tag the merge commit on `main` with an annotated
      tag:

      git fetch origin
      git checkout origin/main
      git tag -a rust/v0.2.0 -m "Rust v0.2.0"
      git push origin rust/v0.2.0

The tag starts the Rust release workflow
(`.github/workflows/release-rust.yml`).

### 4. Watch the Rust release workflow

- [ ] The workflow verifies the tag and the crates' versions, runs the whole
      verification, then its publish job waits for a maintainer's review
      (the `crates-io` environment). Approve it once every other job has
      passed: it publishes the crates to crates.io, after which the workflow
      creates the GitHub release with the notes of the changelog section and
      the parity reports attached. If a step fails, see
      [When the Rust workflow fails](#when-the-rust-workflow-fails).

### 5. After the Rust release

- [ ] crates.io shows both crates at the new version, with the README:
      https://crates.io/crates/hollow-native/0.2.0 and
      https://crates.io/crates/hollow-native-derive/0.2.0.
- [ ] docs.rs has built the documentation (it builds new versions within
      minutes; a failure is listed at
      https://docs.rs/crate/hollow-native/0.2.0/builds): every module of
      https://docs.rs/hollow-native/0.2.0 renders, with its examples, and
      the license is shown.
- [ ] `cargo add` works in an empty project:

      cargo new --lib hollow-try && cd hollow-try
      cargo add hollow-native@0.2.0
      cargo build

### When the Rust workflow fails

A pushed tag is never deleted or moved, as for Go, and a version published
to crates.io can never be replaced. What to do depends on how far the
workflow got:

- [ ] **A check failed** (any job before publish): nothing was published.
      Fix the cause on `main` through a pull request, and release the next
      patch version, with a changelog section that says the failed version
      was not released.
- [ ] **The infrastructure failed** (a runner, a download, crates.io
      unavailable): re-run the failed jobs from the workflow's page.
- [ ] **Only part was published**: the derive crate is on crates.io and the
      library is not (the publish job stopped between the two). Re-run the
      failed jobs: the publish job skips every crate whose version
      crates.io already has and publishes the rest, then the GitHub release
      is created. If the library cannot be published from this tag at all
      (it fails crates.io's checks, or does not build against the published
      derive), the derive's version stays on crates.io alone: yank it
      (`cargo yank --version 0.2.0 hollow-native-derive`, see
      [Retracting a bad release](#retracting-a-bad-release)), fix the cause,
      and release the next patch version of both crates, saying in its
      changelog section that the failed version was not released. No user
      can have the orphan with the library, which requires its derive
      exactly.
- [ ] **Both crates were published and the GitHub release failed**: re-run
      the failed job; the publish job skips both crates.
- [ ] **The published code is defective**: yank the version of both crates
      and release a fix (see
      [Retracting a bad release](#retracting-a-bad-release)).

## What the release workflows check

Each implementation has its own release workflow: the Go module's runs when
a tag matching `go/v*` is pushed, the Rust crates' when a tag matching
`rust/v*` is. They are separate files, so that a Go tag can never reach a
job that publishes to crates.io, and so that crates.io's Trusted Publishing,
which trusts one workflow file by name, trusts the Rust one alone. Started
by hand with a tag name, either one is a rehearsal: the same jobs run from
the branch it was started on, except the check that the commit is on the
default branch and the jobs that publish, so nothing is published.

### The Go release workflow

`.github/workflows/release.yml` needs no secret other than the
`GITHUB_TOKEN` GitHub provides; only its last job has permission to write
(to create the release). Its jobs:

1. **tag**: the tag is `go/vX.Y.Z`, a final version without a pre-release
   suffix, `go/CHANGELOG.md` has a dated, non-empty section and a link
   reference for that version (`tools/release/check-tag.sh`), and the
   tagged commit is on the default branch. Every other job waits for it.
2. **verify**, on the minimum Go version (the `go` directive), the previous
   stable release and the latest stable release, with `GOTOOLCHAIN=local`: build, vet, the module's
   copies of LICENSE and NOTICE, every test including the parity suite with
   a JDK required; on the latest, `gofmt` and the race detector over the
   core packages (`write`, `read`, `producer`, `consumer`, `index`, `api`).
3. **parity**: the parity suite in strict mode with 50 random data models,
   and the Java-against-Java self-check with 20; either one being skipped
   fails the job. Their reports are kept for the release.
4. **public-fakedata**: downloads Netflix's public fake-data chain and runs
   `TestApplyPublicS3FakeDataChainRoundTrip` (Go alone) and
   `TestPublicFakeData` (Go against Java); a skip fails the job.
5. **api**: `tools/release/check-api.sh` against the previous `go/v*` tag;
   an incompatible API change fails a patch release (and, from v1, a minor
   release). The first release has nothing to compare and passes.
6. **docs**: the documentation site builds in strict mode.
7. **release**, once all of the above passed: creates the GitHub release
   named `Go vX.Y.Z`, with the changelog section
   (`tools/release/changelog-notes.sh`) as its notes and the parity reports
   attached.

### The Rust release workflow

`.github/workflows/release-rust.yml` needs no secret either: it publishes to
crates.io with [Trusted Publishing](https://crates.io/docs/trusted-publishing),
exchanging the job's GitHub identity for a crates.io token that expires
within the hour. Every job reads only, except two: the publish job may
request that identity (`id-token: write`), and the GitHub release job may
write to the repository. Its jobs:

1. **tag**: the tag is `rust/vX.Y.Z`, a final version without a pre-release
   suffix; `rust/CHANGELOG.md` has a dated, non-empty section and a link
   reference for that version; the workspace version and every published
   crate's version, as `cargo metadata` reports them, are that version; the
   published crates are the ones named in
   [Versions and tags](#the-rust-crates-are-released-as-a-pair), and one that
   depends on another requires it exactly (`=X.Y.Z`)
   (`tools/release/check-tag.sh`); and the tagged commit is on the default
   branch. It lists the published crates in the order they are published.
   Every other job waits for it.
2. **verify**, on the minimum Rust (`rust-version`) and the latest stable
   release, with `--locked`: every published crate's copies of LICENSE and
   NOTICE, the build of every target (examples included) and every test,
   doctests included; on stable, `rustfmt`, and `clippy` and `rustdoc` with
   warnings denied.
3. **parity**: the parity suite with the Rust driver in strict mode with 50
   random data models, and the Java-against-Java self-check with 20; either
   one being skipped fails the job. Their reports are kept for the release.
4. **public-fakedata**: downloads Netflix's public fake-data chain and runs
   `TestPublicFakeData` with the Rust driver (Rust against Java, by digest);
   a skip fails the job.
5. **api**: `tools/release/check-api-rust.sh` against the previous `rust/v*`
   tag, with a `cargo-semver-checks` release binary pinned by version and
   checksum, on the Rust release pinned with it; a breaking change fails a
   patch release (and, from v1, a minor release), and so does a crate that
   is no longer published. The first release has nothing to compare and
   passes.
6. **package**: each published crate's package holds its LICENSE, NOTICE
   and README.md; `cargo package` builds each crate from its packaged
   tarball, alone, as crates.io will hold it; `cargo publish --dry-run`
   runs every check of a publish but the upload.
7. **docs**: the documentation site builds in strict mode.
8. **publish**, for a pushed tag, once all of the above passed, in the
   `crates-io` environment (after a maintainer's review): publishes the
   crates to crates.io, the derive crate before the library, skipping a
   crate whose version crates.io already has, so that a re-run completes a
   partial publish. The action that exchanges the workflow's identity for
   the crates.io token is pinned to a commit, and the crates are uploaded
   without building them again (`--no-verify`): the package job built the
   same packages, and no build script or proc-macro runs while the token is
   in the environment.
9. **github-release**, once the crates are published: creates the GitHub
   release named `Rust vX.Y.Z`, with the changelog section
   (`tools/release/changelog-notes.sh`) as its notes and the parity reports
   attached.

The performance comparison is part of neither workflow: shared runners are
too noisy to measure on, so the recorded run from the release machine (step
2 of each procedure) is the release's performance record, published on the
documentation site.
