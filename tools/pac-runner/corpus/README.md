# HTML-engine corpus

Small HTML documents printed to tagged PDF by other HTML-to-PDF engines, for PAC parity on
PDFs that were not written by hand (see `ROADMAP/2026-12-01/checker-scope.md`, "Test
corpus"). Some documents are correct and some have a known defect (missing `lang`,
`title` or `alt`, skipped heading levels, a table without headers, an unlabelled field).

- `html/`: the source documents.
- `print.ps1`: prints them with headless Chrome as `<name>.chrome.pdf`.
- `../data/deviations-html.tsv`: known differences between PAC and the checker on these PDFs.

The PDFs are not committed: they depend on the engine version, which is recorded in the
PDF's Producer entry. To reproduce the comparison (Windows, PAC 2026 installed):

```powershell
.\tools\pac-runner\corpus\print.ps1 -Out C:\dev\joshua\corpora\html-engines
cargo run --release -p pac-runner -- check C:\dev\joshua\corpora\html-engines --out C:\dev\joshua\corpora\pac-26.1.2-html
cargo run --release -p pac-runner -- compare --results C:\dev\joshua\corpora\pac-26.1.2-html --corpus C:\dev\joshua\corpora\html-engines --deviations tools\pac-runner\data\deviations-html.tsv
```

## Renderer corpus

`renderer/` holds documents rendered by our own renderer (`a11y-pdf render`), for the PAC
verification loop of the renderer (`ROADMAP/2026-12-06/renderer-scope.md`, r9). Each one
covers an area of the renderer and is meant to be accessible, so the goal is no PDF/UA
failure in the checker or in PAC:

| File | Covers |
|------|--------|
| `text.html` | headings, lists (nested, `start`), definition lists, quotations, code, abbreviations, a language change, links (external and internal) |
| `tables.html` | captions, `scope`, header cells spanning rows and columns, `tfoot`, a table across pages with its header repeated |
| `images.html` | raster and SVG images, a figure with a caption, a decorative image (`alt=""`), inline SVG with `role="img"` |
| `paged.html` | page-margin boxes, `string-set`, `counter(page)` / `counter(pages)`, `:first`/`:left`/`:right`, a named landscape page |
| `toc.html` | a table of contents with `target-counter()` and `leader()`, the outline |
| `footnotes.html` | `float: footnote`, the `@footnote` area |
| `columns.html` | multi-column layout with `column-span: all` and a column rule |
| `layout.html` | flex, grid, floats, visually hidden text (`overflow: hidden`) |
| `invoice-es.html` | a Spanish invoice: `lang="es"`, an address, a table with a total |
| `placed-tables.html` | tables with captions in flex and grid containers, floated, inline and absolutely positioned |
| `math.html` | formulas with the structure of KaTeX's output (vertical lists of inline tables), with hidden text and `aria-hidden`, and with `role="img"` |
| `forms.html` | form controls: text fields, check boxes, radio buttons, menus, lists, buttons; also with `--fillable-forms` (`render.sh` only) |

`render.sh OUT` renders them on any platform (as `<name>.a11y-pdf.pdf`) and checks each
PDF with the checker; CI runs it. On Windows, `renderer-loop.ps1` runs the whole loop:
render and check, `pac-runner check`, and `pac-runner compare` with
`../data/deviations-renderer.tsv`:

```powershell
.\tools\pac-runner\corpus\renderer-loop.ps1 -Out C:\dev\joshua\corpora\renderer -Results tools\pac-runner\results\renderer
```

The `.pac.json` files and `compare.txt` it writes are what the triage needs; the PDFs are
not committed (they can be rendered again from the same commit).
