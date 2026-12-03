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
