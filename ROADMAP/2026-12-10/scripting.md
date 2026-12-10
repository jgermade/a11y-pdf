# Scripting: running the document's JavaScript before layout (2026-12-10)

Adds a new track next to [2026-12-07/renderer-scope.md](../2026-12-07/renderer-scope.md),
which stays the plan for the layout work. The work record is
[RECORD/2026-12-10.js-scripting.WIP.md](../../RECORD/2026-12-10.js-scripting.WIP.md).

## Why

Many documents (and many WPT tests) build or change their content with scripts:
generated tables of contents, charts as inline SVG, class toggles, `reftest-wait`.
Without scripts the renderer prints the static HTML. The goal is **not** a browser:
it is to let a document finish building itself, then lay it out once.

## Decisions

- **Engine: QuickJS through `rquickjs`**, a Cargo feature (`scripts`) of
  `a11y-pdf-render`, off by default in the library and on in the CLI binary.
  LLRT (built on QuickJS too) was ruled out: it is a Node-like server runtime (file
  system, network, child processes) with no DOM, which is the opposite of what is
  needed.
- **Opt-in at run time**: `RenderOptions::scripts` / `a11y-pdf render --scripts`.
  A document's scripts never run unless the caller asks for it.
- **Sandbox**: no network, no file system, no `eval` of host code. External
  scripts load only through the caller's loader (the one that loads style sheets
  and images, with its `--root` restriction). Time limit (5 s), memory limit
  (64 MiB) and timer limit (10000) per document; uncaught exceptions and limits hit
  are reported (`RenderOutput::script_errors`), never fatal.
- **Scripts run before styling**, on the parsed DOM, in document order; then
  `DOMContentLoaded`, `load`, promise jobs and timers on a virtual clock (no real
  waiting). Layout happens once, afterwards.
- **A minimal DOM in JavaScript** (`script/prelude.js`) over a small host API on the
  Rust `Document`: nodes, attributes, `classList`, inline `style`, `innerHTML` /
  `outerHTML` / `textContent`, `querySelector(All)` / `matches` / `closest` (the
  renderer's own selector engine), events, timers, and stubs for `window`,
  `location`, `navigator`, `matchMedia` (print), `getComputedStyle` (inline style).
- **Geometry reads as 0** (`offsetTop`, `getBoundingClientRect`…): there is no layout
  while scripts run. Scripts that measure and adjust are out of scope for now.

## Status

| Phase | State |
| --- | --- |
| S1 prototype: feature, DOM, host API, limits, CLI flag, WPT runner | done |
| S2 DOM coverage driven by real documents and WPT | next |
| S3 hardening: fuzzing, limits review, security notes in the docs | planned |
| S4 WASM build with scripts | planned |
| S5 layout-dependent reads (two passes) | to decide |

WPT (pinned commit 7901dcf6), before and after the prototype:

| Suite | Without scripts | With scripts | Total |
| --- | ---: | ---: | ---: |
| css/css-break | 995 | 1020 | 1221 |
| css/css-content | 53 | 55 | 66 |
| css/css-multicol | 307 | 359 | 469 |
| css/css-page | 189 | 190 | 231 |
| total | 1544 | 1624 | 1987 |

## Next steps

- **S2 DOM coverage**: `document.styleSheets` / CSSOM rules (css-page/cssom),
  `<template>` content, `attachShadow` and slots (css-content quotes), `Range`,
  `TreeWalker`, `DOMParser`; collect script errors over the WPT run and a corpus of
  real documents (reports, invoices, generated docs) to choose what to add next.
- **S3 hardening**: a fuzz target over the host API (bad node ids, cycles, huge
  strings), stack-size and allocation limits checked under stress, a section in the
  README on what scripts can and cannot reach.
- **S4 WASM**: rquickjs ships bindings for `wasm32-unknown-unknown`, but it compiles
  C, so the WASM build needs a clang toolchain in CI; check size and speed.
- **S5 layout reads**: an optional second pass that lays out, exposes boxes'
  geometry to a `load`-time callback and lays out again. Only if real documents need
  it: it doubles the cost and makes results depend on script timing.

```mermaid
gantt
    title Scripting track
    dateFormat YYYY-MM-DD
    section Prototype
    S1 rquickjs prototype, CLI, WPT      :done, s1, 2026-12-10, 1d
    section Coverage
    S2 DOM coverage (CSSOM, template, shadow DOM) :s2, after s1, 5d
    section Hardening
    S3 fuzzing, limits, docs             :s3, after s2, 3d
    S4 WASM build with scripts           :s4, after s3, 3d
    section Decision
    S5 layout-dependent reads (two passes) :s5, after s4, 5d
```

## Risks

- **Untrusted documents**: QuickJS is a C engine; a bug in it is a memory-safety bug
  in the renderer. Mitigated by keeping scripts opt-in, the limits, and fuzzing (S3).
  Services that render untrusted HTML should keep scripts off or run the renderer in
  a separate process.
- **Build**: the `scripts` feature needs a C compiler. Prebuilt bindings cover every
  release target (Linux gnu/musl x86_64 and aarch64, macOS, Windows MSVC).
- **Accessibility**: scripts can produce inaccessible content (images without
  alternative text, empty headings). The checks run on the DOM after the scripts, so
  they are reported as for static documents.

## Revision after S2 (same day)

S2 is done ([RECORD s2](../../RECORD/2026-12-10.js-scripting.WIP.md)). Two of its
items turned out to be phases of their own and move out of it:

- **Shadow DOM (S6)** is a renderer feature, not a DOM one. Boxes, tagging and the
  cascade must walk the flat tree (the host's shadow root, slots filled with the
  host's children), and selectors must be scoped (`:host`, `::slotted()`, sheets of a
  shadow root apply only inside it). Done well, it also gives declarative shadow DOM
  (`<template shadowrootmode>`) without scripts. `attachShadow` still throws.
- **Intl (S7)**: QuickJS has no `Intl`, and `toLocaleDateString('es-ES')` formats as
  en-US (01/05/2026, which Spain reads as 1 May). For now, asking for another locale
  is reported as a script error. A real `Intl` (ICU4X compiled data for the needed
  locales, or a small CLDR subset) is a decision of its own: size against need.

| Phase | State |
| --- | --- |
| S1 prototype | done |
| S2 DOM coverage: namespaces, CSSOM, templates, events, traversal, ranges, parsers, observers, corpus of libraries | done |
| S3 hardening: fuzzing, limits review, security notes in the docs | next |
| S4 WASM build with scripts | planned |
| S5 layout-dependent reads (two passes) | to decide |
| S6 shadow DOM (flat tree, scoped styles, declarative shadow roots) | planned |
| S7 Intl (number and date formatting by locale) | to decide |

WPT with scripts: 1627 / 1987 (css-page 191, css-multicol 361). The corpus of real
libraries (`tools/script-corpus`: KaTeX, highlight.js, marked, d3, a generated table
of contents) runs without script errors.

Layout issues found by the corpus, for the renderer track: KaTeX's vertical lists
(`display: inline-table` with relative offsets) place exponents and fractions wrong,
and its visually hidden MathML still needs glyphs; the `align` attribute of table
cells (marked's aligned columns) is ignored.

```mermaid
gantt
    title Scripting track (revised)
    dateFormat YYYY-MM-DD
    section Done
    S1 rquickjs prototype, CLI, WPT      :done, s1, 2026-12-10, 1d
    S2 DOM coverage                      :done, s2, 2026-12-10, 1d
    section Next
    S3 fuzzing, limits, docs             :s3, after s2, 3d
    S6 shadow DOM                        :s6, after s3, 5d
    S4 WASM build with scripts           :s4, after s6, 3d
    section Decisions
    S5 layout-dependent reads            :s5, after s4, 5d
    S7 Intl                              :s7, after s4, 3d
```

## Revision after S3 (same day)

S3 is done ([RECORD s3](../../RECORD/2026-12-10.js-scripting.WIP.md)). The hardening
found more in the renderer than in the scripting. Fixed:

- the depth limit (512);
- stack growth;
- budgets for column balancing and for re-laying out cells and items;
- two quadratic loops.

Pathological documents now render in seconds on a 512 KiB stack. The README
documents what scripts can reach, the limits, and how to run untrusted documents.

Moved to the layout track:

- an exact cache of `layout_cell`, so that nested flex, grid and table cells cost
  linear time without a budget;
- html5ever's quadratic handling of very deep unclosed markup.

| Phase | State |
| --- | --- |
| S1 prototype | done |
| S2 DOM coverage | done |
| S3 hardening: fuzzing, limits review, security notes in the docs | done |
| S6 shadow DOM (flat tree, scoped styles, declarative shadow roots) | next |
| S4 WASM build with scripts | planned |
| S5 layout-dependent reads (two passes) | to decide |
| S7 Intl (number and date formatting by locale) | to decide |

```mermaid
gantt
    title Scripting track (after S3)
    dateFormat YYYY-MM-DD
    section Done
    S1 rquickjs prototype, CLI, WPT      :done, s1, 2026-12-10, 1d
    S2 DOM coverage                      :done, s2, 2026-12-10, 1d
    S3 fuzzing, limits, docs             :done, s3, 2026-12-10, 1d
    section Next
    S6 shadow DOM                        :s6, 2026-12-11, 5d
    S4 WASM build with scripts           :s4, after s6, 3d
    section Decisions
    S5 layout-dependent reads            :s5, after s4, 5d
    S7 Intl                              :s7, after s4, 3d
```

## Update after S6

S6 (shadow DOM) is done: declarative shadow roots, `attachShadow`, the flat tree for
boxes, inheritance and tagging, scoped styles with `:host`, `:host()` and `::slotted()`,
and custom elements. The WPT runner now also runs `css/css-shadow` and `shadow-dom`
(99/141). Left out on purpose: `::part()`, `:host-context()`, `:has-slotted`, manual
slot assignment and `adoptedStyleSheets`; they can come back if documents need them.

| Phase | State |
| --- | --- |
| S1 prototype | done |
| S2 DOM coverage | done |
| S3 hardening: fuzzing, limits review, security notes in the docs | done |
| S6 shadow DOM (flat tree, scoped styles, declarative shadow roots) | done |
| S4 WASM build with scripts | next |
| S5 layout-dependent reads (two passes) | to decide |
| S7 Intl (number and date formatting by locale) | to decide |

```mermaid
gantt
    title Scripting track (after S6)
    dateFormat YYYY-MM-DD
    section Done
    S1 rquickjs prototype, CLI, WPT      :done, s1, 2026-12-10, 1d
    S2 DOM coverage                      :done, s2, 2026-12-10, 1d
    S3 fuzzing, limits, docs             :done, s3, 2026-12-10, 1d
    S6 shadow DOM                        :done, s6, 2026-12-10, 1d
    section Next
    S4 WASM build with scripts           :s4, 2026-12-11, 3d
    section Decisions
    S5 layout-dependent reads            :s5, after s4, 5d
    S7 Intl                              :s7, after s4, 3d
```

## Update after S4

S4 (WASM build with scripts) is done. The renderer builds and runs for
`wasm32-unknown-unknown` with scripts (rquickjs vendors a libc for that target; the
build needs clang, which the CI runners have). `tools/wasm-check` is a minimal module
and a Node runner; CI builds it, renders the check pages and compares the PDFs with
native ones (byte for byte the same). Measured: 12.5 MiB (5.0 MiB gzipped) with
scripts, 1 MiB of it for QuickJS; 1.4 to 1.8 times slower than native once compiled.

Next candidates, none started:

- **Packaging for the web**: a `wasm-bindgen` (or plain ESM) package with a typed API,
  fonts loaded on demand instead of bundled (5.7 MiB of the module), and a worker so a
  render does not block the page. Needs a decision on how fonts ship.
- **S5 layout reads** and **S7 Intl**: still to decide, as before.

| Phase | State |
| --- | --- |
| S1 prototype | done |
| S2 DOM coverage | done |
| S3 hardening: fuzzing, limits review, security notes in the docs | done |
| S6 shadow DOM (flat tree, scoped styles, declarative shadow roots) | done |
| S4 WASM build with scripts | done |
| Web package (bindings, fonts on demand, worker) | to decide |
| S5 layout-dependent reads (two passes) | to decide |
| S7 Intl (number and date formatting by locale) | to decide |

```mermaid
gantt
    title Scripting track (after S4)
    dateFormat YYYY-MM-DD
    section Done
    S1 rquickjs prototype, CLI, WPT      :done, s1, 2026-12-10, 1d
    S2 DOM coverage                      :done, s2, 2026-12-10, 1d
    S3 fuzzing, limits, docs             :done, s3, 2026-12-10, 1d
    S6 shadow DOM                        :done, s6, 2026-12-10, 1d
    S4 WASM build with scripts           :done, s4, 2026-12-10, 1d
    section Decisions
    Web package                          :w1, 2026-12-11, 5d
    S5 layout-dependent reads            :s5, 2026-12-11, 5d
    S7 Intl                              :s7, 2026-12-11, 3d
```

## Update after the web package

The web package (`packages/a11y-pdf-web`, module `crates/a11y-pdf-wasm`) is built and
tested; it is not published (`"private": true`) until the release decides its name.
Choices made:

- **Fonts on demand**: the module has no fonts (8.2 MiB, 2.8 MiB gzipped); the Noto
  TTF files load on the first render (2.25 MiB gzipped), or the caller's fonts. TTF,
  not WOFF2: no build tool and no decoding; WOFF2 would save an estimated 15–20% of
  the transfer over gzip (not measured: no WOFF2 encoder here).
- **Resources between renders**: the renderer loads synchronously, so the package
  renders, fetches what was asked for, and renders again (at most 4 rounds).
- **No `wasm-bindgen`**: plain exports and JSON, an ES module with `index.d.ts`, and a
  module worker.

| Phase | State |
| --- | --- |
| S1–S4, S6 | done |
| Web package (bindings, fonts on demand, worker) | done (not published) |
| Publishing the package (name, npm, versioning with the crates) | next, with a release |
| S5 layout-dependent reads (two passes) | to decide |
| S7 Intl (number and date formatting by locale) | to decide |

```mermaid
gantt
    title Scripting track (after the web package)
    dateFormat YYYY-MM-DD
    section Done
    S1-S4, S6                            :done, s1, 2026-12-10, 1d
    Web package                          :done, w1, 2026-12-10, 1d
    section Next
    Publish with a release               :p1, 2026-12-11, 2d
    section Decisions
    S5 layout-dependent reads            :s5, after p1, 5d
    S7 Intl                              :s7, after p1, 3d
```
