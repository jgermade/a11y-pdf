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
