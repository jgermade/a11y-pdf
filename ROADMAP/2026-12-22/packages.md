# JavaScript packages

The owner decided on 2026-12-22 to keep one job per package.

| Package | Job | State |
| --- | --- | --- |
| `@a11y-pdf/render-wasm` | HTML to accessible PDF, in browsers and Node | built, not published |
| `@a11y-pdf/checker` | any PDF to a PDF/UA report, in browsers and Node | built, not published |
| `@a11y-pdf/render` | HTML to accessible PDF in Node, with a native binary | not planned yet |

`a11y-checker` stays a checker of web pages. If it is to check the PDF files a page links
to, it can use `@a11y-pdf/checker` through an adapter of its own.

A native `@a11y-pdf/render` is not worth its cost for speed alone: with the WebAssembly
module built for speed, a report of 121 pages takes 15% longer than natively (see
`RECORD/2026-12-22.packages.WIP.md`), and it needs a binary for each platform. Reasons to
make it would be the fonts of the system, or loading resources in one pass.

```mermaid
gantt
    title JavaScript packages
    dateFormat YYYY-MM-DD
    section Packages
    render-wasm built for speed       :a1, 2026-12-22, 1d
    checker                           :a2, 2026-12-22, 1d
    section Release
    Publish both on npm               :b1, after a2, 2d
```
