# Renderer scope: HTML to PDF/UA-1 (2026-12-02)

The renderer converts HTML documents with CSS into tagged PDFs that conform to
**PDF/UA-1**. Accessibility is built in: the semantics of the HTML become the PDF
structure tree, and inputs that cannot produce a conformant PDF are reported.

**Target (owner decision): full HTML/CSS support**, both for documents authored for print
(reports, invoices, books) and for arbitrary web pages. This is a browser-grade goal, so
it is reached incrementally: v0.2.0 ships the engine, paged media and a published
coverage baseline, and coverage then grows release after release.

**Engine (owner decision, 2026-11-30): an own engine with pagination-native layout**
(option D, the architecture of WeasyPrint), built for WebAssembly from the start.

**v0.2.0 acceptance:** every HTML fixture renders to a PDF with zero PDF/UA failures in
PAC and in our checker and matches its visual reference; the WPT pass rate is published
as the coverage baseline; the renderer builds and runs as WebAssembly.

## Schedule

Milestone M3 from the [overview](overview.md), anchored on the checker release
(2026-12-03, about five weeks earlier than the 2027-01-12 of the previous plan). Coverage
growth continues after v0.2.0.

```mermaid
gantt
    title Renderer - M3 (own engine)
    dateFormat YYYY-MM-DD
    excludes weekends
    section Decision
    Renderer engine ADR (option D)       :milestone, r0, 2026-11-30, 0d
    section M3 Renderer
    HTML parsing and style system        :r1, 2026-12-03, 20d
    Box tree, block and inline layout    :r2, after r1, 25d
    Text shaping, fonts, images, links   :r3, after r1, 15d
    Semantic mapping and tag tree        :r4, after r2, 10d
    Tables, lists, artifacts             :r5, after r2, 20d
    Flex and grid via taffy              :r6, after r2, 10d
    Paged media and margin boxes         :r7, after r2, 15d
    WPT and paged-media test harness     :r8, after r3, 10d
    Verification loop with PAC           :r9, after r4 r5 r6 r7 r8, 10d
    Renderer v0.2.0                      :milestone, r10, after r9, 0d
    section After v0.2.0
    CSS coverage toward full support     :r11, after r10, 60d
```

## Input and output

- **Input**: HTML5 documents with CSS (inline, `<style>`, linked stylesheets), images
  (PNG, JPEG, GIF, WebP, SVG) and web fonts (`@font-face`).
- **Resources**: loaded through a pluggable fetcher provided by the host. Local files by
  default in the CLI; network access is opt-in (`--allow-network`). In WebAssembly the
  page supplies resources and fonts.
- **JavaScript**: not executed (owner decision). HTML is rendered as delivered, parsed
  with scripting disabled: `<script>` is ignored and `<noscript>` content is rendered.
  Pages whose content is built by scripts must be pre-rendered by the user.
- **Output**: PDF 1.7 conforming to PDF/UA-1: tagged, fonts embedded with Unicode
  mappings, XMP metadata with the PDF/UA identifier, document outline (required by
  `krilla`'s PDF/UA-1 validator).

## Engine architecture

```mermaid
flowchart LR
    html[HTML] --> parse[html5ever: DOM]
    css[CSS] --> cssp[cssparser: rules]
    parse --> cascade[Own cascade: selectors matching, computed values]
    cssp --> cascade
    cascade --> boxes[Box tree]
    boxes --> layout[Pagination-native layout]
    taffy[taffy: flex and grid] --> layout
    text[parley: shaping, line breaking] --> layout
    layout --> pages[Page fragments]
    boxes --> tags[Structure tree from HTML semantics]
    pages --> pdf[krilla: tagged PDF/UA-1]
    tags --> pdf
```

| Stage | Implementation |
| --- | --- |
| HTML parsing | `html5ever` with scripting disabled, into an own arena DOM |
| CSS parsing | `cssparser` (tokenizer and rule parsing); `@page`, margin boxes and other paged-media at-rules handled natively; `lightningcss` evaluated for typed property values |
| Selector matching | `selectors` (Servo's selector engine) over the own DOM |
| Cascade and computed values | Own: origins, specificity, inheritance, `var()`, `calc()`, user-agent stylesheet for print |
| Box tree | Own: block, inline, table, list-item, flex, grid, replaced elements, anonymous boxes, generated content (`::before`, `::after`, `::marker`, counters) |
| Layout | Own and **pagination-native**: each layout function receives the space left on the current page and returns the fragment that fits plus a resume point for the next page (break properties, orphans and widows, repeated table headers). Flex and grid items use `taffy`'s algorithms through its low-level API; containers fragment between lines and rows |
| Text | `parley` (shaping via `harfrust`, bidi, line breaking), `fontique` for font matching with host-provided fonts, `hypher` for hyphenation |
| Paged media | `@page` size, margins, named pages, margin boxes, running elements, page counters, `target-counter` |
| Tagging | Structure tree built from HTML semantics (mapping below), artifacts for decoration and pagination |
| PDF | `krilla` with the PDF/UA-1 validator; images via `krilla`, SVG via `krilla-svg` |

Why this engine (rationale of the decision):

- **Pagination is the hardest part of HTML-to-PDF.** Screen engines (Blitz, `taffy`) lay
  out on an unbounded canvas; fragmentation has to be bolted on. WeasyPrint shows that a
  layout designed around pages handles paged media better than browsers do.
- **Full control of boxes, therefore of the structure tree and reading order.**
- **Small WebAssembly build.** The renderer engine spike measured a minimal Blitz module at
  6.6 MiB (2.1 MiB gzipped), mostly `stylo`; this engine avoids `stylo` and Blitz.
- Cost: the most code to write. Coverage grows with our own work, prioritized by WPT
  results and real documents.

Rejected alternatives (details in `RECORD/2026-11-30.renderer-engine-spike.completed.md`):
Blitz with a paged-media layer on top, building on `fulgur`, and Chromium as a production
backend (kept only as a visual reference in tests).

How WeasyPrint is built (reference): HTML parsed with `html5lib` (now `tinyhtml5`); CSS
parsed and matched with its own `tinycss2` and `cssselect2`; own cascade and layout engine
in Python; text shaping with Pango / HarfBuzz; PDF written with its own `pydyf`, fonts
subset with `fontTools`. It supports a large CSS subset (not browser parity) with strong
paged media, and has generated PDF/UA-1 since version 57, without guaranteeing validity.

Benchmark: the accessibility fixture set is also rendered with `fulgur`, `fullbleed` and
WeasyPrint, and their PAC results are compared with ours.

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
  WPT tests that depend on JavaScript are excluded from the count.
- WebAssembly: CI builds the renderer for `wasm32-unknown-unknown`, tracks the module size,
  and renders a fixture in Node.
