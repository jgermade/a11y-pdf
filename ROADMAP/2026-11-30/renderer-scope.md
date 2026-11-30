# Renderer scope: HTML to PDF/UA-1 (2026-11-30)

The renderer converts HTML documents with CSS into tagged PDFs that conform to
**PDF/UA-1**. Accessibility is built in: the semantics of the HTML become the PDF
structure tree, and inputs that cannot produce a conformant PDF are reported.

**Target (owner decision): full HTML/CSS support**, both for documents authored for print
(reports, invoices, books) and for arbitrary web pages. This is a browser-grade goal, so
it is reached incrementally: v0.2.0 ships the engine, paged media and a published
coverage baseline, and coverage then grows release after release.

**v0.2.0 acceptance:** every HTML fixture renders to a PDF with zero PDF/UA failures in
PAC and in our checker and matches its visual reference; the WPT pass rate is published
as the coverage baseline.

## Schedule

M0 spike and milestone M3 from the [overview](overview.md). M3 is anchored on the
checker release (2027-03-11). Coverage growth continues after v0.2.0.

```mermaid
gantt
    title Renderer - M0 spike and M3
    dateFormat YYYY-MM-DD
    excludes weekends
    section M0 Spike
    Renderer engine spike                :r0, 2026-12-15, 10d
    Renderer engine ADR                  :milestone, r1, after r0, 0d
    section M3 Renderer
    Engine integration                   :r2, 2027-03-11, 10d
    Semantic mapping and tag tree        :r3, after r2, 10d
    Text, fonts, images, links           :r4, after r2, 15d
    Paged media and fragmentation        :r5, after r2, 25d
    Lists, tables, artifacts             :r6, after r3, 15d
    WPT and paged-media test harness     :r7, after r4, 10d
    Verification loop with PAC           :r8, after r5 r6 r7, 10d
    Renderer v0.2.0                      :milestone, r9, after r8, 0d
    section After v0.2.0
    CSS coverage toward full support     :r10, after r9, 60d
```

## Input and output

- **Input**: HTML5 documents with CSS (inline, `<style>`, linked stylesheets), images
  (PNG, JPEG, GIF, WebP, SVG) and web fonts (`@font-face`).
- **Resources**: loaded through a pluggable fetcher. Local files by default; network
  access is opt-in (`--allow-network`), keeping default runs deterministic.
- **JavaScript**: open question (see below).
- **Output**: PDF 1.7 conforming to PDF/UA-1: tagged, fonts embedded with Unicode
  mappings, XMP metadata with the PDF/UA identifier.

## Engine options (M0 spike)

A home-grown style and layout engine cannot reach full CSS support, so it is no longer an
option.

| Option | Description | Strengths | Weaknesses |
| --- | --- | --- | --- |
| A. Blitz (recommended starting point) | `blitz-dom` = `html5ever` + `stylo` (Firefox's CSS engine) + `taffy` (block, flex, grid) + `parley` (text). Own paged-media layer, tagging and `krilla` output | Pure Rust; browser-grade CSS cascade; full control of the structure tree; WASM possible | Blitz is pre-1.0; layout coverage is behind browsers; no pagination or fragmentation |
| B. `fulgur` | Existing Blitz-based HTML-to-PDF engine (MIT OR Apache-2.0) that claims tagged PDF / PDF/UA-1 output; build on it or contribute | Paged media already started | Young third-party project (created 2026-03); we would depend on its design choices |
| C. Chromium backend | Drive headless Chromium over the DevTools protocol (`chromiumoxide` 0.9.1), export with Chromium's tagged-PDF option, then fix the structure tree and metadata in Rust to reach PDF/UA-1 | Complete CSS and JavaScript support today | Not pure Rust; heavy runtime dependency; no WASM; limited control over tagging; output must be repaired after the fact |

A and C are not exclusive: C can serve as a reference renderer for comparison, or as a
second backend for script-heavy pages, behind the same tagging and verification layer.

Evaluation criteria:

1. PAC results on an accessibility fixture set (headings, lists, tables, figures, links,
   multi-page flow).
2. Control over the structure tree and reading order.
3. CSS coverage: WPT CSS reftest pass rate on a selected set of suites.
4. Paged media: `@page` size and margins, margin boxes, running headers and footers,
   page counters, break properties, fragmentation of blocks, tables, flex and grid.
5. Dependency weight, licenses (`stylo` is MPL-2.0) and maturity.

The same fixture set is run through other Rust HTML-to-PDF engines (`fulgur`,
`fullbleed`) to benchmark their PAC results.

## Paged media layer

Neither Blitz nor `taffy` paginates. With options A or B the renderer needs its own
paged-media layer:

- CSS Paged Media: `@page` rules, page size, margins, margin boxes, named pages.
- Fragmentation: `break-before` / `break-after` / `break-inside`, orphans and widows,
  splitting blocks, tables (repeating headers), flex and grid containers across pages.
- Generated content for paged media: running elements, page counters, cross-references
  (`target-counter`).
- Everything produced for pagination is tagged as a pagination artifact.

## HTML to PDF structure mapping (initial)

| HTML | PDF |
| --- | --- |
| `<title>` | XMP `dc:title`; `DisplayDocTitle` set to true |
| `lang` on `<html>` and elements | Catalog `Lang`; `Lang` on structure elements |
| `<h1>`–`<h6>` | `H1`–`H6` |
| `<p>` | `P` |
| `<ul>`, `<ol>`, `<li>` | `L`, `LI` with `Lbl` (marker) and `LBody` |
| `<table>`, `<caption>`, `<thead>`, `<tbody>`, `<tfoot>`, `<tr>` | `Table`, `Caption`, `THead`, `TBody`, `TFoot`, `TR` |
| `<th scope>`, `<td headers>` | `TH` with `Scope`, `TD` with `Headers` |
| `<img alt="…">`, `<figure>`, `<figcaption>` | `Figure` with `Alt`, `Caption` |
| `<img alt="">` | Artifact |
| `<a href>` | `Link` structure element + link annotation with `Contents` |
| `<blockquote>`, `<q>` | `BlockQuote`, `Quote` |
| `<code>`, `<pre>` | `Code` |
| `<section>`, `<article>`, `<nav>`, `<aside>` | `Sect`, `Art`, `Sect`/`Div` (to be refined) |
| Backgrounds, borders, `<hr>`, generated decoration | Artifacts |
| Running headers and footers, page numbers | Pagination artifacts |

ARIA roles and attributes (`role`, `aria-label`, `aria-hidden`) are mapped in M3.
Arbitrary web pages often lack semantics (for example, `<div>`-only layouts); the
renderer reports them instead of guessing.

## Render-time accessibility diagnostics

Reported with the checker's rule IDs; errors stop the render unless configured otherwise:

- Missing `<title>` or `lang` (error).
- `<img>` without `alt` (error).
- Skipped heading levels (error, Matterhorn checkpoint 14).
- Data tables without header cells (warning).
- Text in fonts without Unicode mapping (error; prevented by construction).

## Verification

- Each fixture: HTML → PDF → our checker (zero failures) → PAC via `tools/pac-runner`
  (zero PDF/UA failures).
- Visual regression: generated PDFs are rasterized with `hayro` and compared with
  reference images.
- Coverage: WPT CSS reftests rendered to PDF, rasterized, and compared with their
  references; pass rates are tracked per suite and published with every release.

## Open question

JavaScript: execute it (realistic only with the Chromium backend), or render HTML as
delivered and accept pre-rendered HTML for script-built pages?
