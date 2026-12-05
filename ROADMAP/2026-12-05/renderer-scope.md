# Renderer scope: status, release and remaining M3 work (2026-12-05)

Updates the schedule of [2026-12-03/renderer-scope.md](../2026-12-03/renderer-scope.md).
[2026-12-02/renderer-scope.md](../2026-12-02/renderer-scope.md) stays the reference for
scope, architecture and structure mapping; the overview and checker plans of 2026-12-02 are
unchanged.

## Status

| Task | State | Where |
| --- | --- | --- |
| r1 HTML parsing and style system | done | main |
| r2 box tree, block and inline layout | done | main |
| r3 text, fonts, images, PDF output | done | main |
| r4 semantic mapping, tag tree, diagnostics | done | main (#8) |
| r5 tables | done | main (#11; #9 closed in its favour) |
| r6 flex and grid (first slice) | done | main (#10) |
| r6 floats and positioning (second slice) | done; tagging tests added after merge | main (#12), branch `claude/affectionate-cray-8rrh4u` |
| Release workflow, version 0.1.0 | done, not yet run | branch `claude/affectionate-cray-8rrh4u` |
| r7 paged media: margin boxes | first slice done | branch `claude/affectionate-cray-8rrh4u` |
| r7 paged media: named pages, running elements, `string-set`, `target-counter` | not started | |
| r8 WPT and paged-media harness | not started | |
| r9 verification loop with PAC | not started (needs the owner's Windows machine) | |

## Release v0.1.0

`.github/workflows/release.yml` is run by hand from the Actions tab, on `main`. It reads the
workspace version from `Cargo.toml` (now `0.1.0`), refuses a version that is already tagged,
builds the CLI for Linux (static musl, x86_64 and aarch64), macOS (x86_64 and arm64) and
Windows, smoke-tests each binary, and publishes `v<version>` with `.tar.gz`/`.zip` archives
and `.sha256` sums. Static musl linking was verified locally. The first release covers the
checker (parity with PAC on four corpora) and the renderer as it is on `main` then.

Consumers: templaitor validates PDFs with `a11y-pdf check` (its `a11y-pdf` validator) and
will download the release binary in its Docker image once v0.1.0 is published.

## r7, first slice: margin boxes (done)

- The sixteen margin boxes of CSS Paged Media 3, section 5, generated after pagination
  (`layout/margin.rs`): declarations cascaded per page from the matching `@page` rules
  (`:first`, `:left`, `:right`, `:blank`, specificity, `!important`), defaults of 5.3.1
  (`text-align`, `vertical-align`), the root element's style as the page context.
- `content`: strings, `counter(page)` and `counter(pages)` with any counter style; other
  counters read 0; `none`/`normal` generate no box.
- Sizing (5.3.2): corners fill the margin corners; on each edge the start, center and end
  boxes share the space with max-content sizes as flex basis, the center box centered.
  Box margins, borders and padding apply; `vertical-align` places the content.
- Output: painted after the page content as pagination artifacts (`/Pagination`, subtype
  `Header` on the top edge, `Footer` on the bottom edge, with `/Attached`), never tagged.
- Tests: `tests/margin_boxes.rs` (placement, alignment, distribution, cascade, counters)
  and `tests/tagging.rs` (artifacts on every page, not in the structure tree, zero checker
  failures). This is what templaitor's print CSS uses (`@top-center`, `@bottom-center`).

## r7, second slice: the rest of paged media

- Named pages (`page` property, `@page name`), with page breaks between page names.
- Running elements (`position: running(name)`, `content: element(name)`) — the element is
  removed from the flow and repeated in margin boxes as artifacts; its first occurrence
  stays tagged where it is in the source.
- `string-set` and `content: string(name)`.
- `target-counter()` / `target-text()` for tables of contents (needs a second layout pass).
- `counter-reset: page` / `counter-increment: page` on elements and `@page` rules.

## Schedule

```mermaid
gantt
    title Renderer - remaining M3 work
    dateFormat YYYY-MM-DD
    excludes weekends
    section Release
    Run the release workflow (v0.1.0)   :rel, 2026-12-07, 1d
    section M3 Renderer
    Margin boxes (r7 slice 1)           :done, r7a, 2026-12-05, 1d
    Named pages, running elements (r7 slice 2) :r7b, 2026-12-07, 8d
    WPT and paged-media test harness    :r8, 2026-12-07, 10d
    Verification loop with PAC          :r9, after r7b r8, 10d
    Renderer v0.2.0                     :milestone, r10, after r9, 0d
```
