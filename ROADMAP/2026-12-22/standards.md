# PDF standards beyond PDF/UA-1

Date: 2026-12-22. Complements [`2026-12-10/scripting.md`](../2026-12-10/scripting.md) and
the renderer and checker scopes; it does not replace them.

## Decision

| Standard | Decision |
| --- | --- |
| **PDF/A** (archiving) | Now, in the renderer, next to PDF/UA-1 |
| **PDF/UA-2** (accessibility, PDF 2.0) | Checker next; renderer when `krilla` writes it |
| **PDF/X** (print exchange) | Out of scope (owner, 2026-12-22) |

## PDF/A

`krilla` 0.8.2 writes and validates PDF/A and accepts it together with PDF/UA-1.

- Levels offered: 2a, 2b, 2u, 3a, 3b, 3u. All of them are PDF 1.7, like PDF/UA-1.
- Not offered:
  - PDF/A-1: it is PDF 1.4, and PDF/UA-1 needs table header scopes, which are PDF 1.5.
  - PDF/A-4: it is PDF 2.0, which PDF/UA-1 does not allow. It comes with PDF/UA-2.
- PDF/A needs a date. The renderer never reads the clock: the caller gives the date, so
  the same input gives the same file. The CLI and the web package fill in the current
  date when PDF/A is asked for without one.
- PDF/A and PDF/UA are independent: a document that fails one can still be the other,
  and the reasons are reported apart.
- `krilla`'s validator only knows what it writes. The reference is
  [veraPDF](https://verapdf.org/), run in CI on the renderer corpus.
- Later: attachments (PDF/A-3), for electronic invoices.

## PDF/UA-2 in the checker

- The rules are those of ISO 14289-2 that a program can check; veraPDF's profile has 92,
  plus the nesting rules of ISO/TS 32005 (which structure type may contain which), which
  are a table.
- The profile is chosen from the file's identifier (`pdfuaid:part`) or by the user.
- Measured against the PDF/UA-2 section of the veraPDF corpus, and against PAC on the
  LaTeX examples (PAC results exist for 50 files).

## PDF/UA-2 in the renderer

Blocked by `krilla` ([krilla#449](https://github.com/LaurenzV/krilla/issues/449)): one
of its authors started on PDF/UA-2 in October 2026. It needs structure destinations,
`FENote` with references both ways, and the PDF 2.0 namespace. The checker comes first, so
that it can verify that output.

## Schedule

```mermaid
gantt
    title PDF standards
    dateFormat YYYY-MM-DD
    section PDF/A
    Renderer, CLI and web package        :a1, 2026-12-22, 1d
    veraPDF in CI                        :a2, after a1, 1d
    section PDF/UA-2
    Checker, rules of ISO 14289-2        :b1, after a2, 7d
    Checker, nesting (ISO/TS 32005)      :b2, after b1, 3d
    Parity with PAC on the LaTeX files   :b3, after b2, 4d
    Renderer (needs krilla support)      :b4, after b3, 10d
```

## Risks

| Risk | Mitigation |
| --- | --- |
| `krilla`'s support for PDF/UA-2 takes long or changes shape | The checker does not depend on it |
| Files that `krilla` accepts and veraPDF rejects | veraPDF in CI |
| PAC and veraPDF disagree on PDF/UA-2 | Document each deviation, as for PDF/UA-1 |
