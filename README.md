# a11y-pdf

Accessible PDFs, produced and verified. Written in Rust.

- **Renderer** — converts HTML + CSS into tagged PDFs that conform to PDF/UA-1, aiming at
  full HTML/CSS support (print documents and web pages).
- **Checker** — validates any PDF against PDF/UA-1 (Matterhorn Protocol), with
  [PAC](https://pac.pdf-accessibility.org/) as the reference checker, and against
  PDF/UA-2 (PDF 2.0), with [veraPDF](https://verapdf.org/) as the reference.

Status: early development (milestone M0). See the plan in
[`ROADMAP/2026-12-01/`](ROADMAP/2026-12-01/overview.md).

## Development

```bash
cargo build --workspace
cargo test --workspace
cargo run -p a11y-pdf-cli -- check file.pdf
cargo run -p a11y-pdf-cli -- check --format json file.pdf
cargo run -p a11y-pdf-cli -- check --standard ua2 file.pdf
cargo run -p a11y-pdf-cli -- rules --standard ua2
```

`check` uses the standard that the file says it conforms to (`pdfuaid:part` in its
metadata): PDF/UA-2 for part 2, and PDF/UA-1 for any other. `--standard ua1` or `ua2`
chooses one.

Measure the checker against the PDF/UA sections of the
[veraPDF corpus](https://github.com/veraPDF/veraPDF-corpus):

```bash
cargo run --release -p a11y-pdf-check --example corpus -- path/to/veraPDF-corpus/PDF_UA-1
cargo run --release -p a11y-pdf-check --example corpus -- path/to/veraPDF-corpus/PDF_UA-2 --ua2
```

## PDF/A

`a11y-pdf render --pdf-a 2a` writes a file that is PDF/A (for archiving) as well as
PDF/UA-1. Levels: 2a, 2b, 2u, 3a, 3b and 3u (PDF/A-3 allows
[attachments](#attachments)). When the document cannot be PDF/A, the reasons are reported and nothing is
written.

PDF/A needs a date: `--date`, or else `SOURCE_DATE_EPOCH`, or else now. In the library,
`RenderOptions::pdf_a` and `RenderOptions::date` (the library never reads the clock).
CI checks the output with [veraPDF](https://verapdf.org/).

## Attachments

Documents attach files to the PDF with `<link>`, and `--attach` adds more:

```html
<link rel="attachment" href="sales.csv" title="Sales data" data-relationship="data">
```

```bash
a11y-pdf render report.html -o report.pdf --attach "notes.txt=Notes of the meeting"
```

- `title` describes the file for people. Without one its name is used, with a warning.
- `download` gives the file another name, and `type` its media type.
- `data-relationship` is `source`, `data`, `alternative`, `supplement` or `unspecified`
  (written in PDF/A-3 only).
- PDF/A-2 does not allow attachments: use `--pdf-a 3a`, `3b` or `3u`.
- Electronic invoices (Factur-X, ZUGFeRD) also need their own metadata in the PDF, which is
  not written: attaching the XML is not enough.

In the library, `RenderOptions::attachments`.

## Forms

Form controls are drawn as browsers print them, with their values: text fields, text areas
(which grow with their text), menus, lists, check boxes, radio buttons, sliders and
buttons.

- The state of a check box, radio button or list option is also text for assistive
  technology (☑, ☐, ◉, ○), so it does not depend on the language.
- A control without a label is reported as a warning.
- With `appearance: none`, check boxes and radio buttons are drawn by your style sheet.
- Passwords are shown as dots, and their text is not in the PDF.

With `--fillable-forms` (`RenderOptions::fillable_forms` in the library), text fields, text
areas, menus, lists, check boxes and radio buttons can be filled in. It works with
PDF/UA-1 and PDF/A.

- The label of each control is the name of its field for assistive technology.
- Buttons, sliders, color wells, file fields and disabled controls are only drawn: nothing
  is sent anywhere, and the PDF has no scripts.
- Values must use the characters of Western European languages (Windows-1252). Controls
  with others are drawn, and reported, as are those that break across pages.
- Placeholders are not shown in the fields: they are added to the label.

## Scripts

`a11y-pdf render --scripts` runs the document's JavaScript before styling and layout,
with QuickJS (through [rquickjs](https://github.com/DelSkayn/rquickjs)) and a minimal
DOM. Scripts are off by default; the library runs them only when
`RenderOptions::scripts` is set, and only when built with the `scripts` feature (on in
the CLI). Layout is not known while scripts run: geometry reads as 0.

What scripts can reach:

- The document: its nodes, attributes, styles and style sheets (including the text of
  sheets linked from the document), through the DOM. Nothing else of the process: the
  native functions behind the DOM are not visible to the page, and they check every
  node id they are given.
- No network, no file system, no `fetch`, `XMLHttpRequest`, workers or modules.
  External scripts, style sheets and images load like any resource of the document:
  relative paths and `file:` URLs, inside `--root` when it is given.

Shadow DOM and custom elements:

- Declarative shadow roots (`<template shadowrootmode="open|closed">`) attach while
  parsing, with or without scripts; scripts can call `attachShadow()`.
- Rendering follows the flat tree: a host shows its shadow tree, slots show the nodes
  assigned to them by name (or their fallback content), and unassigned nodes are not
  rendered. Inheritance, the structure tree, quotes and `lang` follow it too.
- Styles are scoped: a shadow tree's sheets reach only that tree, plus `:host`,
  `:host()` and `::slotted()` (with `::before`, `::after` and `::marker`). Between
  trees, the outer tree's normal declarations win and the inner tree's `!important`
  ones do.
- `customElements` (`define`, `get`, `getName`, `whenDefined`, `upgrade`) with
  constructors, `connectedCallback` and `attributeChangedCallback`.
- Not supported: `::part()`, `:host-context()`, `:has-slotted`, manual slot assignment,
  `adoptedStyleSheets`, `disconnectedCallback` and customized built-in elements.

Limits (`ScriptOptions`; a script that reaches one is stopped or refused, the error is
reported, and rendering goes on with the document as the scripts left it):

| Limit | Default |
| --- | --- |
| Time for scripts, events and timers together | 5 s |
| JavaScript heap | 64 MiB |
| Timers and animation frames after the scripts | 10,000 |
| Nodes the scripts may add to the document | 500,000 |
| Text and attribute bytes the scripts may add | 64 MiB |
| JavaScript stack | 1 MiB (512 KiB on wasm32) |
| Depth of the document tree (also without scripts) | 512 (256 on wasm32) |

Deeper markup is attached at the deepest allowed level, as browsers' parsers do;
a script that would nest deeper gets a `HierarchyRequestError`. Uncaught exceptions,
unhandled promise rejections and a failure of the engine itself are reported as
script errors.

Security notes:

- QuickJS is a C engine. It is fuzzed here (`tools/script-fuzz`) and its memory is
  capped, but a bug in it is a memory-safety bug in the renderer's process. For
  documents you do not trust, run each render in its own process (the CLI) with an
  operating-system sandbox or container, a CPU and memory limit, and `--root`.
- `--root` matters with or without scripts: without it, a document can name any file
  the process can read (an image, a style sheet) and have it in the output.
- The time limit stops JavaScript, not layout. Layout has its own guards (the depth
  limit; budgets for balancing columns and for laying out table cells and flex and
  grid items again at each width they are measured at, past which they are sized
  less exactly), but a hostile document can still take seconds, or ask for thousands
  of pages: keep a wall-clock timeout and an output size limit around the process.

## WebAssembly

The renderer, the checker and the model build for `wasm32-unknown-unknown`, scripts
included (QuickJS is C: the build needs clang).

[`packages/render-wasm`](packages/render-wasm/README.md) is `@a11y-pdf/render-wasm`, an ES
module for browsers (main thread or a worker) and Node, with types. It loads the fonts
on the first render instead of bundling them, and fetches the resources a document
links to between renders: `npm install @a11y-pdf/render-wasm`.

[`packages/checker`](packages/checker/README.md) is `@a11y-pdf/checker`: only the checker, for
any PDF, in browsers and Node. It needs no fonts and no scripts engine:
`npm install @a11y-pdf/checker`.

`tools/wasm-check` is a minimal module around the renderer, without `wasm-bindgen`, and
a Node runner:

```bash
tools/wasm-check/run.sh   # build, render on Node and natively, compare the PDFs
```

The module imports three functions from `env`: `__rquickjs_host_now_us` (the clock
QuickJS needs, microseconds since the epoch), and `a11y_load` / `a11y_load_into` (the
resource loader); see `tools/wasm-check/src/lib.rs`. Its PDFs are byte for byte the
same as native ones built with the same features. Differences from native builds:

- **Time limit.** There is no clock on `wasm32-unknown-unknown`: by default the
  scripts' time limit counts work (a deterministic budget of operations) instead of
  time. Set `ScriptOptions::clock` to a host clock to limit wall time.
- **Depth.** Documents nest at most 256 levels (512 natively), and the JavaScript
  stack is 512 KiB (1 MiB natively): the stack of the engine that runs the module
  (about 1 MB in V8) cannot grow. The module itself links a 16 MiB stack
  (`tools/wasm-check/build.rs`): embedders need as much.
- **Panics trap.** A bug that panics, which a native build reports as a script error
  and carries on from, traps the module: make a new instance after a trap
  (`tools/wasm-check` keeps the panic's message in its report for the host).

Size and speed (`wasm-release` profile):

| | Size | Gzipped |
| --- | --- | --- |
| With scripts | about 13.5 MiB | about 5.4 MiB |
| Without scripts | about 12.1 MiB | about 5.0 MiB |

Of that, 5.7 MiB are the bundled Noto fonts (the `noto` feature). A report of
121 pages takes 1.15 times as long as natively once V8 has compiled the module, and 2.1
times on the first render (Chromium 156, without scripts).

## Repository conventions

- [`AGENTS.md`](AGENTS.md) — rules for agents (`CLAUDE.md` symlinks to it).
- [`ROADMAP/`](ROADMAP/) — project plan by date, with Mermaid Gantt diagrams.
- [`RECORD/`](RECORD/) — project memory (`.WIP` append-only, `.completed` read-only).

All code and documentation in this repository are written in English.

## License

[MIT](LICENSE). Third-party notices: [NOTICE.md](NOTICE.md).
