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
| Rust (planned) | `rust/vX.Y.Z` | a crate on crates.io, published from the tag |

The Go tag carries the `go/` prefix because the module lives in the `go/`
directory: this is how the Go toolchain finds the versions of a module that
is not at the root of its repository. A Go release and a Rust release are
independent, and their version numbers need not match.

Each implementation has its own changelog (`go/CHANGELOG.md`, later
`rust/CHANGELOG.md`) in [Keep a Changelog](https://keepachangelog.com) form.
Changes land under `Unreleased` with the pull request that makes them; a
release turns that section into the released version's.

### Version 0: the API may change

Releases start at `v0.1.0`. While the major version is 0:

* **The API may change in a minor release** (`v0.1.x` to `v0.2.0`): a
  type, function or behaviour may be renamed, removed or changed when the
  change makes the library better. Every such change is listed under
  "Changed" or "Removed" in the changelog, with what to do instead.
* **Patch releases** (`v0.1.0` to `v0.1.1`) **never break the API**: they
  fix bugs and may add API. The release workflow refuses a patch tag whose
  API is incompatible with the previous release (see
  [What the release workflow checks](#what-the-release-workflow-checks)).
* **The data format never changes**: every release reads and writes the
  blobs Java Hollow reads and writes. That is the purpose of the project and
  does not wait for v1.

Pin a version (`go get github.com/shadow-technologies/hollow-native/go@v0.1.0`)
and read the changelog before upgrading across a minor version.

### Version 1 and later

Version 1.0.0 will be released when the API has been used in production and
the maintainers are ready to keep it. From then on:

* a minor or patch release is backward compatible: code that compiles and
  works against `v1.x.y` compiles and works against every later `v1`
  release, under the [Go 1 compatibility](https://go.dev/doc/go1compat)
  conventions (adding a field, a method to a concrete type or a function is
  compatible; changing a signature is not);
* a breaking change needs a new major version, which for Go is a new module
  path (`.../go/v2`), announced in the changelog with a migration guide;
* deprecated API is marked with a `Deprecated:` doc comment for at least one
  minor release before a major version removes it.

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

## Release procedure (Go)

A maintainer with write access to the repository follows these steps. The
Rust procedure will be added with the Rust implementation.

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

## What the release workflow checks

The release workflow (`.github/workflows/release.yml`) runs when a tag
matching `go/v*` is pushed. Started by hand with a tag name, it is a
rehearsal: the same jobs run from the branch it was started on, except the
check that the commit is on the default branch and the last job, so nothing
is published. It needs no secret other than the `GITHUB_TOKEN`
GitHub provides; only its last job has permission to write (to create the
release). Its jobs:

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

The performance comparison is not part of it: shared runners are too noisy
to measure on, so the recorded run from the release machine (step 2 of the
procedure) is the release's performance record, published on the
documentation site.
