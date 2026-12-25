# @a11y-pdf/render-wasm

HTML and CSS to accessible PDF (PDF/UA-1), in the browser and in Node: the
[a11y-pdf](https://github.com/jgermade/a11y-pdf/blob/main/README.md) renderer compiled to WebAssembly, with its scripts support
(QuickJS) and the PDF/UA checks it reports.

```js
import { createRenderer } from "@a11y-pdf/render-wasm";

const renderer = await createRenderer();
const { pdf, report } = await renderer.render(html, {
  baseUrl: location.href, // what relative URLs resolve against
  scripts: true,          // run the document's scripts (off by default)
});
if (!report.pdfUa) console.warn(report.accessibility);
const url = URL.createObjectURL(new Blob([pdf], { type: "application/pdf" }));
```

```bash
npm install @a11y-pdf/render-wasm
```

To build it from the repository: `packages/render-wasm/build.sh` (needs Rust with the `wasm32-unknown-unknown` target and clang), then
`npm test`.

## In a worker

Rendering takes from milliseconds to seconds: in a page, render in a worker so the page
stays responsive.

```js
import { createWorkerRenderer } from "@a11y-pdf/render-wasm";

const renderer = createWorkerRenderer();
const { pdf, report } = await renderer.render(html, { baseUrl: location.href });
renderer.terminate();
```

Options sent to the worker must be cloneable: no `fetch` function (the worker uses its
own `fetch`).

## Resources

The renderer loads style sheets, scripts, images and `@font-face` fonts synchronously,
which the web cannot do. So a render runs, the URLs it asked for are fetched (in
parallel), and it runs again with them, until nothing new is asked for (`maxRounds`,
4 by default; `report.rounds` says how many it took). Scripts run again at each round.

- `fetch(url)`: how resources are loaded. The default fetches `http:` and `https:` URLs
  and, in Node, reads `file:` URLs. `fetch: false` loads nothing.
- `resources`: bytes by URL, used before fetching (for documents whose resources you
  already have).
- `data:` URLs need nothing.

`report.missing` lists what the last render asked for and did not get.

## Fonts

The module has no fonts built in (that would be 5.7 MiB of it). The first render loads
the Noto Serif, Noto Sans and Noto Sans Mono files from `fonts/` next to the module
(4.3 MiB as TTF, 2.25 MiB with gzip), once per renderer. Serve them compressed.

- `createRenderer({ fonts: [...] })` replaces them: entries are URLs or bytes, with the
  generic family each serves (`{ source, generic: "serif" | "sans-serif" | "monospace" }`).
- `createRenderer({ fonts: [] })` loads none; add them with `renderer.addFont(source, {
  generic })` (TrueType, OpenType, WOFF or WOFF2).
- `@font-face` fonts of the document load like other resources.

Text no font can draw is listed in `report.missingGlyphs`, and the PDF is then not
PDF/UA.

## PDF/A

`render(html, { pdfA: "2a" })` also writes PDF/A, for archiving: `"2a"`, `"2b"`, `"2u"`,
`"3a"`, `"3b"` or `"3u"`. `report.pdfA` is the level written, or `null` with the reasons in
`report.archivalIssues`. PDF/A needs a date: the current one, or `date` (a `Date` or an
ISO 8601 string) for the same file every time.

## Attachments

Documents attach files with `<link rel="attachment" href="..." title="...">`, which load
like other resources. `attachments` adds more:

```js
await renderer.render(html, {
  attachments: [{ name: "sales.csv", data: bytes, description: "Sales data" }],
});
```

Of the PDF/A levels, only `"3a"`, `"3b"` and `"3u"` allow them.

## Forms

Form controls are drawn with their values. With `fillableForms: true`, text fields, menus,
lists, check boxes and radio buttons can be filled in; `report.fields` is how many, and
`report.unfillable` says which could not be, and why.

## Report

`render` resolves to `{ pdf, report }`: `pdf` is a `Uint8Array`; `report` has `pages`,
`pdfUa`, `accessibility` (issues with their PDF/UA rule), `pdfA`, `archivalIssues`,
`scriptErrors`, `missingGlyphs`, `lostText`, `unloadedImages`, `unloadedStylesheets`,
`unloadedAttachments`, `unloadedFonts`, `fields`, `unfillable`, `missing` and `rounds`. See `index.d.ts`.

## Limits

As in the renderer (see the main README's Scripts and WebAssembly sections), with the
differences of WebAssembly builds: documents nest at most 256 levels, the JavaScript
stack is 512 KiB, and the scripts' time limit (`timeLimitMs`, 5 s by default) is
measured with the host clock (or by work done, with `countWork: true`, for the same
result everywhere).

A bug in the renderer that panics stops the WebAssembly instance: `render` rejects with
"the renderer stopped", and the next render makes a new instance.

## Size and speed

| File | Size | gzip |
| --- | --- | --- |
| `a11y_pdf.wasm` | about 9.4 MiB | about 3.2 MiB |
| `fonts/` (Noto, loaded on first render) | 4.3 MiB | 2.25 MiB |

A report of 121 pages takes 1.15 times as long as with the native renderer once the engine
has compiled the module, and 2.1 times on the first render (measured in Chromium 156). The
first render of a short document is mostly compilation, about 0.1 s: keep the renderer for
the next ones.

## License

MIT; the Noto fonts are under the SIL Open Font License 1.1 (`fonts/OFL.txt`).
