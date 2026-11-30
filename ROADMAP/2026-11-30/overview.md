# a11y-pdf — initial plan (2026-11-30)

## Vision

`a11y-pdf` is a **PDF accessibility checker and renderer**:

- **Checker** — validates a PDF against accessibility standards (PDF/UA-1 via the
  Matterhorn Protocol first; PDF/UA-2 / WTPDF and WCAG 2.2 later) and reports every
  finding with precise evidence (rule, standard clause, object, page, bounding box).
- **Renderer** — renders pages visually and overlays the accessibility layer on top:
  tagged vs. untagged content, artifacts, structure element boxes, reading order and
  the locations of checker findings. It also renders the *logical* view of the
  document: the structure tree and a "screen-reader preview" (text in structure
  order, with alternate text and ActualText substituted).

The checker answers *"is this PDF accessible?"*; the renderer lets a human see *why*
and review the items that require human judgment.

> **Assumption to confirm:** "renderer" means visual page rendering with
> accessibility overlays plus the logical view. Converting PDFs into reflowed,
> accessible HTML is a possible later extension, not part of this plan.

## Reference checker: PAC

The owner wants **PAC (PDF Accessibility Checker, by axes4)** as the reference
checker: our results are compared against PAC's on the same documents (differential
testing), and differences are either fixed or documented.

Facts gathered on 2026-11-30:

- The current release is **PAC 2026**: free, offline, closed source (freeware). It checks
  ISO 14289 (PDF/UA) and WCAG 2.2 AA, plus non-normative "quality checks".
- It runs on **Windows only**, so it cannot run in Linux CI or in a cloud container.
- **No documented command-line or batch mode.** Report export formats need to be
  confirmed on a Windows machine.
- The EULA forbids reverse engineering and redistribution of the software. It does not
  address scripted use or publishing reports. PAC is therefore used strictly as a
  **black box**: we compare outcomes, never copy its rule texts or messages.

How PAC is run: on the owner's Windows machine, with Claude Code either running there
(Claude desktop app or CLI) or attached to this project's cloud sessions through
Remote Control. Automation options, to be evaluated in M0 in this order:

1. An undocumented CLI or batch mode in PAC 2026, if one exists.
2. Windows UI automation (PowerShell + UI Automation, or `pywinauto`): open a file,
   run the check, export the report.
3. Manual export: the owner checks the corpus files in PAC and saves the reports into a
   folder that a script normalizes.

Expectations are stored as **normalized results** (file, check, outcome, PAC version).
Raw PAC reports stay out of this public repository until their redistribution status
is clear.

Because PAC cannot run in CI, **veraPDF** (open source, command line, PDF/UA-1) is the
secondary oracle that runs automatically on every change. PAC comparisons run
periodically on Windows and refresh the stored expectations.

## Language decision: Rust (proposed) vs Go

The project will be written in Rust or Go. Research on 2026-11-30:

| Criterion | Rust | Go |
| --- | --- | --- |
| Pure-language PDF rendering | `hayro` 0.9 (parser, interpreter, rasterizer; Apache-2.0/MIT) | None mature. Bindings only: PDFium (`go-pdfium`, cgo or WASM) or MuPDF (`go-fitz`, **AGPL**) |
| Low-level parsing / object access | `hayro-syntax`, `lopdf` 0.47, `pdf` 0.10 | `pdfcpu` 0.16 (mature, Apache-2.0) |
| Font parsing (TrueType/CFF/OpenType) | `fontations` (`skrifa`, `read-fonts`) | `x/image/font/sfnt` (limited) |
| 2D rasterization | `vello_cpu`, `tiny-skia` | `x/image/vector`, third-party |
| Browser / WASM target | First-class `wasm32`, small binaries | Supported, large binaries (runtime + GC) |
| Untrusted input (fuzzing) | Memory-safe; `cargo-fuzz` | Memory-safe; built-in `go test -fuzz` |
| Development velocity | Slower compiles, steeper curve | Fast, simple |

**Recommendation: Rust.** The renderer is half of the product, and only Rust offers a
permissively licensed, pure-language rendering stack that can also ship as WASM for a
browser-based viewer (documents never leave the user's machine). Go would be a good fit
only for a server-side checker without rendering.

## Architecture (proposed)

Cargo workspace:

| Crate | Responsibility |
| --- | --- |
| `a11y-pdf-model` | Load PDFs (tolerant parsing with diagnostics), object access with object refs and byte offsets, catalog/metadata, structure tree (`StructTreeRoot`, `RoleMap`, `ParentTree`, MCIDs, OBJRs), marked-content extraction (`BDC`/`BMC`/`EMC`, `Artifact`), fonts and Unicode mapping |
| `a11y-pdf-check` | Rule engine, rule catalogue (Matterhorn / PDF/UA clause references), results model (`pass` / `fail` / `needs-review`), reporters (JSON, text, HTML) |
| `a11y-pdf-render` | Page rasterization (via `hayro`), accessibility overlays, logical view, screen-reader preview |
| `a11y-pdf-cli` | `a11y-pdf check` and `a11y-pdf render` commands |
| `a11y-pdf-wasm` | (later) WASM bindings for a web viewer |

Design principles:

1. **The checker never depends on the rasterizer.** Both consume the same document
   model; the renderer additionally consumes check results to draw overlays.
2. **Every finding carries evidence**: rule ID, standard reference, object reference,
   page index, structure path and bounding box when available.
3. **Machine vs. human checks are explicit.** Rules that need human judgment (alt text
   quality, logical reading order, color contrast) emit `needs-review` items that the
   renderer presents for review.
4. **Tolerant and safe parsing.** Broken PDFs produce diagnostics, never panics;
   fuzzing from the first milestone.
5. **Offline and deterministic.** No network access; same input, same report.

## Milestones

| Milestone | Outcome |
| --- | --- |
| M0 Foundations | Library spike, parser decision (ADR), workspace + CI, test corpus, rule catalogue, PAC oracle on Windows |
| M1 Document model | Object layer, structure tree, marked content, text and Unicode mapping |
| M2 Checker MVP | PDF/UA-1 machine-checkable rules (scope in [checker-scope.md](checker-scope.md)), JSON/text reports, differential testing against PAC and veraPDF |
| M3 Renderer | PNG page rendering, accessibility overlays, logical view, screen-reader preview |
| M4 Release v0.1.0 | CLI, HTML report, documentation |
| Later | WASM web viewer, PDF/UA-2 / WTPDF profile, WCAG 2.2 mapping |

```mermaid
gantt
    title a11y-pdf - initial plan
    dateFormat YYYY-MM-DD
    excludes weekends
    section M0 Foundations
    Library spike hayro-lopdf-own parser :m0a, 2026-12-01, 7d
    Workspace, CI, fuzz harness          :m0b, 2026-12-01, 5d
    Test corpus and rule catalogue       :m0c, after m0b, 5d
    PAC oracle setup on Windows          :m0e, after m0b, 5d
    PAC and veraPDF result normalizers   :m0f, after m0e, 5d
    Parser decision ADR                  :milestone, m0d, after m0a, 0d
    section M1 Document model
    Object layer and diagnostics         :m1a, after m0d, 10d
    Structure tree model                 :m1b, after m1a, 10d
    Marked content and text extraction   :m1c, after m1a, 15d
    Fonts and Unicode mapping            :m1d, after m1c, 7d
    section M2 Checker MVP
    Rule engine and report model         :m2a, after m1b, 7d
    Document-level rules                 :m2b, after m2a, 5d
    Structure and semantics rules        :m2c, after m2b, 20d
    Content, fonts, annotations rules    :m2d, after m1d, 15d
    Differential testing vs PAC, veraPDF :m2e, after m2c m2d m0f, 10d
    section M3 Renderer
    Page rasterization                   :m3a, after m1c, 7d
    Accessibility overlays               :m3b, after m3a, 10d
    Logical view and SR preview          :m3c, after m3b, 10d
    section M4 Release
    CLI, HTML report, docs               :m4a, after m2e m3c, 7d
    v0.1.0                               :milestone, m4b, after m4a, 0d
    section Later
    WASM build and web viewer            :l1, after m4b, 20d
    PDF/UA-2 and WTPDF profile           :l2, after m4b, 30d
```

## M0 spike questions

The spike decides whether to build on `hayro-syntax` / `hayro-interpret`, `lopdf`, or
an own parser. Each candidate is evaluated on:

- Object-level access to raw dictionaries, object numbers and byte offsets (evidence).
- Tolerance to broken files (bad xref, wrong stream lengths) and error reporting.
- Access to marked-content operators and MCIDs while interpreting content streams,
  including inside form XObjects.
- Glyph-level text with Unicode mapping (`ToUnicode`, encodings) and glyph bounding boxes.
- API stability (pre-1.0 crates) and WASM compatibility.

## Risks

| Risk | Mitigation |
| --- | --- |
| Breadth of the PDF spec (fonts, encodings, filters, broken files) | Reuse the `hayro` / `fontations` stack instead of reimplementing; fuzz from M0 |
| `hayro` is pre-1.0 (API churn) | Thin adapter layer in `a11y-pdf-model`; pinned versions |
| Marked-content data may not be exposed by existing interpreters | Spike in M0; fallback: own content-stream tokenizer on top of `hayro-syntax` |
| Access to standards (ISO 14289-1 and ISO 32000 are not all free) | Matterhorn Protocol (free) as primary rule source; ISO 32000-2 via PDF Association sponsored access |
| Licensing of reference material (veraPDF profiles and corpus) | Verify licenses before importing; never copy GPL code |
| Many checks need human judgment | First-class `needs-review` results and renderer review UI |
| PAC is Windows-only with no documented CLI | Evaluate automation paths in M0; manual export as fallback; veraPDF covers CI |
| PAC results change between PAC versions | Record the PAC version with every stored expectation |
| PAC EULA (no reverse engineering; reports not addressed) | Black-box comparison only; keep raw reports out of the public repository |

## Open questions

1. Confirm **Rust** (recommended) over Go.
2. Confirm the meaning of "renderer" (visual pages + overlays + logical view).
3. Primary delivery: CLI/library first and web viewer later, or web viewer as the main product?
4. Standards for v0.1: PDF/UA-1 only, or also PDF/UA-2 / WCAG 2.2 from the start?
5. Project license (Rust convention: dual MIT / Apache-2.0).
6. PAC setup: which Windows machine runs PAC 2026, and does the owner prefer running
   Claude Code there or attaching it to cloud sessions through Remote Control?
7. Is parity with PAC on the machine-checkable PDF/UA checks the acceptance criterion
   for v0.1.0?
