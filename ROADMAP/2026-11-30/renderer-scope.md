# Renderer scope for v0.2.0: HTML to PDF/UA-1 (2026-11-30)

The renderer converts an HTML document with CSS into a tagged PDF that conforms to
**PDF/UA-1**. Accessibility is built in: the semantics of the HTML become the PDF
structure tree, and inputs that cannot produce a conformant PDF are reported.

**Acceptance criterion:** every HTML fixture renders to a PDF with zero PDF/UA failures
in PAC and in our checker, and matches its visual reference.

## Schedule

M0 spike and milestone M3 from the [overview](overview.md). M3 is anchored on the
checker release (2027-03-11).

```mermaid
gantt
    title Renderer - M0 spike and M3
    dateFormat YYYY-MM-DD
    excludes weekends
    section M0 Spike
    Renderer engine spike                :r0, 2026-12-15, 10d
    Renderer engine ADR                  :milestone, r1, after r0, 0d
    section M3 Renderer
    Semantic mapping and tag tree        :r2, 2027-03-11, 10d
    Page model and pagination            :r3, after r2, 15d
    Text, fonts, images, links           :r4, after r2, 15d
    Lists, tables, artifacts             :r5, after r3, 15d
    Verification loop with PAC           :r6, after r4 r5, 10d
    Renderer v0.2.0                      :milestone, r7, after r6, 0d
```

## Input and output

- **Input**: one HTML5 document; CSS from `<style>` and local stylesheets; local images
  (PNG, JPEG, SVG) and fonts (`@font-face`). No network access and no JavaScript.
- **Output**: PDF 1.7 conforming to PDF/UA-1 (tagged, fonts embedded with Unicode
  mappings, XMP metadata with the PDF/UA identifier).

The exact HTML and CSS subset depends on the target use case (open question in the
overview): documents authored for print need strong paged media support; arbitrary web
pages need broad CSS coverage.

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

## Render-time accessibility diagnostics

Reported with the checker's rule IDs; errors stop the render unless configured otherwise:

- Missing `<title>` or `lang` (error).
- `<img>` without `alt` (error).
- Skipped heading levels (error, Matterhorn checkpoint 14).
- Data tables without header cells (warning).
- Text in fonts without Unicode mapping (error; prevented by construction).

## Engine options (M0 spike)

| Option | Description |
| --- | --- |
| A. Blitz components | `blitz-dom` (html5ever + stylo + taffy + parley) for style and layout; own pagination, tagging and `krilla` output |
| B. Existing engine | Build on or contribute to `fulgur` (Blitz-based, MIT OR Apache-2.0), which claims tagged PDF / PDF/UA-1 output |
| C. Own engine | `html5ever` + `cssparser` / `selectors` + own block/inline layout with fragmentation + `parley` + `krilla`, for a defined subset |

Evaluation criteria:

1. PAC results on an accessibility fixture set (headings, lists, tables, figures, links,
   multi-page flow).
2. Control over the structure tree and reading order.
3. Pagination quality: page breaks, fragmentation of blocks and tables, `@page` size and
   margins, running headers and footers.
4. CSS coverage for the target use case.
5. Dependency weight, licenses (`stylo` is MPL-2.0) and maturity (all candidates are
   pre-1.0).

The same fixture set is run through other Rust HTML-to-PDF engines (`fulgur`,
`fullbleed`) to benchmark their PAC results.

## Verification

- Each fixture: HTML → PDF → our checker (zero failures) → PAC via `tools/pac-runner`
  (zero PDF/UA failures).
- Visual regression: generated PDFs are rasterized with `hayro` and compared with
  reference images.
