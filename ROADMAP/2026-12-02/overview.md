# a11y-pdf — plan (2026-12-02)

Supersedes `ROADMAP/2026-12-01/`. What changed: PAC automation (M0) and PAC parity (M2) are
done. The checker meets its v0.1.0 acceptance criterion on four corpora, and the renderer
(M3) is next.

## Status (2026-12-02)

| Area | State |
| --- | --- |
| Decisions | Rust; HTML-to-PDF/UA renderer with an own pagination-native engine (option D); full HTML/CSS support, no JavaScript; WebAssembly from day one; MIT; PAC as reference checker |
| `a11y-pdf-model` | Done (M1): file-structure validator, catalog, pages, structure tree (role map, parent tree, attributes, classes), marked content and Unicode text per stream, fonts with glyph-level usage, annotations, form fields, outlines |
| `a11y-pdf-check` | 108 rules: the 106 of the veraPDF PDF/UA-1 profile and 2 that PAC checks (`ua1-7.2-101`, `ua1-7.3-101`), each related to its Matterhorn 1.1 failure conditions; text and JSON reports; CLI `a11y-pdf check` / `a11y-pdf rules` |
| `tools/pac-runner` | Runs PAC 2026 (26.1.2) through its UI on Windows, records results as JSON, and compares them with the checker check by check, with documented deviations |
| Measurement | veraPDF corpus: 96 / 96 tests match on every file. PAC parity: every file agrees or differs only by documented deviations: veraPDF 297 / 297, Chrome-printed HTML 16 / 16, PDF Accessibility Benchmark 346 / 346, LaTeX PDF/UA-2 examples 50 / 50 |
| Quality | 68 tests, clippy `-D warnings`, rustfmt, WebAssembly build of model/check/render in CI |
| Not started | Renderer (M3), human-judgment (`needs-review`) checks, checker WebAssembly entry point, PDF/UA-2 |

History: `RECORD/2026-11-30.*` and `RECORD/2026-12-01.m2-checker-rules.completed.md`.

## Vision

`a11y-pdf` produces and verifies **accessible PDFs**:

- **Renderer** — converts **HTML + CSS into tagged, accessible PDFs** conforming to
  PDF/UA-1. The semantics already present in HTML (title, language, headings, lists,
  tables, figures with alternate text, links) become the PDF structure tree; decorative
  and pagination content (backgrounds, borders, running headers and footers) becomes
  artifacts.
- **Checker** — validates any PDF against PDF/UA-1 (Matterhorn Protocol) and reports
  every finding with evidence (rule, standard reference, object, page, bounding box).

The checker verifies the renderer's output, and **PAC** — the reference checker —
verifies both.

```mermaid
flowchart LR
    html[HTML + CSS] --> render[Renderer]
    render --> pdf[Tagged PDF/UA-1]
    pdf --> check[Checker]
    pdf --> pac[PAC on Windows]
    anypdf[Any PDF] --> check
    check --> report[Report: JSON, text, HTML]
    pac -. reference results .-> check
```

## Decisions (owner, 2026-11-30 and 2026-12-01)

| Topic | Decision |
| --- | --- |
| Language | **Rust** |
| Renderer | **HTML to accessible PDF** (PDF/UA-1) |
| Renderer coverage | **Full HTML/CSS support**: documents authored for print *and* arbitrary web pages |
| JavaScript | **Not executed**: HTML is rendered as delivered |
| Reference checker | **PAC**, automated on Windows |
| Checker v0.1.0 acceptance | **Parity with PAC** on the machine-checkable PDF/UA checks over the test corpus |
| License | **MIT** |
| Renderer engine | **Own pagination-native engine** (option D, WeasyPrint architecture), built for WebAssembly from the start |

Full HTML/CSS support is a browser-grade goal, reached incrementally with an **engine of
our own** whose layout is pagination-native: every layout step works within the space
left on the page and returns what fits plus where to resume. This is the architecture
WeasyPrint has proven for print. It reuses Rust crates for everything that is not layout
(`html5ever`, `cssparser`, `selectors`, `taffy` for flex and grid, `parley`, `krilla`) and
keeps the WebAssembly module small (no `stylo`). Chromium is kept only as a visual
reference in tests. Details and rationale: [renderer-scope.md](renderer-scope.md).
Coverage is measured continuously with the **web-platform-tests (WPT)** CSS reftests plus a
paged-media test set, and grows release after release.

Why Rust (evaluation of Rust vs Go on 2026-11-30, details in the RECORD):

- A complete, permissively licensed Rust stack exists for both halves:
  - Renderer: `html5ever` (HTML parsing), `cssparser` / `selectors` (CSS),
    `taffy` (flex and grid), `parley` + `fontique` + `harfrust` (text), and **`krilla` 0.8**, a PDF
    writer with tagging support and a built-in PDF/UA-1 export validator.
  - Checker: `hayro-syntax` / `lopdf` (parsing), `fontations` (fonts), `hayro` (rasterizing,
    used for visual regression tests).
- First-class WebAssembly target: the renderer and checker can run in the browser.
- Go has a mature PDF parser (`pdfcpu`) but no comparable HTML/CSS layout or tagged-PDF
  writing stack.

## Architecture

Cargo workspace:

| Crate | Responsibility |
| --- | --- |
| `a11y-pdf-model` | PDF reading model for the checker: tolerant parsing with diagnostics, object references and byte offsets, catalog and metadata, structure tree, marked content, fonts and Unicode mapping |
| `a11y-pdf-check` | Rule engine, PDF/UA-1 rule catalogue, results model (`pass` / `fail` / `needs-review`), reporters |
| `a11y-pdf-render` | HTML to PDF/UA-1 with an own engine: HTML parsing (`html5ever`), CSS parsing and cascade (`cssparser`, `selectors`), pagination-native layout (`taffy` for flex and grid), text (`parley`), semantic tagging, PDF writing (`krilla`) |
| `a11y-pdf-cli` | `a11y-pdf check <file.pdf>` and `a11y-pdf render <file.html> -o <file.pdf>` |
| `tools/pac-runner` | Windows-only PAC automation and result normalizer |

Design principles:

1. **Accessibility by construction.** The renderer refuses (or warns about, by
   configuration) inputs that cannot produce a conformant PDF, such as a missing
   `<title>`, missing `lang`, or images without `alt`. Its diagnostics use the checker's
   rule IDs.
2. **Self-verification.** The renderer can run the checker on its own output.
3. **Every finding carries evidence**: rule ID, standard reference, object reference,
   page index, structure path and bounding box when available.
4. **Machine vs. human checks are explicit.** Rules that need human judgment emit
   `needs-review` items.
5. **Tolerant and safe parsing.** Broken PDFs produce diagnostics, never panics; fuzzing
   from M0.
6. **Deterministic by default.** Same input, same output. No JavaScript execution.
   Loading remote resources (stylesheets, images, fonts) over the network is opt-in.
7. **WebAssembly from day one.** The model, checker and renderer crates build for
   `wasm32-unknown-unknown` in CI. The core has no system access: fonts and resources
   are provided by the host.

Scope details: [checker-scope.md](checker-scope.md), [renderer-scope.md](renderer-scope.md).

## Reference checker: PAC, automated

Facts gathered on 2026-11-30:

- Current release: **PAC 2026** by axes4. Free, offline, closed source. Checks ISO 14289
  (PDF/UA) and WCAG 2.2 AA, plus non-normative "quality checks".
- **Windows only**; **no documented command-line or batch mode**.
- The EULA forbids reverse engineering and redistributing the software; it does not
  address scripted use or publishing reports.

Automation plan:

- `tools/pac-runner`, a Rust tool using Windows UI Automation (`uiautomation` crate 0.25;
  PowerShell as fallback): for each PDF, open it in PAC, run the check, export the report,
  and normalize the results to JSON (file, check, outcome, PAC version).
- It runs on the owner's Windows machine. Claude Code reaches that machine from cloud
  sessions through **Remote Control** (or runs there directly). UI automation needs an
  unlocked, interactive desktop session while PAC runs.
- To evaluate in M0: running PAC on a GitHub Actions Windows runner, which would make PAC
  checks part of CI (feasibility and EULA compatibility to be confirmed).
- PAC is a **black box**: compare outcomes only, never copy its rule texts or messages.
  Only normalized results are committed; raw PAC reports stay out of this public
  repository until their redistribution status is clear.
- **veraPDF** (open source, command line) runs in Linux CI as the secondary oracle.

## Milestones

| Milestone | Outcome |
| --- | --- |
| M0 Foundations | Done: workspace + CI, parser spike (→ `hayro`), renderer engine decision (→ own engine), test corpus (veraPDF) and rule catalogue (veraPDF profile), PAC automation (`tools/pac-runner`, 2026-12-01). veraPDF runs as a corpus baseline, not as a second oracle in CI |
| M1 Checker core | Done on 2026-11-30: object layer and syntax validator, structure tree, marked content and text, fonts and Unicode mapping (`RECORD/2026-11-30.m1-checker-core.completed.md`) |
| M2 Checker rules → **v0.1.0** | Done on 2026-12-02: 108 rules, parity with PAC on four corpora (`RECORD/2026-12-01.m2-checker-rules.completed.md`). Release once the `pac-runner` branch is merged |
| M3 Renderer → **v0.2.0** | HTML to PDF/UA-1 with the own engine (style system, pagination-native layout, flex and grid via `taffy`); paged media; WPT coverage baseline; every fixture passes PAC and our checker with zero PDF/UA failures |
| Later | CSS coverage growth toward full support (continuous, tracked with WPT), PDF/UA-2 / WTPDF, WCAG 2.2 mapping, review viewer, WASM build |

Acceptance criteria:

- **v0.1.0 (checker)**: for every corpus file, the set of failed machine-checkable PDF/UA
  checks matches PAC's. Any remaining difference is listed as a known deviation with a
  justification against the standard.
- **v0.2.0 (renderer)**: every HTML fixture renders to a PDF with zero PDF/UA failures in
  PAC and in our checker, and matches its visual reference. The WPT pass rate is
  published as the coverage baseline; "full support" is tracked against it afterwards.

```mermaid
gantt
    title a11y-pdf - plan
    dateFormat YYYY-MM-DD
    excludes weekends
    section M0 Foundations
    Workspace and CI                     :done, m0a, 2026-11-30, 1d
    Checker parser spike                 :done, m0b, 2026-11-30, 1d
    Parser ADR (hayro)                   :milestone, m0c, 2026-11-30, 0d
    Renderer engine ADR (option D)       :milestone, m0e, 2026-11-30, 0d
    Test corpus and rule catalogue       :done, m0g, 2026-12-01, 1d
    PAC UI exploration and pac-runner    :done, m0f, 2026-12-01, 1d
    PAC result normalizer and compare    :done, m0h, 2026-12-01, 1d
    section M1 Checker core
    Object layer and syntax validator    :done, m1a, 2026-11-30, 1d
    Structure tree model                 :done, m1b, 2026-11-30, 1d
    Marked content and text extraction   :done, m1c, 2026-11-30, 1d
    Fonts and Unicode mapping            :done, m1d, 2026-11-30, 1d
    section M2 Checker rules
    Rule engine and report model         :done, m2a, 2026-12-01, 1d
    Document-level rules                 :done, m2b, 2026-12-01, 1d
    Structure and semantics rules        :done, m2c, 2026-12-01, 1d
    Content, fonts, annotations rules    :done, m2d, 2026-12-01, 1d
    PAC parity on four corpora           :done, m2e, 2026-12-01, 2d
    Checker v0.1.0                       :milestone, m2f, 2026-12-03, 0d
    section M3 Renderer
    HTML parsing and style system        :m3a, 2026-12-03, 20d
    Box tree, block and inline layout    :m3b, after m3a, 25d
    Text shaping, fonts, images, links   :m3c, after m3a, 15d
    Semantic mapping and tag tree        :m3d, after m3b, 10d
    Tables, lists, artifacts             :m3e, after m3b, 20d
    Flex and grid via taffy              :m3f, after m3b, 10d
    Paged media and margin boxes         :m3g, after m3b, 15d
    WPT and paged-media test harness     :m3h, after m3c, 10d
    Verification loop with PAC           :m3i, after m3d m3e m3f m3g m3h, 10d
    Renderer v0.2.0                      :milestone, m3j, after m3i, 0d
    section Later
    CSS coverage toward full support     :l1, after m3j, 60d
    PDF/UA-2 and WTPDF                   :l2, after m3j, 30d
    Browser demo and review viewer       :l3, after l2, 30d
```

The renderer track starts right after the checker release. Full CSS support is not a
single milestone: coverage keeps growing after v0.2.0 and is reported with every release.

## Risks

| Risk | Mitigation |
| --- | --- |
| Full HTML/CSS support with an own engine is a multi-year effort (WeasyPrint has been developed since 2011) | Grow coverage incrementally, prioritized by WPT results and real documents; reuse crates for everything except cascade and layout (`taffy` for flex and grid); evaluate `lightningcss` for typed property parsing |
| Fragmenting flex and grid containers across pages (`taffy` lays out without fragmentation) | Fragment between flex lines and grid rows; unbreakable items move to the next page; dedicated test set; Chromium as visual reference |
| Existing HTML-to-PDF engines (`fulgur`, `fullbleed`, WeasyPrint) already claim tagged output | Benchmark their PAC results; differentiate on PAC-verified conformance and a small WebAssembly build |
| Breadth of the PDF spec on the checker side (fonts, encodings, broken files) | Reuse the `hayro` / `fontations` stack; fuzz from M0 |
| Key crates are pre-1.0 (`hayro`, `krilla`, `taffy`, `parley`) | Thin adapter layers; pinned versions |
| `cssparser` and `selectors` are MPL-2.0 (file-level copyleft) | Compatible with the project's MIT license as unmodified dependencies; license checks with `cargo-deny` in CI |
| PAC is Windows-only, has no CLI, and UI automation is fragile across PAC versions | Pin the PAC version; smoke test of `pac-runner` per version; manual export as fallback |
| PAC needs an unlocked Windows desktop | Schedule PAC runs; evaluate a Windows CI runner |
| PAC EULA (no reverse engineering; reports not addressed) | Black-box comparison; keep raw reports out of the public repository |
| Many checks need human judgment | First-class `needs-review` results |

## Next steps (next session)

In order of priority:

1. **Release checker v0.1.0.** The owner pushes the `pac-runner` branch and merges its
   pull request; then tag `v0.1.0`.
2. **Start the renderer (M3)**: HTML parsing (`html5ever`, scripting off) and the style
   system (`cssparser`, `selectors`, own cascade) in `a11y-pdf-render`.
3. Checker follow-ups:
   - Human-judgment checks with `needs-review` outcomes (alt text quality, reading order,
     contrast, headers and footers as artifacts).
   - The PDF/UA Reference Suite 1.1 as a fifth PAC corpus (pdfa.org refuses automated
     downloads; the owner downloads the ZIP by hand).
   - PDF/UA-2 (ISO 14289-2): the LaTeX examples already give a PAC baseline.
   - A WebAssembly entry point for the checker, measuring module size (`hayro-interpret`
     embeds fonts and CMaps).
   - An HTML report.
4. Keep measuring every checker change against the veraPDF corpus and the PAC results of
   all four corpora (`pac-runner compare`, see `tools/pac-runner/corpus/README.md`):

   ```bash
   git clone --depth 1 --filter=blob:none --sparse https://github.com/veraPDF/veraPDF-corpus.git
   git -C veraPDF-corpus sparse-checkout set PDF_UA-1
   cargo run --release -p a11y-pdf-check --example corpus -- veraPDF-corpus/PDF_UA-1
   A11Y_PDF_CORPUS=veraPDF-corpus/PDF_UA-1 cargo test -p a11y-pdf-model --test document corpus_smoke
   ```

## Open questions

1. Should PAC runs become part of CI (a Windows runner with PAC installed), or stay manual
   on the owner's machine?
2. Which unit decides "parity" for future corpora: the file (as now) or each finding?
   PAC's per-finding rows are only read without `--checks-only`, which is about 25 times
   slower.
