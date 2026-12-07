# Renderer scope: WPT-driven fixes, status and next steps (2026-12-07)

Updates the schedule of [2026-12-06/renderer-scope.md](../2026-12-06/renderer-scope.md).
[2026-12-02/renderer-scope.md](../2026-12-02/renderer-scope.md) stays the reference for
scope, architecture and structure mapping.

The M3 work record up to here is
[RECORD/2026-12-03.m3-renderer.completed.md](../../RECORD/2026-12-03.m3-renderer.completed.md)
(entries r1–r30). The next session starts a new record and a new branch.

## Status

| Task | State | Where |
| --- | --- | --- |
| r1–r6 parsing, style, boxes, layout, text, PDF, tagging, tables, flex/grid, floats | done | main |
| r7 paged media, r8 WPT harness | done | main |
| r9 renderer corpus for the PAC loop | corpus done; PAC runs need the owner's Windows machine | PR #19 |
| r10–r30 fixes driven by WPT (fragmentation, multicol, grid-lanes, transforms, clipping, inline box model, backgrounds) | done | PR #19 (`claude/affectionate-cray-8rrh4u`) |
| Renderer v0.2.0 | released (`v0.2.0`, d59b699); the Release workflow now chooses the bump (#21) | `main` |

PR #19 was merged to `main` (cec53b3). Version 0.2.0 ships it; the remaining work below
targets the next version.

## WPT (WPT 7901dcf6)

| Suite | 2026-12-06 baseline | Now | Total |
| --- | ---: | ---: | ---: |
| css/css-break | 70 | 737 | 1221 |
| css/css-content | 25 | 53 | 66 |
| css/css-multicol | – | 276 | 469 |
| css/css-page | 80 | 170 | 231 |
| total | 175 | 1236 | 1987 |

Accepted regressions (tests that passed by chance) are listed in the RECORD entries
r15–r18, r24, r25 and r29.

## Remaining failures, by group

Out of scope for now (they need features the renderer does not plan yet):

- Tests that change the DOM from script (about 54 in css-multicol, more in css-break).
- Vertical writing modes.

Candidates for the next session, roughly by expected gain:

1. **css-break/flexbox (93) and css-break/table (59)**: fragmentation details of flex
   lines and table rows/sections not triaged yet.
2. **Abspos with an inline containing block** (about 17 in out-of-flow-in-multicolumn):
   the containing block of a split inline box (first fragment's start, last fragment's
   end, in flow-thread coordinates).
3. **`box-decoration-break: clone` on inline boxes** (12 tests): the inline box model
   (r27) paints the cloned edges but does not reserve their room on each line.
4. **Multicol nested in absolute boxes** and nested multicol details (multicol-nested,
   multicol-rule-nested-balancing).
5. **Overflow clipping in page fragmentation**: the overflow of a clipped box still takes
   later pages (r30 handles columns only).
6. **css-break root leftovers**: block-in-inline (10), floats (8), widows/orphans (6),
   fieldset (5), ruby (4).
7. **grid-lanes**: per-lane `break-before: avoid`, `grid-lanes-pack: dense`,
   `grid-lanes-direction`, row expansion with fragmentation.
8. **`column-height` rows** (multicol 2): the references need a rule we have not pinned
   down yet.

Other renderer work that WPT does not drive:

- Background images on inline boxes, several background layers, `background-clip`,
  radial and repeating gradients.
- Tagging bounding boxes of transformed content.
- PAC verification runs of the r9 corpus.

## Schedule

```mermaid
gantt
    title Renderer - remaining M3 work
    dateFormat YYYY-MM-DD
    excludes weekends
    section M3 Renderer
    WPT fixes r10-r30 (PR 19)                 :done, wpt1, 2026-12-06, 2d
    Merge PR 19                               :done, pr19, 2026-12-07, 1d
    Renderer v0.2.0                           :done, milestone, v02, 2026-12-07, 0d
    Flex and table fragmentation (css-break)  :fx, after pr19, 3d
    Inline containing blocks, clone on inlines :inl, after fx, 2d
    Nested multicol, clipping on pages        :mc, after inl, 2d
    Leftover css-break and grid-lanes groups  :rest, after mc, 3d
    Verification loop with PAC (r9 runs)      :r9, 2026-12-08, 10d
    Renderer v0.3.0                           :milestone, v03, after rest r9, 0d
```
