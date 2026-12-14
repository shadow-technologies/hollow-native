# Security policy

## Reporting a vulnerability

Please report vulnerabilities privately, through GitHub's private
vulnerability reporting: on the repository's **Security** tab, choose
**Report a vulnerability**
(<https://github.com/shadow-technologies/hollow-native/security/advisories/new>).
The report is visible only to you and the repository's maintainers.

Do not open a public issue, pull request or discussion about a
vulnerability before it is fixed. If you are not sure whether something is a
security problem, report it privately anyway.

A useful report says which implementation and version (or commit) it
affects, and how to reproduce it: ideally a blob, or a program that writes
one, that triggers the problem. The project has no company behind it and is
maintained by volunteers, so there is no guaranteed response time; the
maintainers will acknowledge the report, keep you informed in the advisory,
and credit you in it unless you prefer otherwise. A fix is released as a
patch version of every affected supported release line, and the advisory is
published with it.

## Supported versions

Security fixes go into the latest minor release of each implementation (for
Go, the latest `go/v0.Y.Z` while the major version is 0). Older minor
versions are not patched; upgrade to the latest. [RELEASING.md](RELEASING.md) describes the supported Go and Rust
toolchains. For a vulnerability in the toolchain itself, upgrade to a
patched release of Go or Rust.

## Scope

Hollow consumers read blobs (snapshots, deltas, reverse deltas, headers)
and announcements that come from a blob store, and in many deployments that
store is shared or reachable by more than one party. So the implementations
treat their input as untrusted. In scope, among others:

- **A malformed, truncated or malicious blob must produce an error, not a
  panic**, a hang, or a wrong state presented as valid, in the read engine,
  the consumer, and the tools that load blobs (`hollow-query`,
  `hollow-checksum`, `hollow-diff`, `hollow-history`).
- **A malformed blob must not make an implementation use unbounded memory or
  time**: sizes, counts and lengths read from a blob must be checked against
  what the rest of the blob can hold before memory is allocated for them.
- A delta that does not apply to the state it is applied to (from another
  state, or with mismatched tags) must be refused.
- Schemas and schema text parsed from untrusted input (`schema.Parse`,
  `schema.ParseAll`, the binary schema encoding) follow the same rules.
- Generated code (`hollow-codegen`) must not let a schema inject code: names
  from a schema become sanitized identifiers or quoted strings, and a name
  that could end a comment is refused.
- Panics, data races or memory corruption reachable through the public API
  with valid input.

Out of scope:

- Denial of service by a blob that is valid but large: a consumer holds the
  whole data set in memory by design, and sizing it is the operator's job.
- The security of the blob store, of the announcement mechanism, and of the
  network between them and the consumers; a producer or consumer trusts the
  `Publisher`, `Announcer`, `BlobRetriever` and `AnnouncementWatcher` it is
  given. Use a store with access control, and check integrity there if the
  store is not trusted.
- The Java reference implementation in `third_party/hollow-java`: report
  issues in it to [Netflix Hollow](https://github.com/Netflix/hollow).
- The parity suite, the fixture tools and the documentation site, which are
  development tools and are not shipped to users.
