---
hide:
  - navigation
  - toc
---

<div class="hn-hero" markdown>

<h1 class="hn-hero__title"><svg class="hn-wordmark" viewBox="0 0 360 56" role="img" aria-label="hollow-native"><g transform="translate(0 4) scale(2)"><rect x="2.25" y="2.25" width="19.5" height="19.5" rx="4.5" fill="none" stroke="currentColor" stroke-width="2.5"/><rect x="7" y="7.25" width="10" height="2.25" rx="1.1" fill="currentColor"/><rect class="hn-wordmark__accent" x="7" y="10.9" width="6" height="2.25" rx="1.1"/><rect x="7" y="14.5" width="8.5" height="2.25" rx="1.1" fill="currentColor"/></g><text x="64" y="41" font-family="Segoe UI, system-ui, Helvetica Neue, Ubuntu, Cantarell, Noto Sans, Arial, sans-serif" font-size="38" letter-spacing="-0.5"><tspan font-weight="700" fill="currentColor">hollow</tspan><tspan font-weight="400" fill="currentColor" opacity="0.55">-</tspan><tspan class="hn-wordmark__accent" font-weight="400">native</tspan></text></svg></h1>

hollow-native is a set of native implementations of Hollow, Netflix's format
and toolset for distributing an in-memory data set from one producer to many
consumers. Each implementation reads and writes the same files as Java Hollow,
so producers and consumers written in different languages share one data set.

[Get started with Go](go/get-started.md){ .md-button .md-button--primary }
[Get started with Rust](rust/get-started.md){ .md-button .md-button--primary }
[What is Hollow?](concepts/index.md){ .md-button }

</div>

## Implementations

<div class="hn-cards" markdown>

<div class="hn-card" markdown>

### Go <span class="hn-status" data-status="alpha">alpha</span>

* Module `github.com/shadow-technologies/hollow-native/go`, Go 1.23 or
  later, no dependencies outside the standard library.
* <span class="hn-status" data-status="parity">parity</span> with Java Hollow
  7.17.0: the parity suite finds no difference.
* At or below Java on every memory, CPU, disk and latency metric the suite
  measures.

[Go documentation](go/index.md)

</div>

<div class="hn-card" markdown>

### Rust <span class="hn-status" data-status="alpha">alpha</span>

* Crate `hollow-native`, not yet released; Rust 1.85 or later, no
  dependencies, no `unsafe` code, `#[derive(Hollow)]` for typed data.
* <span class="hn-status" data-status="parity">parity</span> with Java Hollow
  7.17.0: the parity suite finds no difference.
* At or below Java on every metric of the provisional recorded run.

[Rust documentation](rust/index.md)

</div>

</div>

!!! note "How far to trust it"

    This is new code at version 0. It has not yet run in a production
    service. It was written with AI assistance (Anthropic's Claude), and no
    person has reviewed it line by line. What stands behind it is the parity
    suite described below, which compares each implementation with Java
    Hollow on every change, and code reviews by separate AI agents whose
    findings were fixed with tests. Try it against your own data before you
    depend on it: a consumer running next to a Java one, compared by
    checksum, is a cheap way to do that.

## How compatibility is proven

<div class="hn-steps" markdown>

1. **Same scenarios.** A test suite runs each implementation and Java Hollow
   over the same scenarios: every field type, collections, sharding, data
   model changes, incremental cycles and random data models.
2. **Everything compared.** It checks that each side reads what the other
   writes, record for record at every version; that both publish the same
   blobs; that each continues a delta chain the other started; and that
   indexes, checksums, filters and refresh plans agree.
3. **Differences are a ratchet.** Any difference fails the suite unless it is
   listed with its root cause. For Go, the list is empty.
4. **Performance measured the same way.** Each workload runs in fresh
   processes of both implementations on identical inputs.

</div>

[How compatibility is established](compatibility/index.md) ·
[Status by area](compatibility/status.md) ·
[Measured performance](compatibility/performance.md)

## Where to start

| If you | Start with |
| --- | --- |
| are new to Hollow | [What Hollow is](concepts/index.md), then the other concept pages in order |
| want to see it run | [Install and first run](go/get-started.md) (Go) |
| know Java Hollow | [Migrate from Java](go/from-java.md) and [Deliberate differences](compatibility/differences.md) |
| are deciding whether to rely on it | [Status by area](compatibility/status.md), [Not ported](compatibility/not-ported.md) |
| run it in production | [Run in production](go/production.md) and [Blob store and announcements](concepts/blob-store.md) |
| are documenting a new implementation | [Documentation blueprint](project/blueprint.md) |
