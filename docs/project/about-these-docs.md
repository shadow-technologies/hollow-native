# About these docs

This page explains how the site is built, how its code samples are kept
correct, and how it is designed, for anyone who changes it. After it you can
build the site, change a sample without breaking the tests, and use the
site's components consistently. The structure every language section follows
is on the [Documentation blueprint](blueprint.md).
{ .hn-lead }

## Building the site

The site is built with [Zensical](https://zensical.org), pinned in
`docs/requirements.txt`; it needs Python 3.11 or newer. Its configuration
is `mkdocs.yml` at the repository root, which Zensical reads as it is.
Install it in a virtual environment outside the repository, then build from
the repository root:

```bash
python3 -m venv "${TMPDIR:-/tmp}/hollow-docs-venv"
"${TMPDIR:-/tmp}/hollow-docs-venv/bin/pip" install -r docs/requirements.txt
"${TMPDIR:-/tmp}/hollow-docs-venv/bin/zensical" build
```

The site is written to `site/`, and Zensical keeps a build cache in
`.cache/`; git ignores both. Open `site/index.html` in a browser, or run
`zensical serve` for a preview that rebuilds on every change. The build is
strict (`strict: true` in `mkdocs.yml`): a link to a page that does not
exist, a link to a heading that does not exist, or an unused or missing
footnote fails it. The tests of `go/internal/docsite` check what Zensical
does not: that every page is in the navigation in `mkdocs.yml`, that every
reference link is a defined API link, and that every redirect leads to a
page. Continuous integration runs the build and the tests on every change
to the documentation or the code.

## Publishing the site

Pull requests build and package the site for validation. On a push to
`main` that rebuilds the docs, CI uploads that build as the `github-pages`
artifact. Once `all-checks` passes, the `pages` job publishes it to
[GitHub Pages](https://shadow-technologies.github.io/hollow-native/).
Only that job has deployment permissions. The `github-pages` environment
accepts deployments from `main` only.

If a deployment fails, inspect the [CI run](https://github.com/shadow-technologies/hollow-native/actions/workflows/ci.yml)
for the latest change to the site. Re-run the failed job while its artifact
is available (one day), or re-run the full workflow to rebuild it.

## Redirects

Pages that moved when the site was reorganised are listed under the
`redirects` plugin in `mkdocs.yml`, so that their old addresses lead to the
new pages. When you move a page, add its old path there. The plugin is built
into Zensical; there is nothing else to install.

## Why this build tool

The site was built with MkDocs 1.6 and Material for MkDocs until December
2026. Both stopped being developed, so it moved to Zensical, the successor
the Material team builds. These are the facts the decision rested on, as
checked on 9 December 2026:

* **MkDocs 1.x is not maintained.** Its last release is 1.6.1, of 30 August
  2024 ([releases](https://github.com/mkdocs/mkdocs/releases)). MkDocs 2.0,
  published as pre-releases 2.0.dev0 to 2.0.dev6 between 28 August and
  15 September 2026 ([PyPI](https://pypi.org/project/mkdocs/#history)), does
  not support existing themes and plugins
  ([Material blog, 18 February 2026](https://squidfunk.github.io/mkdocs-material/blog/2026/02/18/mkdocs-2.0/));
  Material for MkDocs requires `mkdocs<2`. ProperDocs, a community
  continuation of MkDocs 1.x, has had three releases, the last on 20 March
  2026 ([PyPI](https://pypi.org/project/properdocs/#history)); the
  `mkdocs-redirects` plugin now depends on it.
* **Material for MkDocs is at end of life.** Its team put it in maintenance
  mode in November 2025, with critical fixes only and no new features
  ([blog, 11 November 2025](https://squidfunk.github.io/mkdocs-material/blog/2025/11/11/insiders-now-free-for-everyone/)).
  Critical maintenance was first announced for twelve months, until
  5 November 2026, then extended to **5 May 2027**
  ([Zensical, "What changed on November 5, 2026"](https://zensical.org/upcoming-changes/);
  [Material changelog, 9.8.0 of 24 October 2026](https://github.com/squidfunk/mkdocs-material/blob/master/CHANGELOG)).
  The last release is 9.8.2, of 19 November 2026, a security fix; its
  package is marked "Development Status :: 7 - Inactive"
  ([PyPI](https://pypi.org/project/mkdocs-material/)).
* **Zensical is maintained, and reads this site's configuration.** It is
  built by the Material for MkDocs team, announced on 5 November 2025
  ([blog](https://squidfunk.github.io/mkdocs-material/blog/2025/11/05/zensical/)),
  MIT-licensed ([repository](https://github.com/zensical/zensical)), and
  written in Rust and Python. Version 0.1.0, of 5 November 2026, ended the
  0.0.x alpha series and started what its team calls a dependable release
  line; it stays on 0.x while its module system for extensions takes shape.
  The current version is 0.1.6, of 8 December 2026; releases come about
  weekly (0.1.0 to 0.1.6 in five weeks,
  [releases](https://github.com/zensical/zensical/releases)). It reads an
  existing `mkdocs.yml`, renders the same Python-Markdown and PyMdown
  extensions, and offers a `classic` variant of its theme with the look of
  Material for MkDocs
  ([migration guide](https://zensical.org/docs/compatibility/mkdocs/migration/)).
  Its team funds the work with an optional closed-source editor (Studio) and
  paid support (Spark); the site needs neither.

Every feature this site uses was checked against Zensical's documentation
([source](https://github.com/zensical/docs), as of 2 December 2026) and in
a build of this site:

| Feature this site uses | In Zensical 0.1.6 |
| --- | --- |
| Navigation tabs, sections, section index pages, footer, back-to-top, anchor tracking | Supported; same settings. |
| Light, dark and system palettes with custom colours (`primary: custom`) | Supported; same CSS variables. |
| Custom CSS (`extra_css`) | Works unchanged with the classic variant. |
| Template override (`custom_dir`, the logo partial) | Supported; templates are rendered with MiniJinja, and the override needed no change. |
| Linked content tabs (`content.tabs.link`) | Supported. |
| Admonitions, with this site's own `go`, `rust` and `differs` types | Supported; the types are styled by `hollow-native.css` as before. |
| Code copy button; code annotations | Supported. No page uses annotations yet. |
| Search, with highlighting | Built in, with a new search engine and dialog (opened with Ctrl+K). A `?q=` address no longer opens a search. |
| Redirects from moved pages | Built in since 0.0.58; same `redirect_maps`. |
| Strict validation of links and anchors | Built in (`invalid_links`, `invalid_link_anchors`), with `strict`. A page missing from the navigation is not reported; a test does it instead (see above). |
| `exclude_docs` | Supported. |
| Edit links (`edit_uri`) | Supported; as before, the edit button is not enabled. |
| Markdown extensions: abbr, admonition, attr_list, footnotes, md_in_html, tables, toc, and PyMdown's details, highlight, inlinehilite, superfences, tabbed and snippets (with `auto_append`) | Supported: Zensical uses the same Python-Markdown and PyMdown Extensions packages. |

The options were to move to Zensical, to stay on the pinned MkDocs and
Material versions, or to move to another generator. Zensical won on every
criterion, in this order:

1. **The content stays plain Markdown** in the same dialect, which the tests
   in `go/internal/docsite` parse; not one page changed.
2. **It is maintained**, with frequent releases, by the team that wrote the
   theme this site is built on. Staying would mean building with two
   unmaintained packages, one of them past its end of life in May 2027.
3. **One documented command** builds it (above), from one pinned package
   with no plugins to install.
4. **A second language slots in by adding pages** and a nav entry, as the
   [blueprint](blueprint.md#adding-a-language) describes; nothing in that
   process depends on the tool.
5. **The site's look carries over** through the classic variant: the
   landing page, a Go page, a concept page and a compatibility page were
   compared in a headless browser, in light and dark, before and after the
   move, and differ only in the search box (which now shows its Ctrl+K
   shortcut), the label of the table of contents ("On this page") and the
   footer credit. The text of every page is identical.
6. **Broken links and anchors still fail the build**, and the one check
   Zensical lacks moved to the tests.

Another generator would have meant rewriting the configuration, the theme
and the content syntax (tabs, admonitions, snippets) for no gain on these
criteria. `mkdocs.yml` remains the configuration file; Zensical's own
format, `zensical.toml`, is not required, and moving to it later is a
mechanical change that only the structure test, which reads the navigation
from `mkdocs.yml`, would notice.

What to watch: Zensical is still 0.x, and its team has said its public
interfaces will evolve, with migration paths. Its optional validation checks
for footnotes and reference definitions, which `mkdocs.yml` turns on, are
deprecated in their current form and are to be replaced; if a release
rejects them, remove them from `validation`. Update the pinned version in
`docs/requirements.txt` deliberately, rebuild, and compare the pages.

## Code samples are tested

Every Go block on this site is code that `go test` compiles and runs, and
every Rust block code that `cargo test` compiles and runs. The Go
samples live in the package `go/internal/docsite` (and the first-run program
in `go/internal/docsite/quickstart`), as functions that the package's tests
call; the pages quote them. The package's tests also check the pages
themselves, every Markdown file under `docs/`, and fail when:

* a ` ```go ` block of a page does not appear verbatim (ignoring indentation
  and blank lines) in a Go file of the package;
* a block titled `Output` is not output that a test printed; each such test
  compares what it prints with a file under `testdata/output`;
* a block titled with a schema file name, such as `movie.hollow`, is not part
  of that file;
* `movieapi`, the generated API the samples use, is not what
  `hollow-codegen` generates from `movie.hollow`, or `movie.hollow` is not the
  schema of the `Movie` struct;
* an API link names a package or an exported identifier that does not exist;
* a Go block or an API link appears on a shared page outside a `=== "Go"`
  tab or a `!!! go` box, or a shared page has more tabs for one language than
  for another;
* the Go or Rust section's pages are not exactly those of the
  [blueprint](blueprint.md), in its order in `mkdocs.yml`, each with the links
  the blueprint requires;
* a page is missing from the navigation in `mkdocs.yml`, or a redirect leads
  nowhere;
* the measurements on [Measured performance](../compatibility/performance.md)
  are not what the recorded runs, `docs/compatibility/performance/go.json`
  and `rust.json`, produce (see [Recorded performance](blueprint.md#recorded-performance)).

These tests are part of `go test ./...`. To change a sample, change the code
in `go/internal/docsite`, then copy it into the page. After changing what an
example prints, or adding an API link, regenerate the files the tests compare
with, from the `go` directory:

```bash
go test ./internal/docsite -update
DOCSITE_UPDATE=1 go test ./internal/docsite/quickstart
go generate ./internal/docsite
```

The first command also regenerates the measured-performance tables from the
recorded run.

### Rust samples

The Rust samples live in the unpublished crate `rust/hollow-docsite` of the
Rust workspace: one module per page of the Rust section, compiled for its
tests (`src/walkthrough.rs`, `src/consume.rs`, ...), the movie model
(`src/movie.rs`) and the first-run program (`src/quickstart.rs`, with
`src/bin/quickstart.rs`). Its build script generates `src/movie_api.rs`'s
structs from `movie.hollow` with `codegen`, as a consumer crate does. The
same tests of `go/internal/docsite`, driven by the `languages` list of
`layout_test.go`, check the pages against it:

* a ` ```rust ` block must appear verbatim (ignoring indentation and blank
  lines) in a `.rs` file of the crate;
* a block titled `Output` in the Rust section, or in a Rust tab or box, must
  be part of a file under `rust/hollow-docsite/output`;
* a block titled `movie.hollow` there must be part of the crate's
  `movie.hollow`;
* a Rust API link, whose label is the item's full path
  (`hollow_native::read::ReadState`), must be defined in
  `docs/.includes/api-links.md` with the docs.rs address of the kind of item
  the crate's sources declare (a struct, a trait, a method, a variant), and
  `rust/hollow-docsite/src/api_links.rs` must be what the links generate.

What needs the compiler is checked by Cargo: `cargo test -p hollow-docsite`
compiles every sample, runs the tests that compare what the samples print
with the recorded outputs, and checks that `movie.hollow` is the schema of
`Movie`; the crate compiles only when every item an API link names exists
(the `use` items of `api_links.rs`), and
`RUSTDOCFLAGS="-D warnings" cargo doc -p hollow-docsite --no-deps` fails on
a link to a method or variant that does not exist (the intra-doc links of
the same file). To change a Rust sample, change the code in the crate,
format it with `cargo fmt`, then copy it into the page. After changing what
a sample prints, or adding a Rust API link, regenerate the files the tests
compare with:

```bash
cd rust && DOCSITE_UPDATE=1 cargo test -p hollow-docsite
cd go && go test ./internal/docsite -run TestDocsAPILinks -update
```

Shell commands and their output on the pages were run as shown when the page
was written; they are not re-run automatically.

## API links

!!! go "API links in Go pages"
    A link such as [`read.Engine`][read.Engine] points at the directory of
    the package in the repository. Its target is defined once, in
    `docs/.includes/api-links.md`, which every page includes; the first
    command above regenerates that file from the links the pages use. The
    link text names the identifier; read its documentation with `go doc`,
    from the `go` directory:

    ```bash
    go doc ./read Engine
    ```

!!! rust "API links in Rust pages"
    A link such as [`ReadState`][hollow_native::read::ReadState] points at
    the item's page on docs.rs. You can also build the documentation
    locally from the `rust` directory.

    ```bash
    cargo doc -p hollow-native --features derive --no-deps --open
    ```

On shared pages, API links may appear only inside a box or tab of their
language, like the ones above.

## Conventions

* Each page opens with a lead paragraph, marked `{ .hn-lead }`, that says
  what the reader can do after it.
* A Hollow term is defined on first use and in the
  [Glossary](../reference/glossary.md).
* A Java feature that has no counterpart is named, with a sentence on what to
  use instead; features that do not exist are not documented.
* Facts come from the code, the tests or the parity suite. Measurements state
  the conditions they were taken under.

## Design

The site's look is its own, built on the classic (Material for MkDocs)
variant of Zensical's theme through `mkdocs.yml`, `docs/assets/hollow-native.css` and one template override,
`overrides/partials/logo.html`. It aims at legibility over decoration:
reference documentation that is read for a long time, in light and in dark.

### Palette

An ink teal for structure and links, an ochre accent for interaction and for
"differs from Java" notes. Each pair of text and background colours meets
WCAG AA (4.5:1) or better; the ratios were computed with the WCAG relative
luminance formula.

| Role | Light | Dark | Contrast (light / dark) |
| --- | --- | --- | --- |
| Page background | `#ffffff` | `#111719` | |
| Body text | `#1b2428` | `#dde4e6` | 15.8 / 14.1 |
| Header and footer background (with white / `#e8f0f1` text) | `#13353c` | `#0c2328` | 13.1 / 14.1 |
| Links | `#0a6a6e` | `#6ccfc7` | 6.4 / 9.8 |
| Accent: hover, "differs" notes | `#a24c06` | `#f2a65a` | 5.9 / 8.9 |
| Code background, with code text | `#f2f5f5` | `#192124` | 14.4 / 12.7 |
| Status "parity", text on tint | `#1d6236` on `#e2f1e7` | `#8fd9a8` on `#163222` | 6.3 / 8.4 |
| Status "gap" and "alpha" | `#7a4600` on `#fcefd6` | `#f4c27a` on `#3a2a10` | 6.8 / 8.5 |
| Status "not covered" | `#465257` on `#e9edee` | `#b8c4c8` on `#243034` | 6.8 / 7.6 |
| Status "planned" | `#2d4c7a` on `#e5ecf7` | `#a9c2ee` on `#1c2a44` | 7.3 / 8.0 |

Syntax highlighting uses its own colours on the code background, all at 5.4:1
or more in light mode and 6.2:1 or more in dark mode. The reader's system
preference picks light or dark; the toggle in the header overrides it.

### Typography

The reader's system fonts: Segoe UI, system-ui, Helvetica Neue, Ubuntu,
Cantarell or Noto Sans for text, and ui-monospace, SF Mono, JetBrains Mono,
Cascadia Mono, Menlo or Consolas for code, whichever the system has. No font
is downloaded, and the site loads nothing from another host (`font: false`
in `mkdocs.yml`).

### The mark

The mark is a hollow rounded frame around three bars of different lengths:
records kept as bit-packed fields, each only as wide as it needs. It is drawn
for this project, in `overrides/partials/logo.html` (inline, so that it takes
the header's colour), `docs/assets/mark.svg` and `docs/assets/favicon.svg`.
The wordmark on the home page sets "hollow" in bold and "native" in the link
colour next to it.

### Components

Use these, rather than ad-hoc formatting, for the things the pages repeat.

**Lead paragraph.** The first paragraph of a page, followed by
`{ .hn-lead }` on its own line.

**Status badge.** `<span class="hn-status" data-status="parity">parity</span>`,
with `data-status` one of `parity`, `gap`, `not-covered`, `planned`, `alpha`
or `available`:
<span class="hn-status" data-status="parity">parity</span>
<span class="hn-status" data-status="gap">gap</span>
<span class="hn-status" data-status="not-covered">not covered</span>
<span class="hn-status" data-status="planned">planned</span>
<span class="hn-status" data-status="alpha">alpha</span>

**Differs from Java.** Behaviour that deliberately departs from Java Hollow,
also listed on [Deliberate differences](../compatibility/differences.md):

!!! differs "Differs from Java"
    Written as `!!! differs "Differs from Java"`, with the difference in one
    or two sentences.

**Language box.** On a shared page, where a concept lives in one
implementation; one box per implemented language:

!!! go "In Go"
    Written as `!!! go "In Go"`, linking to the pages of the Go section.

!!! rust "In Rust"
    Written as `!!! rust "In Rust"`, linking to the pages of the Rust section.

**Language tabs.** On a shared page, code in each implemented language, one
`=== "Go"` tab per language; [In-memory layout](../reference/in-memory-layout.md#objects)
has an example. Tabs with the same label are linked across the site, so a
reader who picks a language once sees it everywhere.

**Mapping table.** A table whose first column is the Java name and second
the counterpart, wrapped in `<div class="hn-mapping" markdown>` and
`</div>` with blank lines around the table. The Java column is set back and
the counterpart column highlighted.

**Measured-performance table.** Wrapped in `<div class="hn-perf" markdown>`:
numbers align, and the last column, the ratio to Java, is emphasised.
[Measured performance](../compatibility/performance.md) is the example.
