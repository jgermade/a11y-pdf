# Renderer scope: paged media done, WPT baseline (2026-12-06)

Updates the schedule of [2026-12-05/renderer-scope.md](../2026-12-05/renderer-scope.md).
[2026-12-02/renderer-scope.md](../2026-12-02/renderer-scope.md) stays the reference for
scope, architecture and structure mapping.

## Status

| Task | State | Where |
| --- | --- | --- |
| r1–r6 parsing, style, boxes, layout, text, PDF, tagging, tables, flex/grid, floats | done | main |
| Releases v0.1.0 and v0.1.1 (WOFF/WOFF2) | done | main |
| r7 paged media: margin boxes, named pages, running elements, `string-set`, `target-*` | done | main |
| r7 paged media: page counter on elements and `@page`, page labels | done | branch `claude/paged-media-wpt-*` |
| r7 paged media: `leader()` | done | same branch |
| r7 paged media: footnotes (`float: footnote`, `::footnote-call`, `::footnote-marker`) | done | same branch |
| r7 paged media: content x per page | done (x only; width see below) | same branch |
| r8 WPT reftest harness and baseline | done | same branch (`tools/wpt-runner`) |
| r9 verification loop with PAC | not started (needs the owner's Windows machine) | |
| r11 fixes driven by the WPT baseline | not started | |

## What r7 and r8 delivered

- Page numbering: `counter-reset`, `counter-increment` and `counter-set` naming `page` in
  `@page` rules (cascaded per page) and on elements (the page where the element starts
  shows the value, as in Prince). `counter(page)`, `target-counter(..., page)` and the PDF
  page labels (`/PageLabels`) follow it.
- `leader(dotted | solid | space | <string>)`: fills the rest of the line with the pattern
  on a grid, so leaders on different lines line up; painted as an artifact, not tagged.
- Footnotes: `float: footnote` moves the element to the bottom of the page area of its
  call; `::footnote-call` (default: the counter as a superscript) stays in the text,
  `::footnote-marker` (default `counter(footnote) ". "`) starts the note. The footnote
  counter belongs to the document; elements can reset it. A line whose notes do not fit
  moves to the next page with them. Notes are tagged `Note` (with an ID) where their call
  is. Inside table cells, inline blocks and flex items the note stays in place.
- Content follows the left margin of each page (mirrored `:left`/`:right` margins).
- `tools/wpt-runner`: renders WPT reftests and their references, rasterizes with hayro,
  compares pixels within each test's fuzzy allowance, and checks the results against
  `expectations.json` (a regression fails CI's `wpt` job).

## WPT baseline (WPT 7901dcf6)

| Suite | Pass | Total | Pass rate |
| --- | ---: | ---: | ---: |
| css/css-break | 70 | 1221 | 5.7% |
| css/css-content | 25 | 66 | 37.9% |
| css/css-page | 80 | 231 | 34.6% |
| total | 175 | 1518 | 11.5% |

Most `css-break` tests fragment multicol, flex, grid or table content, which the renderer
does not fragment yet. Failures seen in `css-page` include `vh` units resolved against the
default page instead of the `@page` size, the page background with forced breaks, and
writing modes.

## Known limits

- `@footnote` (the footnote area's own style) is not supported; deferred footnotes are
  not moved to a later page; the footnote counter cannot be reset per page.
- Pages with another width than the first keep the first page's line width.

## Schedule

```mermaid
gantt
    title Renderer - remaining M3 work
    dateFormat YYYY-MM-DD
    excludes weekends
    section M3 Renderer
    Paged media: counters, leaders, footnotes (r7) :done, r7d, 2026-12-06, 1d
    WPT harness and baseline (r8)        :done, r8, 2026-12-06, 1d
    Fixes from the WPT baseline (r11)    :r11, 2026-12-07, 10d
    Verification loop with PAC (r9)      :r9, 2026-12-07, 10d
    Renderer v0.2.0                      :milestone, r10, after r9 r11, 0d
```
