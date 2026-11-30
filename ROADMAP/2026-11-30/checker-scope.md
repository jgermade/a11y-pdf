# Checker scope for v0.1.0 (2026-11-30)

The first target standard is **PDF/UA-1 (ISO 14289-1)**, using the PDF Association's
**Matterhorn Protocol** (31 checkpoints, 136 failure conditions) as the rule catalogue.
Each failure condition is either machine-checkable or requires human judgment.

Coverage levels for v0.1.0:

- **Machine** — automated rule emitting `pass` / `fail` with evidence.
- **Review** — the checker emits `needs-review` items and the renderer highlights the
  relevant content for a human reviewer.
- **Later** — out of scope for v0.1.0.

> The checkpoint list below must be verified against the published Matterhorn Protocol
> during M0 (task "Test corpus and rule catalogue"), when the exact failure-condition
> IDs are imported into the rule catalogue.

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

## Rule model

Each rule in the catalogue declares:

| Field | Example |
| --- | --- |
| `id` | `pdfua1.13-004` |
| `standard_refs` | Matterhorn failure condition, ISO 14289-1 clause, WCAG 2.2 success criterion |
| `oracle_refs` | Equivalent PAC check name and veraPDF rule ID, used for differential testing |
| `kind` | `machine` or `human` |
| `severity` | `error`, `warning`, `info` |
| `scope` | `document`, `page`, `struct-element`, `content`, `annotation`, `font` |

Each result carries: rule ID, outcome (`pass` / `fail` / `needs-review`), message,
object reference, page index, structure path and bounding box when available.

## Reference oracles

- **PAC 2026** (primary reference, Windows only): every corpus file is checked with PAC;
  normalized outcomes (file, check, outcome, PAC version) are stored as expectations.
  Mismatches are triaged as *our bug*, *PAC difference documented*, or *out of scope*.
- **veraPDF** (secondary, runs in CI): PDF/UA-1 machine checks on every change.

Whether PAC's PDF/UA checks map one-to-one onto Matterhorn failure conditions is not
stated in PAC's public documentation; the mapping is built during M0.

## Test corpus

- veraPDF test corpus (PDF/UA-1 section, organized by Matterhorn checkpoint), subject to
  license verification in M0.
- Hand-made minimal fixtures for each rule (generated, e.g. with `krilla` / `pdf-writer`).
- Real-world documents (with permission) for regression tests and fuzzing seeds.
