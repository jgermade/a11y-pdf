# script-corpus

Pages that use real JavaScript libraries, rendered with the renderer's `scripts`
option, to find what the minimal DOM is missing. Each page checks that its library
did its work and reports with `console.error` when not.

```sh
tools/script-corpus/fetch.sh   # npm pack the pinned libraries into .tmp/script-corpus/lib
tools/script-corpus/run.sh     # render each page; list script errors; PDFs in .tmp/script-corpus
```

| Page | Library | Uses |
| --- | --- | --- |
| `katex.html` | KaTeX | `createElement`, `innerHTML`, class lists |
| `highlight.html` | highlight.js | `DOMContentLoaded` on the window, `innerHTML` |
| `marked.html` | marked | `innerHTML` with generated markup |
| `d3.html` | d3 | SVG elements (`createElementNS`), attributes with uppercase letters, `compareDocumentPosition` |
| `toc.html` | none | building a table of contents from the headings |

Not in CI: it needs the npm registry. The pages' layout is not checked here (KaTeX's
vertical lists, for example, are a layout issue of the renderer, not of the scripts).
