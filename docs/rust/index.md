# Hollow for Rust

A Rust implementation of Hollow is planned and not yet started. This page
says what is planned and what is already in place for it. After it you know
what you can use today and where a Rust implementation will plug in.
{ .hn-lead }

## Status

| | |
| --- | --- |
| Crate | not yet published |
| Maturity | <span class="hn-status" data-status="planned">planned</span> |
| Compatibility with Java Hollow | not measured |

## What is in place

* **The concepts.** Everything under [Concepts](../concepts/index.md), the
  [Reference](../reference/glossary.md) pages and the
  [compatibility method](../compatibility/index.md) apply to every
  implementation, Rust included.
* **The parity suite.** The suite is language-neutral: a Rust implementation
  joins it by shipping a driver program that speaks the suite's protocol, and
  is then compared with Java exactly as Go is
  ([How compatibility is established](../compatibility/index.md#what-the-suite-runs)).
* **The documentation template.** The Rust section of this site will have the
  same pages as the [Go section](../go/index.md), listed on the
  [Documentation blueprint](../project/blueprint.md), with code samples
  tested the same way.

## Using Hollow from Rust today

Until the Rust implementation exists, a Rust service cannot read Hollow data
natively. The data a Go or Java producer publishes is the same either way, so
nothing needs to change on the producer side when a Rust consumer becomes
available.
