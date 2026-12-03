# Renderer scope: status and remaining M3 work (2026-12-03)

Updates the schedule of [2026-12-02/renderer-scope.md](../2026-12-02/renderer-scope.md),
which stays the reference for scope, architecture and structure mapping. The overview
and checker plans of 2026-12-02 are unchanged.

## Status

| Task | State | Where |
| --- | --- | --- |
| r1 HTML parsing and style system | done | main |
| r2 box tree, block and inline layout | done | main |
| r3 text, fonts, images, PDF output | done | main |
| r4 semantic mapping, tag tree, diagnostics | done, in review | PR #8 (`m3-tagging`) |
| r5 tables | done, in review | PR #9 (`m3-tables`, on #8) |
| r6 flex and grid (first slice) | done, in review | PR #10 (`m3-flex`, on #9) |
| r6 floats and positioning (second slice) | not started | next branch |
| r7 paged media and margin boxes | not started | |
| r8 WPT and paged-media harness | not started | |
| r9 verification loop with PAC | not started | |

Branches are stacked: when #8 is squash-merged, rebase `m3-tables` with
`git rebase --onto origin/main m3-tagging m3-tables` and retarget #9 to `main`; then
the same for `m3-flex` on top of `m3-tables`.

## r6, second slice: floats and positioning

Start a new branch from `m3-flex` (or from `main` once #10 is merged).

- Floats (CSS 2.1 9.5): left and right floats placed at the current line, shrink-to-fit
  width, `clear`. Line boxes beside a float get shorter: parley 0.14 breaks lines one
  at a time (`BreakLines::break_next`, `BreakerState::set_line_max_advance` and
  `set_line_x`), and has floated-box support (`YieldData::FloatedBox`) that may fit.
  Float exclusions live in the block formatting context and must be known in flow
  (page) coordinates, so `layout_paragraph` and `layout_lines` change together.
  Floats are monolithic: one that does not fit moves to the next page.
- Positioning: `relative` (offset the fragments after layout, including fragments on
  every page of a split box); `absolute` (out of flow; static position recorded during
  layout, placed in a post-pass against the padding box of the nearest positioned
  ancestor's first fragment, or the first page area); `fixed` (repeated on every page,
  copies tagged as artifacts like repeated table headers); `sticky` as `static`.
  Today these boxes stay in normal flow (and are flex or grid items in containers).
- Painting order: positioned boxes after in-flow content; `z-index` ordering.
- Tagging keeps source order; tests in a new `tests/floats_positioning.rs` and the
  tagging tests; PAC on samples.

## Schedule

```mermaid
gantt
    title Renderer - remaining M3 work
    dateFormat YYYY-MM-DD
    excludes weekends
    section Review
    PRs 8, 9 and 10 merged              :rv, 2026-12-04, 2d
    section M3 Renderer
    Floats and positioning (r6 slice 2) :r6b, 2026-12-04, 5d
    Paged media and margin boxes        :r7, after r6b, 10d
    WPT and paged-media test harness    :r8, after r6b, 10d
    Verification loop with PAC          :r9, after r7 r8, 10d
    Renderer v0.2.0                     :milestone, r10, after r9, 0d
```
