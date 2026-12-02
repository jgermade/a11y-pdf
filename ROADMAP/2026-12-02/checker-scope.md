# Checker scope for v0.1.0 (2026-12-02)

The first target standard is **PDF/UA-1 (ISO 14289-1)**, using the PDF Association's
**Matterhorn Protocol** (31 checkpoints, 136 failure conditions) as the rule catalogue.
Each failure condition is either machine-checkable or requires human judgment.

**Acceptance criterion (owner decision):** parity with PAC. For every corpus file, the
set of failed machine-checkable PDF/UA checks matches PAC's. Any remaining difference is
listed as a known deviation with a justification against the standard.

## Schedule

Detail of milestones M1 and M2 from the [overview](overview.md). M1 was completed on
2026-11-30 and M2, including PAC automation and parity, on 2026-12-02.

```mermaid
gantt
    title Checker - M1 and M2
    dateFormat YYYY-MM-DD
    excludes weekends
    section M1 Checker core
    Object layer and syntax validator    :done, c1, 2026-11-30, 1d
    Structure tree model                 :done, c2, 2026-11-30, 1d
    Marked content and text extraction   :done, c3, 2026-11-30, 1d
    Fonts and Unicode mapping            :done, c4, 2026-11-30, 1d
    section M2 Checker rules
    Rule engine and report model         :done, c5, 2026-12-01, 1d
    Document-level rules                 :done, c6, 2026-12-01, 1d
    Structure and semantics rules        :done, c7, 2026-12-01, 1d
    Content, fonts, annotations rules    :done, c8, 2026-12-01, 1d
    PAC automation and normalizers       :done, c11, 2026-12-01, 1d
    PAC parity on four corpora           :done, c9, 2026-12-01, 2d
    Checker v0.1.0                       :milestone, c10, 2026-12-03, 0d
```

## Status (2026-12-02)

- 108 rules (`a11y-pdf rules`): the 106 of the veraPDF PDF/UA-1 profile, plus
  `ua1-7.2-101` and `ua1-7.3-101`, which PAC checks and the profile does not. Every rule
  lists the Matterhorn 1.1 failure conditions it tests.
- veraPDF PDF/UA-1 corpus: 96 of 96 tests match on every file (156 of 156 fail files
  detected, 141 of 141 pass files without false alarms).
- **Parity with PAC (acceptance criterion): met.** On every file of four corpora (veraPDF,
  Chrome-printed HTML, the PDF Accessibility Benchmark and the LaTeX tagging project's
  PDF/UA-2 examples), every mapped PAC check agrees with the checker or differs by a
  documented deviation (`tools/pac-runner/data/deviations*.tsv`, each with a kind and a
  reason against the standard).
- Human-judgment checks (`needs-review`, for example alt text quality and reading order)
  are not implemented yet; they are planned after v0.1.0.
- The coverage table below was written before the catalogue existed and is kept as the
  Matterhorn-oriented plan; `crates/a11y-pdf-check/src/matterhorn.rs` holds the actual
  mapping.

## Coverage

Coverage levels for v0.1.0:

- **Machine** — automated rule emitting `pass` / `fail` with evidence.
- **Review** — the checker emits `needs-review` items for a human reviewer.
- **Later** — out of scope for v0.1.0.

> The checkpoint list below must be verified against the published Matterhorn Protocol
> during M0 (task "Test corpus and rule catalogue"), when the exact failure-condition
> IDs are imported into the rule catalogue. The mapping between PAC's checks and
> Matterhorn failure conditions is not published by axes4 and is built in the same task.

| # | Checkpoint | v0.1.0 coverage |
| --- | --- | --- |
| 01 | Real content tagged | Machine: untagged content, artifacts inside tagged content and vice versa. Review: real content marked as artifact |
| 02 | Role mapping | Machine: non-standard types without mapping, circular maps, remapped standard types |
| 03 | Flickering | Later |
| 04 | Color and contrast | Review |
| 05 | Sound | Later |
| 06 | Metadata | Machine: XMP stream, PDF/UA identifier, `dc:title` |
| 07 | Dictionary | Machine: `DisplayDocTitle` and related catalog entries |
| 08 | OCR validation | Review |
| 09 | Appropriate tags | Machine: structural nesting rules (partial). Review: semantic correctness |
| 10 | Character mappings | Machine: every glyph maps to Unicode |
| 11 | Declared natural language | Machine: `Lang` presence and BCP 47 syntax |
| 12 | Stretchable characters | Later |
| 13 | Graphics | Machine: `Figure` has alternate text. Review: alt text quality |
| 14 | Headings | Machine: skipped levels, mixing `H` with `H1`–`H6` |
| 15 | Tables | Machine: table structure, header cells, `Headers` / `Scope` (partial). Review |
| 16 | Lists | Machine: `L` / `LI` / `Lbl` / `LBody` structure |
| 17 | Mathematical expressions | Machine: `Formula` has alternate text |
| 18 | Page headers and footers | Review |
| 19 | Notes and references | Machine: `Note` elements have unique IDs |
| 20 | Optional content | Machine: optional content configuration names |
| 21 | Embedded files | Machine: file specification `F` and `UF` entries |
| 22 | Article threads | Later |
| 23 | Digital signatures | Later |
| 24 | Non-interactive forms | Later |
| 25 | XFA | Machine: dynamic XFA forms are not allowed |
| 26 | Security | Machine: encryption permits assistive technology access |
| 27 | Navigation | Review |
| 28 | Annotations | Machine: annotations tagged, alternate descriptions, widget `TU`, page `Tabs` |
| 29 | Actions | Later |
| 30 | XObjects | Machine: reference XObjects, marked content in form XObjects |
| 31 | Fonts | Machine: font embedding and font program consistency (partial) |

Checkpoints that PAC checks automatically but that are listed here as Review or Later
are promoted to Machine if needed to reach parity.

## Rule model

Each rule in the catalogue declares:

| Field | Example |
| --- | --- |
| `id` | `ua1-7.1-3` (ISO 14289-1 clause and test number, as in the veraPDF profile and corpus; see `NOTICE.md`) |
| `standard_refs` | Matterhorn failure condition, ISO 14289-1 clause, WCAG 2.2 success criterion |
| `oracle_refs` | Equivalent PAC check and veraPDF rule ID, used for differential testing |
| `kind` | `machine` or `human` |
| `severity` | `error`, `warning`, `info` |
| `scope` | `document`, `page`, `struct-element`, `content`, `annotation`, `font` |

Each result carries: rule ID, outcome (`pass` / `fail` / `needs-review`), message,
object reference, page index, structure path and bounding box when available. The
renderer reports its own diagnostics with the same rule IDs.

## Reference oracles

- **PAC 2026** (primary reference, Windows only, automated by `tools/pac-runner`): every
  corpus file is checked with PAC; normalized outcomes (file, check, outcome, PAC version)
  are stored as expectations. Mismatches are triaged as *our bug*, *known PAC deviation*
  (documented), or *out of scope*.
- **veraPDF** (secondary, Linux CI): PDF/UA-1 machine checks on every change.

## Test corpus

- veraPDF test corpus (PDF/UA-1 section, organized by Matterhorn checkpoint), subject to
  license verification in M0.
- Hand-made minimal fixtures for each rule (generated with `krilla` / `pdf-writer`).
- PDFs produced by the renderer and by other HTML-to-PDF engines.
- Real-world documents (with permission) for regression tests and fuzzing seeds.
