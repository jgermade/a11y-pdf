# a11y-pdf

Accessible PDFs, produced and verified. Written in Rust.

- **Renderer** — converts HTML + CSS into tagged PDFs that conform to PDF/UA-1, aiming at
  full HTML/CSS support (print documents and web pages).
- **Checker** — validates any PDF against PDF/UA-1 (Matterhorn Protocol), with
  [PAC](https://pac.pdf-accessibility.org/) as the reference checker.

Status: early development (milestone M0). See the plan in
[`ROADMAP/2026-12-01/`](ROADMAP/2026-12-01/overview.md).

## Development

```bash
cargo build --workspace
cargo test --workspace
cargo run -p a11y-pdf-cli -- check file.pdf
cargo run -p a11y-pdf-cli -- check --format json file.pdf
cargo run -p a11y-pdf-cli -- rules
```

Measure the checker against the PDF/UA-1 section of the
[veraPDF corpus](https://github.com/veraPDF/veraPDF-corpus):

```bash
cargo run --release -p a11y-pdf-check --example corpus -- path/to/veraPDF-corpus/PDF_UA-1
```

## Repository conventions

- [`AGENTS.md`](AGENTS.md) — rules for agents (`CLAUDE.md` symlinks to it).
- [`ROADMAP/`](ROADMAP/) — project plan by date, with Mermaid Gantt diagrams.
- [`RECORD/`](RECORD/) — project memory (`.WIP` append-only, `.completed` read-only).

All code and documentation in this repository are written in English.

## License

[MIT](LICENSE). Third-party notices: [NOTICE.md](NOTICE.md).
