# Documentation blueprint

This page is the template every language section of this site follows. It
lists the pages of a section, what each must cover and which shared pages it
must link to, and how code samples are kept honest. Whoever documents an
implementation fills in the same pages; the Go and Rust sections follow it
exactly, and a test checks that they do.
{ .hn-lead }

## The structure of the site

The site has two kinds of page.

**Shared pages** are written once and serve every implementation:

| Section | Directory | Holds |
| --- | --- | --- |
| Concepts | `docs/concepts/` | What Hollow is and the ideas every implementation shares, in the order a newcomer needs them. |
| Compatibility | `docs/compatibility/` | How compatibility with Java Hollow is established, its status by area for each implementation, measured performance, deliberate differences, and what is not ported. |
| Reference | `docs/reference/` | The glossary, the schema language, the blob format and the in-memory layout. |
| Project | `docs/project/` | This blueprint, how the site is built and designed, and acknowledgements. |

A shared page contains no language-specific API. Where one implementation's
code helps, it goes in a language tab (`=== "Go"`), one per implemented
language, or in a language box (`!!! go "In Go"`) that points to the
language section. Each concept page ends with such a box for every
implemented language.

**Language sections** (`docs/go/`, `docs/rust/`) hold everything that is
specific to one implementation, organised by what the reader is doing. Every
section has the same pages, with the same file names and in the same order,
so that a reader who knows one section finds their way in another, and a
concept page can link to the same page in each language.

Why this shape: a reader picks a language once, in the top navigation, and
then stays in that section for every task, leaving it only to read a concept
or a compatibility status, which do not depend on the language. Concepts are
written without API so that the Rust section can reuse them unchanged, and
the compatibility pages are shared because the parity suite that establishes
compatibility is itself language-neutral.

## The pages of a language section

Each page opens with a lead paragraph (`{ .hn-lead }`) that says what the
reader can do after it. "Native values" below means the language's own types
(Go structs, Rust structs); "the generated API" means the typed API the
implementation generates from a data model.

<!-- blueprint:pages -->

| File | Title | Must cover | Must link to |
| --- | --- | --- | --- |
| `index.md` | Overview | Status of the implementation (maturity, what is covered, parity), requirements and dependencies, a map of its packages or modules with their Java counterparts, and the pages of the section. | [What Hollow is](../concepts/index.md), [Status by area](../compatibility/status.md) |
| `get-started.md` | Install and first run | Adding the library to a project; running a producer and a consumer in one program, with the output; what the blob store holds afterwards; how to swap the local storage for real infrastructure. | [States, snapshots and deltas](../concepts/states-and-deltas.md), [Blob store and announcements](../concepts/blob-store.md) |
| `walkthrough.md` | Walkthrough | The life of a data set step by step with the movie model: declare it, publish a snapshot, generate an API, consume, publish and follow a delta, incremental production, an index, references between types, restoring a producer at startup. | [Producers and consumers](../concepts/producers-and-consumers.md), [States, snapshots and deltas](../concepts/states-and-deltas.md) |
| `model-data.md` | Model your data | Declaring a data model with native types and with schema text; the full mapping from native types to Hollow field types; every declaration option (keys, inlining, type names, hash keys, sets, shards, leaving fields out); values that are refused; circular references; which changes to native types are compatible. | [Data model and schemas](../concepts/data-model.md), [Schema language](../reference/schema-language.md), [Evolving a data model](../concepts/evolution.md) |
| `produce.md` | Produce | Creating and configuring a producer, every option mapped to Java's builder; cycles; snapshots between deltas; listeners and metrics; restoring at startup; rolling back; the incremental producer; compaction. | [Producers and consumers](../concepts/producers-and-consumers.md), [Records, ordinals and deduplication](../concepts/records-and-ordinals.md) |
| `add-records.md` | Add records | Adding native values; adding from several threads or tasks; other input formats such as JSON; memoizing; flat records for the incremental producer; the low-level write API for models known only at run time. | [Data model and schemas](../concepts/data-model.md), [Records, ordinals and deduplication](../concepts/records-and-ordinals.md) |
| `consume.md` | Consume | Creating and configuring a consumer, every option mapped to Java's builder; refreshing; refresh listeners and metrics; double snapshot settings; consistent reads; version holds; filters. | [Producers and consumers](../concepts/producers-and-consumers.md), [Filtering](../concepts/filtering.md), [Memory, sharding and double snapshots](../concepts/memory-and-sharding.md) |
| `read-data.md` | Read data | Generating the typed API and what it contains; its naming conventions; record handles and how long they stay valid; the type API; the generic API for code without generated types. | [Data model and schemas](../concepts/data-model.md), [Records, ordinals and deduplication](../concepts/records-and-ordinals.md) |
| `index-and-query.md` | Index and query | Typed indexes that follow a consumer; unique and compound keys; hash indexes and selecting another type; hash key lookups in sets and maps; scans; the generic indexes; nulls and mismatched keys. | [Indexes and queries](../concepts/indexes.md) |
| `validate.md` | Validate | Writing a validator; registering validators; the shipped validators; reading the results of a failed cycle; listening to other stages; skipping validation; the integrity check. | [Validation](../concepts/validation.md) |
| `production.md` | Run in production | Adapters for the four infrastructure roles over a real store; a local blob store; pinning; namespaces; metrics and alerts; how failures surface; capacity settings (sharding, double snapshots, compaction, compression); cleaning the blob store. | [Blob store and announcements](../concepts/blob-store.md), [Memory, sharding and double snapshots](../concepts/memory-and-sharding.md) |
| `testing.md` | Test | Building a state from native values in a unit test; a real producer and consumer in a test; replaying a published delta chain; the public fake data set. | [States, snapshots and deltas](../concepts/states-and-deltas.md) |
| `tools.md` | Tools | Printing records; comparing states; following references; checksums; memory use; every command-line tool with an example run. For each Java tool, the counterpart or what to use instead. | [Not ported](../compatibility/not-ported.md), [Indexes and queries](../concepts/indexes.md) |
| `state-engines.md` | Use the state engines | The read and write state engines without a producer or consumer: ordinals, writing and reading a snapshot, a delta and a reverse delta, refusing a delta, generic indexes over an engine, comparing populated ordinals, delta-based input on a write engine. | [Records, ordinals and deduplication](../concepts/records-and-ordinals.md), [States, snapshots and deltas](../concepts/states-and-deltas.md), [Blob format](../reference/blob-format.md) |
| `from-java.md` | Migrate from Java | The general rules of the translation from Java's API, and mapping tables, Java to this language, for producing, the object mapper and annotations, validation, consuming, the generated API, indexes and tools. | [How compatibility is established](../compatibility/index.md), [Deliberate differences](../compatibility/differences.md), [Not ported](../compatibility/not-ported.md) |
| `api-reference.md` | API reference | How to read the API documentation; every package or module with its role; the Hollow terms of the glossary with the type that represents each. | [Glossary](../reference/glossary.md) |

<!-- /blueprint:pages -->

A planned language has a single `index.md` in its section, saying what is
planned and pointing to the shared pages, until its pages are written.

## Writing a section

* Write for an engineer who will run the library in a service and may not
  know Hollow. Define each Hollow term on first use, linking to the concept
  page or the [Glossary](../reference/glossary.md); do not re-explain a
  concept the concept pages explain, link to it.
* Use the movie and actor data model of the shared pages, with the same
  records, so that examples can be compared across languages.
* Map every option and type to its Java counterpart where there is one, in
  tables styled as mappings (`<div class="hn-mapping" markdown>`).
* Mark behaviour that deliberately departs from Java with a
  `!!! differs "Differs from Java"` box, and add it to
  [Deliberate differences](../compatibility/differences.md).
* When a Java feature has no counterpart, say so in a sentence, with what to
  use instead, and list it on [Not ported](../compatibility/not-ported.md).
  Do not document features that do not exist.
* State only what the code and the parity suite support. Numbers come from a
  recorded run, with the conditions of the run: measured performance is
  generated from the run each implementation records in
  `docs/compatibility/performance/`, never typed in (see
  [Recorded performance](#recorded-performance)).

## Keeping code samples honest

Every code sample of a language section is code that the language's test
runner compiles and runs, and the site's own tests check the pages against
it. For Go, the package `go/internal/docsite` holds the samples, and its tests
fail when:

* a ` ```go ` block of any page under `docs/` does not appear verbatim
  (ignoring indentation and blank lines) in a Go file of the package;
* a block titled `Output` is not output that a test printed;
* a block titled with a schema file name, such as `movie.hollow`, is not part
  of that file;
* the generated API the samples use is not what the generator produces;
* an API link names a package or an exported identifier that does not exist;
* a Go block or an API link appears on a shared page outside a Go tab or a
  Go box, or the number of tabs differs between languages on a shared page;
* the Go section's pages differ from the table above, miss a link the table
  requires, or are listed in the navigation in another order.

A new language needs the same: a package or crate of samples that its test
runner builds and runs, a check that every code block of its fence language
appears verbatim in it, recorded outputs, and an entry in the `languages` list
of `go/internal/docsite/layout_test.go`, which then applies the structure
checks above to its section and requires its tabs next to Go's. Rust's are
the crate `rust/hollow-docsite`, whose tests check its recorded outputs and
that `movie.hollow` is the schema of its `Movie`, and whose build script
generates its structs from that file. [About these docs](about-these-docs.md#code-samples-are-tested)
describes both workflows.

## Adding a language

1. Create `docs/<language>/` with the pages of the table, in order, and list
   them in the navigation in `mkdocs.yml` under the language's tab.
2. Add the language's admonition type next to `go` in
   `docs/assets/hollow-native.css`, and to the `languages` list of the
   structure test.
3. On every concept page, add an "In <language>" box next to the "In Go"
   one; on every shared page with language tabs, add a tab.
4. Add the implementation's column or section to the
   [compatibility pages](../compatibility/index.md), from its parity suite
   results, and record its performance run as below.
5. Update the landing page's list of implementations.

## Recorded performance

[Measured performance](../compatibility/performance.md) shows, for each
implementation, the run its parity suite last recorded:
`docs/compatibility/performance/<language>.json` (Go's is `go.json`), written
by the performance comparison with `-parity.perf.record`. The page's tables
and the sentences that state the conditions of the run (date, commit,
machine, data set, tool versions) are generated from that file between the
markers `<!-- perf:<language>:begin -->` and `<!-- perf:<language>:end -->`,
and the tests of `go/internal/docsite` fail when they differ from it.

The recorded run is refreshed **at each release, on the release machine**,
after the release commit and with nothing else running; the commands are in
the [parity suite's README](https://github.com/shadow-technologies/hollow-native/blob/main/parity/README.md#recorded-runs)
and on [Measured performance](../compatibility/performance.md#recording-a-run).
Between releases a run is recorded only when a change is meant to move the
numbers. A new language records its own file and adds an entry to
`perfImpls` in `go/internal/docsite/performance_test.go` and its markers to
the page.
