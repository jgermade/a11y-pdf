# a11y-pdf

A PDF accessibility **checker** and **renderer**.

- **Checker** — validates PDFs against accessibility standards (PDF/UA-1 via the
  Matterhorn Protocol first), with PAC as the reference checker.
- **Renderer** — renders pages with an accessibility overlay (tags, artifacts, reading
  order, findings) and a logical view of the document.

Status: planning. See the current plan in [`ROADMAP/2026-11-30/`](ROADMAP/2026-11-30/overview.md).

## Repository conventions

- [`AGENTS.md`](AGENTS.md) — rules for agents (`CLAUDE.md` symlinks to it).
- [`ROADMAP/`](ROADMAP/) — project plan by date, with Mermaid Gantt diagrams.
- [`RECORD/`](RECORD/) — project memory (`.WIP` append-only, `.completed` read-only).

All code and documentation in this repository are written in English.
